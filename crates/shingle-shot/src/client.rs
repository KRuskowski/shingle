//! The Wayland side: the capture of every output, an overlay layer
//! surface per output showing it frozen, the keyboard and the pointer,
//! the clipboard, and the event loop (docs/design/screenshot.md,
//! sections 2 and 6).

use std::{
  os::fd::AsRawFd,
  path::PathBuf,
  time::{Duration, Instant},
};

use calloop::{
  EventLoop, LoopHandle, RegistrationToken,
  channel::{self, Event as ChannelEvent},
  signals::{Signal, Signals},
  timer::{TimeoutAction, Timer},
};
use calloop_wayland_source::WaylandSource;
use serde_json::{Value, json};
use shingle_config::ScreenshotConfig;
use shingle_screenshot::Outcome;
use shingle_shot::{
  cli::Arguments,
  clipboard::{self, Image, MIME_TYPES},
  daemon::Notifier,
  geometry::{Handle, Rect, Scale},
  model::{Cursor, Effect, Finish, Key, Model, Modifiers, Output, Window},
  render::{self, BarBackdrop, Frozen, Items, Scene},
  save,
  shm::ShmBuffer,
  text::Font,
  views::{self, View},
};
use wayland_client::{
  Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child,
  globals::{GlobalListContents, registry_queue_init},
  protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device,
    wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard,
    wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
  },
};
use wayland_protocols::wp::{
  cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape as CursorShape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
  },
  viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
  zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};
use xkbcommon::xkb;

/// evdev's left button.
const BTN_LEFT: u32 = 0x110;
/// How long the capture of every output may take.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(2);

/// How the run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
  /// Saved or copied, and done serving.
  Done,
  /// Esc, a signal or the compositor closed the surfaces.
  Cancelled,
  /// Something failed; already reported.
  Failed,
}

struct Keyboard {
  proxy: wl_keyboard::WlKeyboard,
  state: Option<xkb::State>,
  rate: i32,
  delay: i32,
  repeat: Option<(u32, RegistrationToken)>,
}

struct Pointer {
  proxy: wl_pointer::WlPointer,
  shape: Option<WpCursorShapeDeviceV1>,
  enter_serial: u32,
  surface: Option<usize>,
  at: (f64, f64),
  cursor: Option<Cursor>,
}

/// One output's surface and what it shows.
struct OutputSurface {
  name: Option<String>,
  surface: wl_surface::WlSurface,
  layer: ZwlrLayerSurfaceV1,
  viewport: Option<WpViewport>,
  /// The size the compositor configured, logical.
  logical: Option<(u32, u32)>,
  /// The capture, B, G, R, A.
  frozen: Vec<u8>,
  /// The capture's size.
  size: (u32, u32),
  buffers: Vec<ShmBuffer>,
  frame_pending: bool,
  /// What the last frame showed.
  items: Option<Items>,
  backdrop: Option<BarBackdrop>,
}

impl OutputSurface {
  fn frozen(&self) -> Frozen<'_> {
    Frozen {
      bgra: &self.frozen,
      width: self.size.0,
      height: self.size.1,
    }
  }

  fn scale(&self) -> Scale {
    self.logical.map_or(Scale { x: 1.0, y: 1.0 }, |logical| {
      Scale::between(logical, self.size)
    })
  }
}

struct State {
  connection: Connection,
  handle: LoopHandle<'static, State>,
  shm: wl_shm::WlShm,
  surfaces: Vec<OutputSurface>,
  cursor_shapes: Option<WpCursorShapeManagerV1>,
  data_device: Option<wl_data_device::WlDataDevice>,
  data_manager: Option<wl_data_device_manager::WlDataDeviceManager>,
  xkb: xkb::Context,
  keyboard: Option<Keyboard>,
  pointer: Option<Pointer>,
  model: Model,
  font: Font,
  dim: f32,
  /// The views from IPC, once they came, to map onto the outputs.
  views: Option<Vec<View>>,
  /// The output `--output` asked for, until it can be chosen.
  wanted_output: Option<Option<String>>,
  /// The serial of the last key or button, for the selection.
  serial: u32,
  finish: Option<Finish>,
  /// The copy being served, until another selection replaces it.
  source: Option<wl_data_source::WlDataSource>,
  image: Option<Image>,
  save_directory: PathBuf,
  save_path: Option<PathBuf>,
  notifier: Notifier,
  trace: bool,
  timing: bool,
  started: Instant,
  first_frame: bool,
  traced: String,
  exit: Option<Exit>,
}

/// What the IPC thread sends.
enum FromIpc {
  /// The views, or why there are none.
  Views(Result<Vec<View>, String>),
  /// The focused output's name.
  Focused(Option<String>),
}

