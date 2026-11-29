//! The Wayland side: a wlr-layer-shell surface on the bottom layer of the
//! chosen output, above the wallpaper and below windows, with no
//! exclusive zone, no keyboard and an empty input region, so that every
//! click passes through to what is below. It is drawn into `wl_shm`
//! buffers at the output's fractional scale through a viewport, and only
//! when what it shows changes; between changes the loop sleeps in
//! `poll(2)` on the connection, the timer, the calendar watch and the
//! socket on which the fetch thread hands over subscriptions.

use std::io;

use rustix::event::{PollFd, PollFlags, poll};
use serde_json::json;
use shingle_config::ClockAnchor;
use wayland_client::{
  Connection, Dispatch, Proxy, QueueHandle,
  backend::WaylandError,
  globals::{GlobalListContents, registry_queue_init},
  protocol::{
    wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm,
    wl_shm_pool, wl_surface,
  },
};
use wayland_protocols::wp::{
  fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
  },
  viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
  zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use crate::{
  clock::{local_time, next_wake},
  draw::to_argb8888,
  feeds::worker::Feeds,
  shm::ShmBuffer,
  wake::{FileWatch, Fired, Timer, shifted_now},
  widget::Widget,
};

/// The layer surface's namespace.
pub const NAMESPACE: &str = "shingle-clock";

/// How the client runs.
#[derive(Clone, Debug, Default)]
pub struct Options {
  /// Print one JSON line per frame drawn.
  pub trace: bool,
  /// Seconds added to the real time (`--at`).
  pub offset: i64,
  /// The calendar subscriptions' fetch thread, if it runs.
  pub feeds: Option<std::sync::Arc<Feeds>>,
}

/// An output the compositor offers.
struct Output {
  global: u32,
  proxy: wl_output::WlOutput,
  name: Option<String>,
}

/// The surface on one output.
struct Shown {
  surface: wl_surface::WlSurface,
  layer: ZwlrLayerSurfaceV1,
  viewport: Option<WpViewport>,
  fractional: Option<WpFractionalScaleV1>,
  output: Option<u32>,
  /// The size asked for.
  requested: (u32, u32),
  /// The size of the last configure, until the size asked for changes.
  configured: Option<(u32, u32)>,
  /// The scale in 120ths (fractional-scale-v1).
  scale120: u32,
  /// The integer scale without a viewport.
  buffer_scale: i32,
}

struct State {
  compositor: wl_compositor::WlCompositor,
  shm: wl_shm::WlShm,
  layer_shell: ZwlrLayerShellV1,
  viewporter: Option<WpViewporter>,
  fractional: Option<WpFractionalScaleManagerV1>,
  outputs: Vec<Output>,
  shown: Option<Shown>,
  /// The surface was closed or its output went: make it again.
  recreate: bool,
  /// Whether the missing configured output was reported.
  reported_missing: bool,
  buffers: Vec<ShmBuffer>,
  widget: Widget,
  dirty: bool,
  reason: &'static str,
  frames: u64,
  options: Options,
  exit: Option<String>,
}

fn anchor(anchor: ClockAnchor) -> Anchor {
  let [top, bottom, left, right] = anchor.edges();
  let mut edges = Anchor::empty();
  for (set, edge) in [
    (top, Anchor::Top),
    (bottom, Anchor::Bottom),
    (left, Anchor::Left),
    (right, Anchor::Right),
  ] {
    if set {
      edges |= edge;
    }
  }
  edges
}

/// The output to show the widget on: the one named `wanted`, else the
/// first; `None` without outputs.
fn choose_output<'a>(
  outputs: impl IntoIterator<Item = (u32, Option<&'a str>)>,
  wanted: &str,
) -> (Option<u32>, bool) {
  let outputs: Vec<(u32, Option<&str>)> = outputs.into_iter().collect();
  if !wanted.is_empty()
    && let Some((global, _)) =
      outputs.iter().find(|(_, name)| *name == Some(wanted))
  {
    return (Some(*global), true);
  }
  (
    outputs.first().map(|(global, _)| *global),
    wanted.is_empty(),
  )
}

impl State {
  fn trace(&self, value: serde_json::Value) {
    if self.options.trace {
      println!("{value}");
    }
  }

