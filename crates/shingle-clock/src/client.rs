//! The Wayland side: a wlr-layer-shell surface on the bottom layer of the
//! chosen output, above the wallpaper and below windows, with no
//! exclusive zone, no keyboard and an empty input region, so that every
//! click passes through to what is below; or, in window mode, an
//! ordinary `xdg_toplevel` (app_id `shingle-clock`) that the compositor
//! sizes, with the layout fitted into it over an opaque background,
//! whose calendar the keyboard, the wheel and clicks navigate. It
//! is drawn into `wl_shm` buffers at the output's fractional scale
//! through a viewport, and only
//! when what it shows changes; between changes the loop sleeps in
//! `poll(2)` on the connection, the timer, the calendar watch and the
//! socket on which the fetch thread hands over subscriptions.

use std::io;

use rustix::event::{PollFd, PollFlags, poll};
use serde_json::json;
use shingle_config::ClockAnchor;
use wayland_client::{
  Connection, Dispatch, Proxy, QueueHandle, WEnum,
  backend::WaylandError,
  globals::{GlobalListContents, registry_queue_init},
  protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
    wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
  },
};
use wayland_protocols::wp::{
  cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
  },
  fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
  },
  viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::shell::client::{
  xdg_surface::{self, XdgSurface},
  xdg_toplevel::{self, XdgToplevel},
  xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
  zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use xkbcommon::xkb;

use crate::{
  clock::{local_time, next_wake},
  draw::to_argb8888,
  feeds::worker::Feeds,
  layout::Fit,
  nav::{Action, Key, Wheel, key_action, wheel_action},
  shm::ShmBuffer,
  wake::{FileWatch, Fired, Timer, shifted_now},
  widget::Widget,
};

/// The layer surface's namespace, and the window's app_id.
pub const NAMESPACE: &str = "shingle-clock";
/// The window's title.
pub const TITLE: &str = "Clock";

/// How the client runs.
#[derive(Clone, Debug, Default)]
pub struct Options {
  /// Print one JSON line per frame drawn.
  pub trace: bool,
  /// Seconds added to the real time (`--at`).
  pub offset: i64,
  /// The calendar subscriptions' fetch thread, if it runs.
  pub feeds: Option<std::sync::Arc<Feeds>>,
  /// An ordinary window instead of the desktop layer.
  pub window: bool,
}

/// The surface's role.
enum Role {
  /// On the bottom layer.
  Layer(ZwlrLayerSurfaceV1),
  /// A window.
  Window {
    // Kept for the window's life; the compositor talks through them.
    _xdg: XdgSurface,
    _toplevel: XdgToplevel,
    /// The size of the last toplevel configure, not yet acknowledged;
    /// `None` for 0x0, the window's choice.
    pending: Option<(u32, u32)>,
  },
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
  role: Role,
  viewport: Option<WpViewport>,
  fractional: Option<WpFractionalScaleV1>,
  output: Option<u32>,
  /// The size asked for.
  requested: (u32, u32),
  /// The size of the last configure, until the size asked for changes;
  /// for a window, the size it is drawn at.
  configured: Option<(u32, u32)>,
  /// For a window, whether the compositor chose its size (else it is
  /// the layout's).
  sized: bool,
  /// The scale in 120ths (fractional-scale-v1).
  scale120: u32,
  /// The integer scale without a viewport.
  buffer_scale: i32,
}

struct State {
  compositor: wl_compositor::WlCompositor,
  shm: wl_shm::WlShm,
  layer_shell: Option<ZwlrLayerShellV1>,
  wm_base: Option<XdgWmBase>,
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
  /// The window was closed: end without an error.
  closed: bool,
  /// The window's input.
  input: Input,
}

/// The window's keyboard and pointer.
#[derive(Default)]
struct Input {
  seat: Option<wl_seat::WlSeat>,
  keyboard: Option<wl_keyboard::WlKeyboard>,
  pointer: Option<wl_pointer::WlPointer>,
  xkb: Option<xkb::State>,
  shapes: Option<WpCursorShapeManagerV1>,
  shape: Option<WpCursorShapeDeviceV1>,
  /// The serial of the pointer's last enter, for its cursor.
  enter: u32,
  /// Whether the cursor shows the hand over a target.
  hand: bool,
  /// The pointer in the window, logical.
  at: (f64, f64),
  wheel: Wheel,
  /// Where the layout was last drawn in the window.
  fit: Option<Fit>,
  /// The timer must be armed again: input set a new deadline.
  rearm: bool,
}

/// The navigation key of `keysym`, if any.
fn translate(keysym: xkb::Keysym) -> Option<Key> {
  use xkb::keysyms;
  Some(match keysym.raw() {
    keysyms::KEY_Left | keysyms::KEY_KP_Left => Key::Left,
    keysyms::KEY_Right | keysyms::KEY_KP_Right => Key::Right,
    keysyms::KEY_Page_Up | keysyms::KEY_KP_Page_Up => Key::PageUp,
    keysyms::KEY_Page_Down | keysyms::KEY_KP_Page_Down => Key::PageDown,
    keysyms::KEY_Home | keysyms::KEY_KP_Home => Key::Home,
    keysyms::KEY_t | keysyms::KEY_T => Key::T,
    keysyms::KEY_bracketleft | keysyms::KEY_braceleft => Key::BracketLeft,
    keysyms::KEY_bracketright | keysyms::KEY_braceright => Key::BracketRight,
    keysyms::KEY_Escape => Key::Escape,
    _ => return None,
  })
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
    if self.options.window {
      self.ensure_window(qh);
      return;
    }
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
      if let Role::Layer(layer) = &shown.role {
        layer.destroy();
      }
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
    let Some(layer_shell) = &self.layer_shell else {
      return;
    };
    let layer = layer_shell.get_layer_surface(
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
      "mode": "desktop",
    }));
    if !self.dirty {
      self.reason = "output";
    }
    self.dirty = true;
    self.shown = Some(Shown {
      surface,
      role: Role::Layer(layer),
      viewport,
      fractional,
      output: target,
      requested: (width, height),
      configured: None,
      sized: false,
      scale120: 120,
      buffer_scale: 1,
    });
  }

  /// Makes the window once there is something to show. It keeps the
  /// default input region and takes the keyboard when focused.
  fn ensure_window(&mut self, qh: &QueueHandle<Self>) {
    if self.shown.is_some() {
      return;
    }
    let (Some(size), Some(wm_base)) = (self.widget.size(), &self.wm_base)
    else {
      return;
    };
    let surface = self.compositor.create_surface(qh, ());
    let (viewport, fractional) = match (&self.viewporter, &self.fractional) {
      (Some(viewporter), Some(manager)) => (
        Some(viewporter.get_viewport(&surface, qh, ())),
        Some(manager.get_fractional_scale(&surface, qh, ())),
      ),
      _ => (None, None),
    };
    let xdg = wm_base.get_xdg_surface(&surface, qh, ());
    let toplevel = xdg.get_toplevel(qh, ());
    toplevel.set_app_id(NAMESPACE.to_owned());
    toplevel.set_title(TITLE.to_owned());
    surface.commit();
    self.trace(json!({
      "event": "surface", "mode": "window", "width": size.0,
      "height": size.1,
    }));
    self.dirty = true;
    self.shown = Some(Shown {
      surface,
      role: Role::Window {
        _xdg: xdg,
        _toplevel: toplevel,
        pending: None,
      },
      viewport,
      fractional,
      output: None,
      requested: size,
      configured: None,
      sized: false,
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
    if shown.requested == size {
      return;
    }
    shown.requested = size;
    match &shown.role {
      Role::Layer(layer) => {
        shown.configured = None;
        layer.set_size(size.0, size.1);
        shown.surface.commit();
      }
      // A window the compositor sized keeps its size; one at its own
      // size follows the layout.
      Role::Window { .. } => {
        if !shown.sized && shown.configured.is_some() {
          shown.configured = Some(size);
        }
      }
    }
  }

  fn draw(&mut self, qh: &QueueHandle<Self>) {
    let Some(shown) = self.shown.as_ref() else {
      return;
    };
    if !self.dirty || shown.configured.is_none() {
      return;
    }
    let window = matches!(shown.role, Role::Window { .. });
    let (width, height) = if window {
      shown.configured.unwrap_or(shown.requested)
    } else {
      shown.requested
    };
    let scale = match shown.viewport {
      Some(_) => shown.scale120 as f32 / 120.0,
      None => shown.buffer_scale as f32,
    };
    let background = self.widget.config.background;
    let drawn = if window {
      self
        .widget
        .draw_window((width, height), scale, background)
        .map(|(pixmap, fitted)| (pixmap, Some(fitted)))
    } else {
      self
        .widget
        .draw(scale, [0.0; 4])
        .map(|pixmap| (pixmap, None))
    };
    let Some((pixmap, fitted)) = drawn else {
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
    if window && background[3] >= 1.0 {
      let region = self.compositor.create_region(qh, ());
      region.add(0, 0, width as i32, height as i32);
      shown.surface.set_opaque_region(Some(&region));
      region.destroy();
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
    self.input.fit = fitted;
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
        "mode": if window { "window" } else { "desktop" },
        "fit": fitted.map(|fitted| [fitted.factor, fitted.x, fitted.y]),
        "content": [shown.requested.0, shown.requested.1],
        "size": [width, height],
        "buffer": [buffer_width, buffer_height],
        "scale": scale,
        "digits_ink": [layout.digits_ink.0, layout.digits_ink.1],
        "grid_ink": [layout.grid_ink.0, layout.grid_ink.1],
        "grid_span": [layout.grid_span.0, layout.grid_span.1],
        "view": content.year.as_ref().map_or("month", |_| "year"),
        "title": content.title,
        "highlights": layout.highlights.len(),
        "targets": fitted.map(|fit| layout.targets.iter().map(|(target, r)| {
          json!({
            "target": format!("{target:?}"),
            "rect": [fit.x + r.x * fit.factor, fit.y + r.y * fit.factor,
                     r.width * fit.factor, r.height * fit.factor],
          })
        }).collect::<Vec<_>>()),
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
    if self.widget.expire(now) {
      self.mark("idle");
    }
    self.arm(timer, now);
  }

  /// Arms `timer` for the next minute (or second), or for the return to
  /// today's month if that comes first.
  fn arm(&mut self, timer: &Timer, now: i64) {
    let mut wake = next_wake(now, self.widget.config.seconds);
    if let Some(deadline) = self.widget.nav.deadline() {
      wake = wake.min(deadline.max(now + 1));
    }
    if let Err(error) = timer.arm(wake) {
      self.exit = Some(format!("cannot arm the timer: {error}"));
    }
    self.input.rearm = false;
  }

  /// Applies an input's `action`.
  fn navigate(&mut self, action: Action) {
    let now = shifted_now(self.options.offset);
    let changed = self.widget.navigate(action, now);
    self.input.rearm = true;
    self.trace(json!({
      "event": "input", "action": format!("{action:?}"), "changed": changed,
    }));
    if changed {
      self.mark("input");
    }
  }

  /// Whether Shift is held.
  fn shift(&self) -> bool {
    self.input.xkb.as_ref().is_some_and(|state| {
      state.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE)
    })
  }

  /// The layout point under the pointer.
  fn layout_point(&self) -> Option<(f32, f32)> {
    let fit = self.input.fit?;
    if fit.factor <= 0.0 {
      return None;
    }
    let (x, y) = self.input.at;
    Some((
      (x as f32 - fit.x) / fit.factor,
      (y as f32 - fit.y) / fit.factor,
    ))
  }

  /// Shows the hand over a target and the arrow elsewhere.
  fn update_cursor(&mut self) {
    let hand = self
      .layout_point()
      .and_then(|(x, y)| self.widget.click(x, y))
      .is_some();
    if hand != self.input.hand
      && let Some(shape) = &self.input.shape
    {
      shape.set_shape(
        self.input.enter,
        if hand {
          wp_cursor_shape_device_v1::Shape::Pointer
        } else {
          wp_cursor_shape_device_v1::Shape::Default
        },
      );
    }
    self.input.hand = hand;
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
  let mut input = Input::default();
  if options.window {
    input.seat = globals.bind(&qh, 1..=7, ()).ok();
    input.shapes = globals.bind(&qh, 1..=1, ()).ok();
  }
  let (layer_shell, wm_base) = if options.window {
    let wm_base: XdgWmBase = globals
      .bind(&qh, 1..=6, ())
      .map_err(|_| "the compositor has no xdg_wm_base".to_owned())?;
    (None, Some(wm_base))
  } else {
    let layer_shell: ZwlrLayerShellV1 = globals
      .bind(&qh, 1..=4, ())
      .map_err(|_| "the compositor has no zwlr_layer_shell_v1".to_owned())?;
    (Some(layer_shell), None)
  };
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
    wm_base,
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
    closed: false,
    input,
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
    if state.closed {
      return Ok(());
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
    if state.input.rearm {
      state.arm(&timer, shifted_now(timer.offset));
      // A new view may change the hand under a still pointer.
      state.update_cursor();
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
    let Some(shown) = state.shown.as_mut().filter(
      |shown| matches!(&shown.role, Role::Layer(layer) if layer == proxy),
    ) else {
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

impl Dispatch<wl_seat::WlSeat, ()> for State {
  fn event(
    state: &mut Self,
    seat: &wl_seat::WlSeat,
    event: wl_seat::Event,
    _: &(),
    _: &Connection,
    qh: &QueueHandle<Self>,
  ) {
    let wl_seat::Event::Capabilities {
      capabilities: WEnum::Value(capabilities),
    } = event
    else {
      return;
    };
    let input = &mut state.input;
    let keyboard = capabilities.contains(wl_seat::Capability::Keyboard);
    if keyboard && input.keyboard.is_none() {
      input.keyboard = Some(seat.get_keyboard(qh, ()));
    } else if !keyboard && let Some(old) = input.keyboard.take() {
      if old.version() >= 3 {
        old.release();
      }
      input.xkb = None;
    }
    let pointer = capabilities.contains(wl_seat::Capability::Pointer);
    if pointer && input.pointer.is_none() {
      let proxy = seat.get_pointer(qh, ());
      input.shape = input
        .shapes
        .as_ref()
        .map(|shapes| shapes.get_pointer(&proxy, qh, ()));
      input.pointer = Some(proxy);
    } else if !pointer && let Some(old) = input.pointer.take() {
      if let Some(shape) = input.shape.take() {
        shape.destroy();
      }
      if old.version() >= 3 {
        old.release();
      }
    }
  }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
  fn event(
    state: &mut Self,
    _: &wl_keyboard::WlKeyboard,
    event: wl_keyboard::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      wl_keyboard::Event::Keymap { format, fd, size } => {
        if !matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)) {
          return;
        }
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        // SAFETY: the compositor hands over a keymap fd of `size` bytes;
        // xkbcommon maps it read-only.
        let keymap = unsafe {
          xkb::Keymap::new_from_fd(
            &context,
            fd,
            size as usize,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
          )
        };
        match keymap {
          Ok(Some(keymap)) => state.input.xkb = Some(xkb::State::new(&keymap)),
          _ => eprintln!("shingle-clock: cannot compile the keymap"),
        }
      }
      wl_keyboard::Event::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
        ..
      } => {
        if let Some(xkb_state) = state.input.xkb.as_mut() {
          xkb_state.update_mask(
            mods_depressed,
            mods_latched,
            mods_locked,
            0,
            0,
            group,
          );
        }
      }
      wl_keyboard::Event::Key {
        key,
        state: WEnum::Value(wl_keyboard::KeyState::Pressed),
        ..
      } => {
        let Some(xkb_state) = &state.input.xkb else {
          return;
        };
        let keysym = xkb_state.key_get_one_sym(xkb::Keycode::new(key + 8));
        let shift = state.shift();
        if let Some(action) =
          translate(keysym).and_then(|key| key_action(key, shift))
        {
          state.navigate(action);
        }
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
  fn event(
    state: &mut Self,
    _: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let horizontal = |axis: &WEnum<wl_pointer::Axis>| {
      matches!(axis, WEnum::Value(wl_pointer::Axis::HorizontalScroll))
    };
    match event {
      wl_pointer::Event::Enter {
        serial,
        surface_x,
        surface_y,
        ..
      } => {
        state.input.enter = serial;
        state.input.at = (surface_x, surface_y);
        if let Some(shape) = &state.input.shape {
          shape.set_shape(serial, wp_cursor_shape_device_v1::Shape::Default);
        }
        state.input.hand = false;
        state.update_cursor();
      }
      wl_pointer::Event::Motion {
        surface_x,
        surface_y,
        ..
      } => {
        state.input.at = (surface_x, surface_y);
        state.update_cursor();
      }
      wl_pointer::Event::Button {
        button,
        state: WEnum::Value(wl_pointer::ButtonState::Pressed),
        ..
      } if button == BUTTON_LEFT => {
        if let Some(action) = state
          .layout_point()
          .and_then(|(x, y)| state.widget.click(x, y))
        {
          state.navigate(action);
        }
      }
      wl_pointer::Event::AxisDiscrete { axis, discrete } => {
        state.input.wheel.discrete(horizontal(&axis), discrete);
      }
      wl_pointer::Event::Axis { axis, value, .. } => {
        state.input.wheel.smooth(horizontal(&axis), value);
      }
      wl_pointer::Event::Frame => {
        let (vertical, sideways) = state.input.wheel.frame();
        let shift = state.shift();
        // A step per click, at most a year's worth a frame.
        for (steps, years) in [(vertical, shift), (sideways, true)] {
          let Some(action) = wheel_action(steps, years) else {
            continue;
          };
          for _ in 0..steps.unsigned_abs().min(12) {
            state.navigate(action);
          }
        }
      }
      _ => {}
    }
  }
}

/// `BTN_LEFT`.
const BUTTON_LEFT: u32 = 0x110;

impl Dispatch<XdgWmBase, ()> for State {
  fn event(
    _: &mut Self,
    proxy: &XdgWmBase,
    event: xdg_wm_base::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let xdg_wm_base::Event::Ping { serial } = event {
      proxy.pong(serial);
    }
  }
}

impl Dispatch<XdgToplevel, ()> for State {
  fn event(
    state: &mut Self,
    _: &XdgToplevel,
    event: xdg_toplevel::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      xdg_toplevel::Event::Configure { width, height, .. } => {
        if let Some(Shown {
          role: Role::Window { pending, .. },
          ..
        }) = state.shown.as_mut()
        {
          *pending =
            (width > 0 && height > 0).then_some((width as u32, height as u32));
        }
      }
      xdg_toplevel::Event::Close => {
        state.trace(json!({"event": "closed"}));
        state.closed = true;
      }
      _ => {}
    }
  }
}

impl Dispatch<XdgSurface, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &XdgSurface,
    event: xdg_surface::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let xdg_surface::Event::Configure { serial } = event else {
      return;
    };
    proxy.ack_configure(serial);
    let Some(shown) = state.shown.as_mut() else {
      return;
    };
    let Role::Window { pending, .. } = &shown.role else {
      return;
    };
    let size = pending.unwrap_or(shown.requested);
    shown.sized = pending.is_some();
    if shown.configured != Some(size) {
      shown.configured = Some(size);
      state.dirty = true;
      state.reason = "configure";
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
  WpCursorShapeManagerV1,
  WpCursorShapeDeviceV1,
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