/// Runs the tool; returns its exit status: 0 when the image was saved or
/// copied, 1 when cancelled or failed.
pub fn run(
  arguments: Arguments,
  config: ScreenshotConfig,
  notifier: &mut Notifier,
  started: Instant,
) -> Result<u8, String> {
  let connection = Connection::connect_to_env()
    .map_err(|error| format!("cannot connect to Wayland: {error}"))?;
  let (globals, queue) = registry_queue_init::<State>(&connection)
    .map_err(|error| format!("Wayland registry: {error}"))?;
  let qh = queue.handle();
  // The copies first, so that the compositor works on them while the
  // rest is set up.
  let mut capture = shingle_screenshot::Capture::new(&connection, &globals)?;
  let captured = capture.bind_outputs(&globals);
  capture.request(&captured);
  if arguments.timing {
    eprintln!(
      "shingle-shot: capture asked for after {:.1} ms",
      started.elapsed().as_secs_f64() * 1000.0
    );
  }
  let compositor: wl_compositor::WlCompositor = globals
    .bind(&qh, 4..=6, ())
    .map_err(|error| format!("wl_compositor: {error}"))?;
  let shm: wl_shm::WlShm = globals
    .bind(&qh, 1..=1, ())
    .map_err(|error| format!("wl_shm: {error}"))?;
  let layer_shell: ZwlrLayerShellV1 = globals
    .bind(&qh, 1..=4, ())
    .map_err(|_| "the compositor has no zwlr_layer_shell_v1".to_owned())?;
  let seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=7, ()).ok();
  let data_manager: Option<wl_data_device_manager::WlDataDeviceManager> =
    globals.bind(&qh, 1..=3, ()).ok();
  let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
  let cursor_shapes: Option<WpCursorShapeManagerV1> =
    globals.bind(&qh, 1..=1, ()).ok();
  let data_device = match (&data_manager, &seat) {
    (Some(manager), Some(seat)) => Some(manager.get_data_device(seat, &qh, ())),
    _ => None,
  };
  let (ipc_sender, ipc_receiver) = channel::channel::<FromIpc>();
  if let Some(socket) = crate::ipc_socket() {
    let wants_focus = matches!(arguments.output, Some(None));
    let sender = ipc_sender.clone();
    let spawned =
      std::thread::Builder::new()
        .name("ipc".to_owned())
        .spawn(move || {
          if wants_focus {
            let _ = sender.send(FromIpc::Focused(focused_output(&socket)));
          }
          let _ = sender.send(FromIpc::Views(views::list_views(&socket)));
        });
    if let Err(error) = spawned {
      eprintln!("shingle-shot: no window rectangles: {error}");
    }
  } else if matches!(arguments.output, Some(None)) {
    let _ = ipc_sender.send(FromIpc::Focused(None));
  }
  drop(ipc_sender);
  let outcomes = capture.wait(CAPTURE_TIMEOUT);
  if arguments.timing {
    eprintln!(
      "shingle-shot: capture ready after {:.1} ms",
      started.elapsed().as_secs_f64() * 1000.0
    );
  }
  let mut shots = captured
    .iter()
    .filter_map(|(global, _)| match outcomes.get(global) {
      Some(finished) => match &finished.outcome {
        Outcome::Captured(shot) => Some((*global, shot.clone())),
        other => {
          eprintln!(
            "shingle-shot: output {} not captured: {other:?}",
            finished.name.as_deref().unwrap_or("?")
          );
          None
        }
      },
      None => None,
    })
    .collect::<Vec<_>>();
  if shots.is_empty() {
    return Err("no output could be captured".to_owned());
  }
  shots.sort_by_key(|(global, _)| *global);
  let mut surfaces = Vec::new();
  for (index, (global, shot)) in shots.into_iter().enumerate() {
    let Some(info) = globals
      .contents()
      .clone_list()
      .into_iter()
      .find(|candidate| candidate.name == global)
    else {
      continue;
    };
    let output: wl_output::WlOutput =
      globals
        .registry()
        .bind(global, info.version.min(4), &qh, ());
    let surface = compositor.create_surface(&qh, index);
    let layer = layer_shell.get_layer_surface(
      &surface,
      Some(&output),
      zwlr_layer_shell_v1::Layer::Overlay,
      "shingle-shot".to_owned(),
      &qh,
      index,
    );
    use zwlr_layer_surface_v1::Anchor;
    layer
      .set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    layer.set_exclusive_zone(-1);
    layer.set_size(0, 0);
    layer.set_keyboard_interactivity(
      zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
    );
    let viewport = viewporter
      .as_ref()
      .map(|viewporter| viewporter.get_viewport(&surface, &qh, ()));
    surface.commit();
    surfaces.push(OutputSurface {
      name: shot.name.clone(),
      surface,
      layer,
      viewport,
      logical: None,
      size: (shot.width, shot.height),
      frozen: shot.bgra,
      buffers: Vec::new(),
      frame_pending: false,
      items: None,
      backdrop: None,
    });
  }
  let _ = connection.flush();
  let outputs = surfaces
    .iter()
    .map(|surface| Output {
      name: surface.name.clone(),
      size: surface.size,
      scale: Scale { x: 1.0, y: 1.0 },
    })
    .collect();
  let font = Font::bundled();
  let mut model = Model::new(outputs, &config, Box::new(font.clone()));
  if let Some(action) = arguments.action {
    model.action = action;
  }
  let var = |name: &str| crate::var(name);
  let save_directory = save::directory(&config.directory, var, |path| {
    std::fs::read_to_string(path).ok()
  });

  let mut event_loop = EventLoop::<State>::try_new()
    .map_err(|error| format!("event loop: {error}"))?;
  let handle = event_loop.handle();
  WaylandSource::new(connection.clone(), queue)
    .insert(handle.clone())
    .map_err(|error| format!("Wayland source: {error}"))?;
  let signals =
    Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP])
      .map_err(|error| format!("signals: {error}"))?;
  handle
    .insert_source(signals, |_, _, state| {
      state.exit.get_or_insert(Exit::Cancelled);
    })
    .map_err(|error| format!("signals: {error}"))?;
  handle
    .insert_source(ipc_receiver, |event, _, state: &mut State| {
      if let ChannelEvent::Msg(message) = event {
        state.take_ipc(message);
      }
    })
    .map_err(|error| format!("IPC: {error}"))?;
  let mut state = State {
    connection,
    handle,
    shm,
    surfaces,
    cursor_shapes,
    data_device,
    data_manager,
    xkb: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
    keyboard: None,
    pointer: None,
    model,
    font,
    dim: config.dim as f32,
    views: None,
    wanted_output: arguments.output.clone(),
    serial: 0,
    finish: None,
    source: None,
    image: None,
    save_directory,
    save_path: arguments.path.clone(),
    notifier: std::mem::replace(notifier, Notifier::none()),
    trace: arguments.trace,
    timing: arguments.timing,
    started,
    first_frame: false,
    traced: String::new(),
    exit: None,
  };
  // A named output can be chosen at once.
  if let Some(Some(name)) = &state.wanted_output {
    let name = name.clone();
    state.choose_output(Some(name));
  }
  drop(seat);
  while state.exit.is_none() {
    event_loop
      .dispatch(None, &mut state)
      .map_err(|error| format!("event loop: {error}"))?;
    state.turn(&qh);
  }
  state.close_surfaces();
  if let Some(source) = state.source.take() {
    source.destroy();
  }
  let _ = state.connection.flush();
  *notifier = std::mem::replace(&mut state.notifier, Notifier::none());
  state.trace_event(json!({"event": "exit", "how": format!("{:?}",
    state.exit)}));
  Ok(match state.exit {
    Some(Exit::Done) => 0,
    _ => 1,
  })
}