  /// Makes the surface on the chosen output, or again after it was
  /// closed or the chosen output changed.
  fn ensure_surface(&mut self, qh: &QueueHandle<Self>) {
    let wanted = self.widget.config.output.clone();
    let (target, found) = choose_output(
      self
        .outputs
        .iter()
        .map(|output| (output.global, output.name.as_deref())),
      &wanted,
    );
    if !found && !self.reported_missing && target.is_some() {
      eprintln!(
        "shingle-clock: no output {wanted:?}; showing on the first until \
         it appears"
      );
      self.reported_missing = true;
    }
    let current = self.shown.as_ref().map(|shown| shown.output);
    if !self.recreate && current == Some(target) {
      return;
    }
    if let Some(shown) = self.shown.take() {
      shown.layer.destroy();
      if let Some(viewport) = shown.viewport {
        viewport.destroy();
      }
      if let Some(fractional) = shown.fractional {
        fractional.destroy();
      }
      shown.surface.destroy();
    }
    self.recreate = false;
    let Some((width, height)) = self.widget.size() else {
      return;
    };
    if target.is_none() {
      return;
    }
    let output = self
      .outputs
      .iter()
      .find(|output| Some(output.global) == target)
      .map(|output| output.proxy.clone());
    let surface = self.compositor.create_surface(qh, ());
    // An empty input region: clicks pass through to what is below.
    let region = self.compositor.create_region(qh, ());
    surface.set_input_region(Some(&region));
    region.destroy();
    let (viewport, fractional) = match (&self.viewporter, &self.fractional) {
      (Some(viewporter), Some(manager)) => (
        Some(viewporter.get_viewport(&surface, qh, ())),
        Some(manager.get_fractional_scale(&surface, qh, ())),
      ),
      _ => (None, None),
    };
    let layer = self.layer_shell.get_layer_surface(
      &surface,
      output.as_ref(),
      zwlr_layer_shell_v1::Layer::Bottom,
      NAMESPACE.to_owned(),
      qh,
      (),
    );
    let config = &self.widget.config;
    layer.set_anchor(anchor(config.anchor));
    let margins = config.margins;
    layer.set_margin(margins.top, margins.right, margins.bottom, margins.left);
    layer.set_size(width, height);
    layer.set_exclusive_zone(0);
    layer.set_keyboard_interactivity(
      zwlr_layer_surface_v1::KeyboardInteractivity::None,
    );
    surface.commit();
    let name = output
      .as_ref()
      .and_then(|proxy| {
        self.outputs.iter().find(|output| output.proxy == *proxy)
      })
      .and_then(|output| output.name.clone());
    self.trace(json!({
      "event": "surface", "output": name, "width": width, "height": height,
    }));
    if !self.dirty {
      self.reason = "output";
    }
    self.dirty = true;
    self.shown = Some(Shown {
      surface,
      layer,
      viewport,
      fractional,
      output: target,
      requested: (width, height),
      configured: None,
      scale120: 120,
      buffer_scale: 1,
    });
  }

  /// Asks for the layout's size when it changed; the frame waits for the
  /// configure.
  fn follow_size(&mut self) {
    let (Some(size), Some(shown)) = (self.widget.size(), self.shown.as_mut())
    else {
      return;
    };
    if shown.requested != size {
      shown.requested = size;
      shown.configured = None;
      shown.layer.set_size(size.0, size.1);
      shown.surface.commit();
    }
  }

  fn draw(&mut self, qh: &QueueHandle<Self>) {
    let Some(shown) = self.shown.as_ref() else {
      return;
    };
    if !self.dirty || shown.configured.is_none() {
      return;
    }
    let (width, height) = shown.requested;
    let scale = match shown.viewport {
      Some(_) => shown.scale120 as f32 / 120.0,
      None => shown.buffer_scale as f32,
    };
    let Some(pixmap) = self.widget.draw(scale, [0.0; 4]) else {
      self.dirty = false;
      return;
    };
    let (buffer_width, buffer_height) = (pixmap.width(), pixmap.height());
    self.buffers.retain(|buffer| {
      buffer.busy
        || (buffer.width, buffer.height) == (buffer_width, buffer_height)
    });
    let index = match self.buffers.iter().position(|buffer| !buffer.busy) {
      Some(index) => index,
      None => {
        let index = self.buffers.len();
        match ShmBuffer::new(&self.shm, qh, buffer_width, buffer_height, index)
        {
          Ok(buffer) => self.buffers.push(buffer),
          Err(error) => {
            self.exit = Some(format!("cannot make a buffer: {error}"));
            return;
          }
        }
        index
      }
    };
    // Buffers carry their index; dropping others may have moved this one.
    let buffer = &mut self.buffers[index];
    to_argb8888(pixmap.data(), buffer.pixels());
    buffer.busy = true;
    let shown = self.shown.as_ref().expect("checked above");
    match &shown.viewport {
      Some(viewport) => {
        shown.surface.set_buffer_scale(1);
        viewport.set_destination(width as i32, height as i32);
      }
      None => shown.surface.set_buffer_scale(shown.buffer_scale),
    }
    shown.surface.attach(Some(&buffer.buffer), 0, 0);
    shown.surface.damage_buffer(
      0,
      0,
      buffer_width as i32,
      buffer_height as i32,
    );
    shown.surface.commit();
    self.dirty = false;
    self.frames += 1;
    if self.options.trace {
      let layout = self.widget.layout.as_ref().expect("drawn above");
      let content = self.widget.content.as_ref().expect("drawn above");
      let output = shown.output.and_then(|global| {
        self
          .outputs
          .iter()
          .find(|output| output.global == global)
          .and_then(|output| output.name.clone())
      });
      self.trace(json!({
        "event": "draw",
        "reason": self.reason,
        "frame": self.frames,
        "digits": content.digits,
        "date": content.date,
        "month": [content.grid.year, content.grid.month],
        "today": content.today,
        "events": content.events.keys().collect::<Vec<_>>(),
        "dots": layout.dots.iter().map(|dot| json!({
          "day": dot.day, "x": dot.x, "y": dot.y, "radius": dot.radius,
          "color": dot.color.unwrap_or(self.widget.config.color),
        })).collect::<Vec<_>>(),
        "output": output,
        "size": [width, height],
        "buffer": [buffer_width, buffer_height],
        "scale": scale,
        "digits_ink": [layout.digits_ink.0, layout.digits_ink.1],
        "grid_ink": [layout.grid_ink.0, layout.grid_ink.1],
        "grid_span": [layout.grid_span.0, layout.grid_span.1],
      }));
    }
  }

  /// Moves to the current time; marks a frame when what is shown
  /// changed.
  fn tick(&mut self, timer: &Timer, reason: &'static str) {
    let now = shifted_now(timer.offset);
    if self.widget.set_time(local_time(now)) {
      self.mark(reason);
    }
    if let Err(error) = timer.arm(next_wake(now, self.widget.config.seconds)) {
      self.exit = Some(format!("cannot arm the timer: {error}"));
    }
  }

  fn mark(&mut self, reason: &'static str) {
    self.dirty = true;
    self.reason = reason;
    self.follow_size();
  }
}