/// The name of the output Wayfire IPC says is focused.
fn focused_output(socket: &std::path::Path) -> Option<String> {
  let mut stream = std::os::unix::net::UnixStream::connect(socket).ok()?;
  let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
  let reply =
    views::request(&mut stream, "window-rules/get-focused-output").ok()?;
  reply["info"]["name"].as_str().map(str::to_owned)
}

/// Sends standard input, output and error to /dev/null, so that a caller
/// that reads the output to its end is not held by the background
/// process.
fn detach_stdio() {
  let Ok(null) = std::fs::OpenOptions::new()
    .read(true)
    .write(true)
    .open("/dev/null")
  else {
    return;
  };
  for fd in 0..3 {
    // SAFETY: dup2 onto the standard descriptors, which stay valid.
    unsafe { libc::dup2(null.as_raw_fd(), fd) };
  }
}

impl State {
  fn trace_event(&self, value: Value) {
    if self.trace {
      println!("{value}");
    }
  }

  fn fail(&mut self, message: impl std::fmt::Display) {
    eprintln!("shingle-shot: {message}");
    self.exit.get_or_insert(Exit::Failed);
  }

  /// What one loop turn does after the events: finishing, drawing and
  /// the trace.
  fn turn(&mut self, qh: &QueueHandle<Self>) {
    if let Some(finish) = self.finish.take() {
      self.finish(finish, qh);
    }
    if self.exit.is_some() || self.surfaces.is_empty() {
      return;
    }
    for index in 0..self.surfaces.len() {
      self.draw(index, qh);
    }
    self.update_cursor();
    if self.trace {
      let state = self.model.describe();
      let text = state.to_string();
      if text != self.traced {
        self.traced = text;
        let mut event = state;
        event["event"] = json!("state");
        event["ms"] = json!(self.started.elapsed().as_secs_f64() * 1000.0);
        println!("{event}");
      }
    }
  }