/// Runs the widget until the compositor goes away or closes it for good.
pub fn run(widget: Widget, options: Options) -> Result<(), String> {
  let connection = Connection::connect_to_env()
    .map_err(|error| format!("cannot connect to Wayland: {error}"))?;
  let (globals, mut queue) = registry_queue_init::<State>(&connection)
    .map_err(|error| format!("Wayland registry: {error}"))?;
  let qh = queue.handle();
  let compositor: wl_compositor::WlCompositor = globals
    .bind(&qh, 4..=6, ())
    .map_err(|error| format!("wl_compositor: {error}"))?;
  let shm: wl_shm::WlShm = globals
    .bind(&qh, 1..=1, ())
    .map_err(|error| format!("wl_shm: {error}"))?;
  let layer_shell: ZwlrLayerShellV1 = globals
    .bind(&qh, 1..=4, ())
    .map_err(|_| "the compositor has no zwlr_layer_shell_v1".to_owned())?;
  let viewporter = globals.bind(&qh, 1..=1, ()).ok();
  let fractional = globals.bind(&qh, 1..=1, ()).ok();
  let outputs = globals
    .contents()
    .clone_list()
    .into_iter()
    .filter(|global| global.interface == "wl_output")
    .map(|global| Output {
      global: global.name,
      proxy: globals.registry().bind(
        global.name,
        global.version.min(4),
        &qh,
        global.name,
      ),
      name: None,
    })
    .collect();
  let calendar_path = widget.calendar_path.clone();
  let mut state = State {
    compositor,
    shm,
    layer_shell,
    viewporter,
    fractional,
    outputs,
    shown: None,
    recreate: false,
    reported_missing: false,
    buffers: Vec::new(),
    widget,
    dirty: true,
    reason: "start",
    frames: 0,
    options: options.clone(),
    exit: None,
  };
  // The outputs' names.
  queue
    .roundtrip(&mut state)
    .map_err(|error| format!("Wayland: {error}"))?;
  let timer =
    Timer::new(options.offset).map_err(|error| format!("timer: {error}"))?;
  let watch = calendar_path.as_deref().and_then(|path| {
    FileWatch::new(path)
      .inspect_err(|error| {
        eprintln!(
          "shingle-clock: cannot watch {}: {error}; changes show at the \
           next start",
          path.display()
        )
      })
      .ok()
  });
  state.tick(&timer, "start");
  loop {
    if let Some(message) = state.exit.take() {
      return Err(message);
    }
    state.ensure_surface(&qh);
    state.draw(&qh);
    match connection.flush() {
      Ok(()) | Err(WaylandError::Io(_)) => {}
      Err(error) => return Err(format!("Wayland: {error}")),
    }
    queue
      .dispatch_pending(&mut state)
      .map_err(|error| format!("Wayland: {error}"))?;
    if state.dirty
      && state.shown.as_ref().is_some_and(|s| s.configured.is_some())
      || state.recreate
      || state.exit.is_some()
    {
      continue;
    }
    let Some(guard) = queue.prepare_read() else {
      continue;
    };
    let (wayland, timer_ready, watch_ready, feeds_ready) = {
      let connection_fd = guard.connection_fd();
      let mut fds = vec![
        PollFd::from_borrowed_fd(connection_fd, PollFlags::IN),
        PollFd::from_borrowed_fd(timer.fd(), PollFlags::IN),
      ];
      let watch_index = fds.len();
      if let Some(watch) = &watch {
        fds.push(PollFd::from_borrowed_fd(watch.fd(), PollFlags::IN));
      }
      let feeds_index = fds.len();
      if let Some(feeds) = &options.feeds {
        fds.push(PollFd::from_borrowed_fd(feeds.fd(), PollFlags::IN));
      }
      match poll(&mut fds, None) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(error) => return Err(format!("poll: {error}")),
      }
      let ready = |fd: &PollFd| !fd.revents().is_empty();
      (
        ready(&fds[0]),
        ready(&fds[1]),
        watch.is_some() && ready(&fds[watch_index]),
        options.feeds.is_some() && ready(&fds[feeds_index]),
      )
    };
    if wayland {
      match guard.read() {
        Ok(_) => {}
        Err(WaylandError::Io(error))
          if error.kind() == io::ErrorKind::WouldBlock => {}
        Err(error) => {
          // The compositor went away: the widget's work is done.
          eprintln!("shingle-clock: Wayland connection lost: {error}");
          return Ok(());
        }
      }
    } else {
      drop(guard);
    }
    queue
      .dispatch_pending(&mut state)
      .map_err(|error| format!("Wayland: {error}"))?;
    if timer_ready {
      match timer.read() {
        Fired::Due => state.tick(&timer, "time"),
        Fired::ClockSet => state.tick(&timer, "clock set"),
        Fired::No => {}
      }
    }
    if watch_ready
      && watch.as_ref().is_some_and(FileWatch::changed)
      && state.widget.reload_calendar()
    {
      state.mark("calendar");
    }
    if feeds_ready
      && let Some(feeds) = options.feeds.as_ref().and_then(|feeds| feeds.take())
      && state.widget.set_feeds(feeds)
    {
      state.mark("subscriptions");
    }
  }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let Some(shown) =
      state.shown.as_mut().filter(|shown| shown.layer == *proxy)
    else {
      return;
    };
    match event {
      zwlr_layer_surface_v1::Event::Configure {
        serial,
        width,
        height,
      } => {
        proxy.ack_configure(serial);
        let size = if width > 0 && height > 0 {
          (width, height)
        } else {
          shown.requested
        };
        // A configure for an older size is acknowledged but not drawn.
        if size == shown.requested || shown.configured.is_none() {
          if shown.configured.is_none() {
            state.dirty = true;
          }
          shown.configured = Some(size);
        }
      }
      zwlr_layer_surface_v1::Event::Closed => {
        state.trace(json!({"event": "closed"}));
        state.recreate = true;
        state.dirty = true;
        state.reason = "reopened";
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &wl_surface::WlSurface,
    event: wl_surface::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let Some(shown) =
      state.shown.as_mut().filter(|shown| shown.surface == *proxy)
    else {
      return;
    };
    // With a viewport the fractional scale is used instead.
    if let wl_surface::Event::PreferredBufferScale { factor } = event
      && factor > 0
      && factor != shown.buffer_scale
      && shown.viewport.is_none()
    {
      shown.buffer_scale = factor;
      state.dirty = true;
      state.reason = "scale";
    }
  }
}

impl Dispatch<WpFractionalScaleV1, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let Some(shown) = state
      .shown
      .as_mut()
      .filter(|shown| shown.fractional.as_ref() == Some(proxy))
    else {
      return;
    };
    if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
      && scale > 0
      && scale != shown.scale120
    {
      shown.scale120 = scale;
      state.dirty = true;
      state.reason = "scale";
    }
  }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for State {
  fn event(
    state: &mut Self,
    proxy: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _: &usize,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_buffer::Event::Release = event
      && let Some(buffer) = state
        .buffers
        .iter_mut()
        .find(|buffer| buffer.buffer == *proxy)
    {
      buffer.busy = false;
    }
  }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
  fn event(
    state: &mut Self,
    _: &wl_output::WlOutput,
    event: wl_output::Event,
    global: &u32,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_output::Event::Name { name } = event
      && let Some(output) = state
        .outputs
        .iter_mut()
        .find(|output| output.global == *global)
    {
      output.name = Some(name);
    }
  }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
  fn event(
    state: &mut Self,
    registry: &wl_registry::WlRegistry,
    event: wl_registry::Event,
    _: &GlobalListContents,
    _: &Connection,
    qh: &QueueHandle<Self>,
  ) {
    match event {
      wl_registry::Event::Global {
        name,
        interface,
        version,
      } if interface == "wl_output" => {
        let proxy = registry.bind(name, version.min(4), qh, name);
        state.outputs.push(Output {
          global: name,
          proxy,
          name: None,
        });
      }
      wl_registry::Event::GlobalRemove { name } => {
        if let Some(index) = state
          .outputs
          .iter()
          .position(|output| output.global == name)
        {
          let output = state.outputs.remove(index);
          if output.proxy.version() >= 3 {
            output.proxy.release();
          }
        }
      }
      _ => {}
    }
  }
}

macro_rules! ignore_events {
  ($($interface:ty),+ $(,)?) => {
    $(
      impl Dispatch<$interface, ()> for State {
        fn event(
          _: &mut Self,
          _: &$interface,
          _: <$interface as Proxy>::Event,
          _: &(),
          _: &Connection,
          _: &QueueHandle<Self>,
        ) {
        }
      }
    )+
  };
}

ignore_events!(
  wl_compositor::WlCompositor,
  wl_shm::WlShm,
  wl_shm_pool::WlShmPool,
  wl_region::WlRegion,
  ZwlrLayerShellV1,
  WpFractionalScaleManagerV1,
  WpViewporter,
  WpViewport,
);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn anchors_become_layer_shell_edges() {
    assert_eq!(anchor(ClockAnchor::Center), Anchor::empty());
    assert_eq!(anchor(ClockAnchor::TopRight), Anchor::Top | Anchor::Right);
    assert_eq!(anchor(ClockAnchor::Bottom), Anchor::Bottom);
  }

  #[test]
  fn the_named_output_wins_else_the_first() {
    let outputs = [(7, Some("HDMI-A-1")), (9, Some("DP-1")), (11, None)];
    assert_eq!(choose_output(outputs, "DP-1"), (Some(9), true));
    assert_eq!(choose_output(outputs, ""), (Some(7), true));
    assert_eq!(choose_output(outputs, "DP-3"), (Some(7), false));
    assert_eq!(choose_output([], "DP-3"), (None, false));
    assert_eq!(choose_output([], ""), (None, true));
  }
}