  fn apply(&mut self, effect: Effect) {
    match effect {
      Effect::None | Effect::Redraw => {}
      Effect::Cancel => {
        self.trace_event(json!({"event": "cancel"}));
        self.exit.get_or_insert(Exit::Cancelled);
      }
      Effect::Finish(finish) => self.finish = Some(finish),
    }
  }

  fn take_ipc(&mut self, message: FromIpc) {
    match message {
      FromIpc::Views(Ok(views)) => {
        self.views = Some(views);
        self.map_views();
      }
      FromIpc::Views(Err(error)) => {
        eprintln!("shingle-shot: no window rectangles: {error}");
      }
      FromIpc::Focused(name) => {
        if matches!(self.wanted_output, Some(None)) {
          self.choose_output(name);
        }
      }
    }
  }

  /// Chooses all of the output `name`, else the first.
  fn choose_output(&mut self, name: Option<String>) {
    self.wanted_output = None;
    let index = name
      .and_then(|name| {
        self
          .surfaces
          .iter()
          .position(|surface| surface.name.as_deref() == Some(name.as_str()))
      })
      .unwrap_or(0);
    let effect = self.model.select_output(index);
    self.apply(effect);
  }

  /// The IPC's views as rectangles on the outputs, once their scales are
  /// known.
  fn map_views(&mut self) {
    let Some(views) = &self.views else {
      return;
    };
    let windows = views
      .iter()
      .filter_map(|view| {
        let output = self
          .surfaces
          .iter()
          .position(|surface| surface.name.as_deref() == Some(&view.output))?;
        let surface = &self.surfaces[output];
        let (x, y, width, height) = view.geometry;
        let rect =
          surface
            .scale()
            .rect(x, y, width, height)
            .intersect(Rect::new(
              0,
              0,
              surface.size.0 as i32,
              surface.size.1 as i32,
            ));
        (!rect.is_empty()).then(|| Window {
          output,
          rect,
          title: view.title.clone(),
        })
      })
      .collect();
    self.model.windows = windows;
  }

  /// Draws what changed on surface `index` into a free buffer and
  /// commits it.
  fn draw(&mut self, index: usize, qh: &QueueHandle<Self>) {
    let surface = &self.surfaces[index];
    if surface.frame_pending {
      return;
    }
    let Some(logical) = surface.logical else {
      return;
    };
    let scale = surface.scale();
    if self.model.outputs[index].scale != scale {
      self.model.outputs[index].scale = scale;
      self.map_views();
    }
    let bar = self
      .model
      .toolbar()
      .filter(|(output, _)| *output == index)
      .map(|(_, bar)| bar);
    // The frosted panel behind the toolbar or the mode bar.
    let panel = render::panel_rect(&self.model, index);
    let surface = &mut self.surfaces[index];
    if let Some(panel) = panel
      && surface
        .backdrop
        .as_ref()
        .is_none_or(|backdrop| backdrop.key != (index, panel))
    {
      surface.backdrop =
        Some(BarBackdrop::new(index, panel, &surface.frozen(), scale));
    }
    let surface = &self.surfaces[index];
    let scene = Scene {
      model: &self.model,
      output: index,
      frozen: surface.frozen(),
      scale,
      font: &self.font,
      dim: self.dim,
    };
    let items = render::items(&scene, bar.as_ref());
    let whole = Rect::new(0, 0, surface.size.0 as i32, surface.size.1 as i32);
    let damage = match &surface.items {
      None => vec![whole],
      Some(previous) => items.damage(previous),
    };
    if damage.is_empty() {
      return;
    }
    let size = surface.size;
    let surface = &mut self.surfaces[index];
    if surface
      .buffers
      .first()
      .is_some_and(|buffer| (buffer.width, buffer.height) != size)
    {
      surface.buffers.clear();
    }
    while surface.buffers.len() < 2 {
      let number = surface.buffers.len();
      match ShmBuffer::new(&self.shm, qh, size.0, size.1, (index, number)) {
        Ok(buffer) => surface.buffers.push(buffer),
        Err(error) => return self.fail(format!("shared memory: {error}")),
      }
    }
    for buffer in &mut surface.buffers {
      buffer
        .stale
        .extend(damage.iter().map(|rect| rect.intersect(whole)));
    }
    let Some(chosen) = surface.buffers.iter().position(|buffer| !buffer.busy)
    else {
      return;
    };
    let stale =
      render::merge(std::mem::take(&mut surface.buffers[chosen].stale));
    let surface = &self.surfaces[index];
    let scene = Scene {
      model: &self.model,
      output: index,
      frozen: surface.frozen(),
      scale,
      font: &self.font,
      dim: self.dim,
    };
    let backdrop = surface.backdrop.as_ref();
    let drawn = stale
      .iter()
      .map(|area| (*area, render::draw(&scene, *area, bar.as_ref(), backdrop)))
      .collect::<Vec<_>>();
    let surface = &mut self.surfaces[index];
    let buffer = &mut surface.buffers[chosen];
    for (area, pixmap) in &drawn {
      render::blit(pixmap, *area, buffer.pixels(), size.0);
    }
    buffer.busy = true;
    match &surface.viewport {
      Some(viewport) => {
        surface.surface.set_buffer_scale(1);
        viewport.set_destination(logical.0 as i32, logical.1 as i32);
      }
      None => {
        let factor = (scale.x.round() as i32).max(1);
        surface.surface.set_buffer_scale(factor);
      }
    }
    surface.surface.attach(Some(&buffer.buffer), 0, 0);
    for rect in &damage {
      surface
        .surface
        .damage_buffer(rect.x, rect.y, rect.width, rect.height);
    }
    surface.surface.frame(qh, index);
    surface.frame_pending = true;
    surface.surface.commit();
    let first = surface.items.is_none();
    surface.items = Some(items);
    if first {
      let ms = self.started.elapsed().as_secs_f64() * 1000.0;
      let name = self.surfaces[index].name.clone();
      self.trace_event(json!({
        "event": "shown", "output": name, "ms": ms,
        "logical": [logical.0, logical.1], "buffer": [size.0, size.1],
        "scale": scale.x,
      }));
      if self.timing && !self.first_frame {
        eprintln!("shingle-shot: first frame after {ms:.1} ms");
      }
      self.first_frame = true;
    }
  }

  fn close_surfaces(&mut self) {
    for surface in self.surfaces.drain(..) {
      surface.layer.destroy();
      if let Some(viewport) = &surface.viewport {
        viewport.destroy();
      }
      surface.surface.destroy();
    }
    if let Some(pointer) = &mut self.pointer {
      pointer.surface = None;
    }
    if let Some((_, token)) = self
      .keyboard
      .as_mut()
      .and_then(|keyboard| keyboard.repeat.take())
    {
      self.handle.remove(token);
    }
  }

  /// Exports the region, sets the selection and closes the surfaces at
  /// once, then saves; a copy is served until another replaces it.
  fn finish(&mut self, finish: Finish, qh: &QueueHandle<Self>) {
    let Some((output, region)) = self.model.selection else {
      return;
    };
    let surface = &self.surfaces[output];
    let pixmap = render::export(
      &surface.frozen(),
      region,
      self.model.document.annotations(),
      &self.font,
    );
    let image = Image::default();
    if let Err(error) =
      image.encode_in_thread(move || render::encode_png(&pixmap))
    {
      return self.fail(format!("cannot encode: {error}"));
    }
    let mut copied = false;
    if finish.copies() {
      match (&self.data_manager, &self.data_device) {
        (Some(manager), Some(device)) => {
          let source = manager.create_data_source(qh, ());
          for mime in MIME_TYPES {
            source.offer(mime.to_owned());
          }
          device.set_selection(Some(&source), self.serial);
          self.source = Some(source);
          self.image = Some(image.clone());
          copied = true;
        }
        _ => eprintln!("shingle-shot: the compositor has no clipboard"),
      }
    }
    self.close_surfaces();
    let _ = self.connection.flush();
    self.trace_event(json!({
      "event": "closed", "ms": self.started.elapsed().as_secs_f64() * 1000.0,
    }));
    let mut failed = finish.copies() && !copied;
    if finish.saves() {
      let path = save::target(
        self.save_path.as_deref(),
        &self.save_directory,
        save::Stamp::now(),
      );
      let saved = image.wait().and_then(|png| {
        save::write(&path, &png)
          .map(|()| png.len())
          .map_err(|error| format!("cannot write {}: {error}", path.display()))
      });
      match saved {
        Ok(bytes) => {
          if self.trace {
            self.trace_event(json!({
              "event": "saved", "path": path, "bytes": bytes,
              "width": region.width, "height": region.height,
            }));
          } else {
            println!("{}", path.display());
          }
        }
        Err(error) => {
          eprintln!("shingle-shot: {error}");
          failed = true;
        }
      }
    }
    if !copied {
      self.exit = Some(if failed { Exit::Failed } else { Exit::Done });
      return;
    }
    let bytes = image.wait().map(|png| png.len()).unwrap_or(0);
    self.trace_event(json!({
      "event": "copied", "bytes": bytes, "pid": std::process::id(),
      "mime": MIME_TYPES,
    }));
    // The command returns now; this process serves the copy on.
    if self.notifier.waiting() {
      self.notifier.finished(u8::from(failed));
      if !self.trace {
        detach_stdio();
      }
    }
  }

  fn update_cursor(&mut self) {
    let cursor = self.model.cursor();
    let Some(pointer) = &mut self.pointer else {
      return;
    };
    if pointer.cursor == Some(cursor) || pointer.surface.is_none() {
      return;
    }
    let Some(shape) = &pointer.shape else {
      return;
    };
    pointer.cursor = Some(cursor);
    let named = match cursor {
      Cursor::Crosshair => CursorShape::Crosshair,
      Cursor::Default => CursorShape::Default,
      Cursor::Move => CursorShape::Move,
      Cursor::Text => CursorShape::Text,
      Cursor::Resize(handle) => match handle {
        Handle::TopLeft | Handle::BottomRight => CursorShape::NwseResize,
        Handle::TopRight | Handle::BottomLeft => CursorShape::NeswResize,
        Handle::Top | Handle::Bottom => CursorShape::NsResize,
        Handle::Left | Handle::Right => CursorShape::EwResize,
      },
    };
    shape.set_shape(pointer.enter_serial, named);
  }

  fn modifiers(&self) -> Modifiers {
    let Some(state) = self.keyboard.as_ref().and_then(|k| k.state.as_ref())
    else {
      return Modifiers::default();
    };
    let active =
      |name: &str| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
    Modifiers {
      ctrl: active(xkb::MOD_NAME_CTRL),
      shift: active(xkb::MOD_NAME_SHIFT),
      alt: active(xkb::MOD_NAME_ALT),
    }
  }

  /// The key `code` (evdev) as the model's key.
  fn translate(&self, code: u32) -> Option<Key> {
    let state = self.keyboard.as_ref()?.state.as_ref()?;
    let keycode = xkb::Keycode::new(code + 8);
    let keysym = state.key_get_one_sym(keycode);
    let text = state.key_get_utf8(keycode);
    translate(keysym, &text, self.modifiers())
  }

  fn key(&mut self, code: u32, pressed: bool) {
    if !pressed {
      if let Some(keyboard) = &mut self.keyboard
        && keyboard.repeat.is_some_and(|(held, _)| held == code)
        && let Some((_, token)) = keyboard.repeat.take()
      {
        self.handle.remove(token);
      }
      return;
    }
    let Some(key) = self.translate(code) else {
      return;
    };
    let effect = self.model.key(key, self.modifiers());
    self.apply(effect);
    let repeats = self
      .keyboard
      .as_ref()
      .and_then(|keyboard| keyboard.state.as_ref())
      .is_some_and(|state| {
        state.get_keymap().key_repeats(xkb::Keycode::new(code + 8))
      });
    if repeats && self.exit.is_none() && self.finish.is_none() {
      self.start_repeat(code);
    }
  }

  fn start_repeat(&mut self, code: u32) {
    let Some(keyboard) = &mut self.keyboard else {
      return;
    };
    if let Some((_, token)) = keyboard.repeat.take() {
      self.handle.remove(token);
    }
    if keyboard.rate <= 0 {
      return;
    }
    let delay = Duration::from_millis(keyboard.delay.max(0) as u64);
    let interval = Duration::from_millis((1000 / keyboard.rate.max(1)) as u64);
    let token = self.handle.insert_source(
      Timer::from_duration(delay),
      move |_, _, state: &mut State| {
        if let Some(key) = state.translate(code) {
          let effect = state.model.key(key, state.modifiers());
          state.apply(effect);
        }
        TimeoutAction::ToDuration(interval)
      },
    );
    if let (Ok(token), Some(keyboard)) = (token, &mut self.keyboard) {
      keyboard.repeat = Some((code, token));
    }
  }

  fn pointer_moved(&mut self) {
    let Some(pointer) = &self.pointer else {
      return;
    };
    let Some(index) = pointer.surface else {
      return;
    };
    let Some(surface) = self.surfaces.get(index) else {
      return;
    };
    let point = surface.scale().point(pointer.at.0, pointer.at.1);
    let effect = self.model.pointer_motion(index, point);
    self.apply(effect);
  }
}

/// The model's key for `keysym` with `text` under `modifiers`.
fn translate(
  keysym: xkb::Keysym,
  text: &str,
  modifiers: Modifiers,
) -> Option<Key> {
  use xkb::keysyms;
  Some(match keysym.raw() {
    keysyms::KEY_Return | keysyms::KEY_KP_Enter => Key::Enter,
    keysyms::KEY_Escape => Key::Escape,
    keysyms::KEY_BackSpace => Key::Backspace,
    keysyms::KEY_Delete | keysyms::KEY_KP_Delete => Key::Delete,
    keysyms::KEY_Left | keysyms::KEY_KP_Left => Key::Left,
    keysyms::KEY_Right | keysyms::KEY_KP_Right => Key::Right,
    keysyms::KEY_Up | keysyms::KEY_KP_Up => Key::Up,
    keysyms::KEY_Down | keysyms::KEY_KP_Down => Key::Down,
    keysyms::KEY_space if !modifiers.ctrl => Key::Space,
    _ => {
      if modifiers.ctrl || modifiers.alt {
        let character = xkb::keysym_to_utf32(keysym);
        let character =
          char::from_u32(character).filter(|c| !c.is_control())?;
        return Some(Key::Char(character.to_lowercase().next()?));
      }
      let text = text
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
      if text.is_empty() {
        return None;
      }
      Key::Text(text)
    }
  })
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
  fn event(
    state: &mut Self,
    proxy: &ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    index: &usize,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      zwlr_layer_surface_v1::Event::Configure {
        serial,
        width,
        height,
      } => {
        proxy.ack_configure(serial);
        if width > 0
          && height > 0
          && let Some(surface) = state.surfaces.get_mut(*index)
          && surface.logical != Some((width, height))
        {
          surface.logical = Some((width, height));
          // Everything again at the new scale.
          surface.items = None;
          surface.backdrop = None;
          for buffer in &mut surface.buffers {
            buffer.stale.push(Rect::new(
              0,
              0,
              buffer.width as i32,
              buffer.height as i32,
            ));
          }
        }
      }
      zwlr_layer_surface_v1::Event::Closed => {
        state.exit.get_or_insert(Exit::Cancelled);
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_callback::WlCallback, usize> for State {
  fn event(
    state: &mut Self,
    _: &wl_callback::WlCallback,
    event: wl_callback::Event,
    index: &usize,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_callback::Event::Done { .. } = event
      && let Some(surface) = state.surfaces.get_mut(*index)
    {
      surface.frame_pending = false;
    }
  }
}

impl Dispatch<wl_buffer::WlBuffer, (usize, usize)> for State {
  fn event(
    state: &mut Self,
    proxy: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    &(index, number): &(usize, usize),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_buffer::Event::Release = event
      && let Some(buffer) = state
        .surfaces
        .get_mut(index)
        .and_then(|surface| surface.buffers.get_mut(number))
      && buffer.buffer == *proxy
    {
      buffer.busy = false;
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
    let keyboard = capabilities.contains(wl_seat::Capability::Keyboard);
    if keyboard && state.keyboard.is_none() {
      state.keyboard = Some(Keyboard {
        proxy: seat.get_keyboard(qh, ()),
        state: None,
        rate: 25,
        delay: 600,
        repeat: None,
      });
    } else if !keyboard
      && let Some(old) = state.keyboard.take()
      && old.proxy.version() >= 3
    {
      old.proxy.release();
    }
    let pointer = capabilities.contains(wl_seat::Capability::Pointer);
    if pointer && state.pointer.is_none() {
      let proxy = seat.get_pointer(qh, ());
      let shape = state
        .cursor_shapes
        .as_ref()
        .map(|manager| manager.get_pointer(&proxy, qh, ()));
      state.pointer = Some(Pointer {
        proxy,
        shape,
        enter_serial: 0,
        surface: None,
        at: (0.0, 0.0),
        cursor: None,
      });
    } else if !pointer && let Some(old) = state.pointer.take() {
      if let Some(shape) = old.shape {
        shape.destroy();
      }
      if old.proxy.version() >= 3 {
        old.proxy.release();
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
        // SAFETY: the compositor hands over a keymap fd of `size` bytes;
        // xkbcommon maps it read-only.
        let keymap = unsafe {
          xkb::Keymap::new_from_fd(
            &state.xkb,
            fd,
            size as usize,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
          )
        };
        match keymap {
          Ok(Some(keymap)) => {
            if let Some(keyboard) = &mut state.keyboard {
              keyboard.state = Some(xkb::State::new(&keymap));
            }
          }
          _ => state.fail("cannot compile the compositor's keymap"),
        }
      }
      wl_keyboard::Event::Enter { serial, .. } => state.serial = serial,
      wl_keyboard::Event::Modifiers {
        serial,
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
      } => {
        state.serial = serial;
        if let Some(xkb_state) =
          state.keyboard.as_mut().and_then(|k| k.state.as_mut())
        {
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
      wl_keyboard::Event::RepeatInfo { rate, delay } => {
        if let Some(keyboard) = &mut state.keyboard {
          keyboard.rate = rate;
          keyboard.delay = delay;
        }
      }
      wl_keyboard::Event::Key {
        serial,
        key,
        state: WEnum::Value(key_state),
        ..
      } => {
        state.serial = serial;
        if !state.surfaces.is_empty() {
          state.key(key, key_state == wl_keyboard::KeyState::Pressed);
        }
      }
      wl_keyboard::Event::Leave { .. } => {
        if let Some((_, token)) =
          state.keyboard.as_mut().and_then(|k| k.repeat.take())
        {
          state.handle.remove(token);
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
    match event {
      wl_pointer::Event::Enter {
        serial,
        surface,
        surface_x,
        surface_y,
      } => {
        if let Some(pointer) = &mut state.pointer {
          pointer.enter_serial = serial;
          pointer.surface = surface.data::<usize>().copied();
          pointer.at = (surface_x, surface_y);
          pointer.cursor = None;
        }
        state.pointer_moved();
      }
      wl_pointer::Event::Leave { .. } => {
        if let Some(pointer) = &mut state.pointer {
          pointer.surface = None;
        }
      }
      wl_pointer::Event::Motion {
        surface_x,
        surface_y,
        ..
      } => {
        if let Some(pointer) = &mut state.pointer {
          pointer.at = (surface_x, surface_y);
        }
        state.pointer_moved();
      }
      wl_pointer::Event::Button {
        serial,
        button,
        state: WEnum::Value(button_state),
        ..
      } => {
        state.serial = serial;
        if button != BTN_LEFT || state.surfaces.is_empty() {
          return;
        }
        let pressed = button_state == wl_pointer::ButtonState::Pressed;
        let effect = state.model.button(pressed);
        state.apply(effect);
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_data_source::WlDataSource, ()> for State {
  fn event(
    state: &mut Self,
    source: &wl_data_source::WlDataSource,
    event: wl_data_source::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      wl_data_source::Event::Send { mime_type, fd } => {
        let Some(image) = &state.image else {
          return;
        };
        if clipboard::offered(&mime_type) {
          state.trace_event(json!({"event": "paste", "mime": mime_type}));
          if let Err(error) = clipboard::serve(image, fd) {
            eprintln!("shingle-shot: cannot serve a paste: {error}");
          }
        }
      }
      wl_data_source::Event::Cancelled => {
        source.destroy();
        if state.source.as_ref() == Some(source) {
          state.source = None;
          state.trace_event(json!({"event": "replaced"}));
          state.exit.get_or_insert(Exit::Done);
        }
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
  fn event(
    _: &mut Self,
    _: &wl_data_device::WlDataDevice,
    event: wl_data_device::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    // Offers of other clients' selections and drags are not read.
    match event {
      wl_data_device::Event::Selection { id: Some(offer) }
      | wl_data_device::Event::Enter {
        id: Some(offer), ..
      } => offer.destroy(),
      _ => {}
    }
  }

  event_created_child!(State, wl_data_device::WlDataDevice, [
    wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
  ]);
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
  fn event(
    _: &mut Self,
    _: &wl_registry::WlRegistry,
    _: wl_registry::Event,
    _: &GlobalListContents,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
  }
}

impl Dispatch<wl_surface::WlSurface, usize> for State {
  fn event(
    _: &mut Self,
    _: &wl_surface::WlSurface,
    _: wl_surface::Event,
    _: &usize,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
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
  wl_output::WlOutput,
  wl_data_device_manager::WlDataDeviceManager,
  wl_data_offer::WlDataOffer,
  ZwlrLayerShellV1,
  WpCursorShapeManagerV1,
  WpCursorShapeDeviceV1,
  WpViewporter,
  WpViewport,
);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keys_translate() {
    let plain = Modifiers::default();
    let ctrl = Modifiers {
      ctrl: true,
      ..plain
    };
    let sym = xkb::Keysym::new;
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_a), "a", plain),
      Some(Key::Text("a".into()))
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_Z), "\u{1a}", ctrl),
      Some(Key::Char('z'))
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_space), " ", plain),
      Some(Key::Space)
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_KP_Enter), "\r", plain),
      Some(Key::Enter)
    );
    assert_eq!(translate(sym(xkb::keysyms::KEY_Shift_L), "", plain), None);
  }
}
