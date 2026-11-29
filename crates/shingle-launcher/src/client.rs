//! The Wayland side: a full-output overlay layer surface with the
//! keyboard, the pointer, buffers and the event loop
//! (docs/design/launcher.md, sections 2 and 10).

use std::{
  collections::HashSet,
  io::{BufRead, BufReader, Write},
  os::unix::net::{UnixListener, UnixStream},
  path::{Path, PathBuf},
  time::{Duration, Instant, SystemTime},
};

use calloop::{
  Dispatcher, EventLoop, Interest, LoopHandle, Mode, PostAction,
  RegistrationToken,
  channel::{self, Event as ChannelEvent},
  generic::Generic,
  signals::{Signal, Signals},
  timer::{TimeoutAction, Timer},
};
use calloop_wayland_source::WaylandSource;
use serde_json::{Value, json};
use shingle_config::{LauncherStyle, PowerConfig};
use shingle_launcher::{
  backdrop::{self, Blurred, Capture, Placed, Source},
  icon_cache::{CachedIcon, IconStore, cache_path, modified, resolve},
  icons::{IconLookup, IconPaths},
  index::{Index, SearchPaths, save_cache, scan},
  launch::{client_environment, command_line, spawn},
  lucide,
  model::{Button, Effect, Key, Model, Modifiers, Row, Target},
  power::{
    self, PowerAction, PowerEffect, PowerMenu, Ran, RealSystem,
    watch::{self, Watch},
  },
  power_view,
  render::Renderer,
  shm::{ShmBuffer, premultiplied},
  theme::Theme,
  view::{self, Frame, Rect},
};
use shingle_screenshot::{Outcome, pick_capture};
use wayland_client::{
  Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
  globals::{GlobalListContents, registry_queue_init},
  protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer,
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
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
  zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};
use xkbcommon::xkb;

/// evdev codes of the pointer buttons.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
/// Pixels of a wheel step, and how many rows a step scrolls.
const AXIS_STEP: f64 = 15.0;
/// How old an icon cache may be before every icon is looked up again,
/// which finds icons installed into a theme since; a younger cache only
/// has its files' times checked.
const ICON_RECHECK: Duration = Duration::from_secs(24 * 3600);
/// How long the first frame waits for a capture that is not ready when
/// the launcher could draw; after it the first frame shows the veil and
/// the blur fades in over it when it comes, since a copy asked for
/// before the first commit cannot show the launcher however late it is.
const CAPTURE_WAIT: Duration = Duration::from_millis(30);
/// How often the main loop dispatches what the capture thread read for
/// it while that thread waits.
const DISPATCH_ELSEWHERE: Duration = Duration::from_millis(4);
/// How long the capture thread waits for the copies at all.
const CAPTURE_TIMEOUT: Duration = Duration::from_millis(500);
/// How long the minimal style's backdrop takes to fade in, in seconds.
const FADE: f32 = 0.18;

/// A size or position in logical pixels.
type Point = (f32, f32);

/// How the launcher was started.
pub struct Options {
  /// Print one JSON line per frame and per launch.
  pub trace: bool,
  /// Print how long the first frame took.
  pub timing: bool,
  /// When `main` began.
  pub started: Instant,
  /// Where the index cache is written after a rescan.
  pub index_cache: PathBuf,
  /// What the background rescan reads.
  pub search_paths: SearchPaths,
  /// The terminal for terminal entries.
  pub terminal: Option<String>,
  /// Where icons are looked up.
  pub icon_paths: IconPaths,
  /// The icon theme.
  pub icon_theme: String,
  /// The directory of the icon caches.
  pub icon_cache: PathBuf,
  /// The power menu's actions, for the menu and the Session entries.
  pub power: PowerConfig,
  /// What the power actions run with.
  pub power_environment: power::Environment,
}

/// What the instance is: the launcher or the power menu, which the
/// single-instance socket tells a second instance.
pub fn mode_name(power: bool) -> &'static str {
  if power { "power" } else { "launcher" }
}

/// What ended the run.
#[derive(Debug, PartialEq, Eq)]
enum Exit {
  Closed,
  Launched,
  Failed(String),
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
  at: (f64, f64),
  scroll: f64,
}

/// What the capture thread sends.
enum Captured {
  /// The copies are done, or failed, `ms` after `main` began.
  Copied { ms: f64, count: usize },
  /// Each output's blur, which took `ms`.
  Blurred { ms: f64, blurred: Vec<OutputBlur> },
}

/// One output's blur.
struct OutputBlur {
  /// The output's global.
  global: u32,
  /// The capture's size in pixels.
  size: (u32, u32),
  blurred: Blurred,
  /// The blur stretched to [`OutputBlur::size`], made in the capture
  /// thread for the buffer of that size, the usual case; taken once.
  stretched: Option<Vec<u8>>,
  /// When its copy was asked for, which decides whether it can show
  /// ([`backdrop::usable`]).
  requested: Option<Instant>,
}

/// Which output's blur is stretched to which buffer size: (global,
/// width, height).
type ImageKey = (u32, u32, u32);

/// The minimal style's backdrop.
struct Backdrop {
  capture: Capture,
  /// When the first frame stops waiting for the capture.
  deadline: Option<Instant>,
  /// Whether the first frame came before the capture and showed the
  /// veil, which stays until the blur fades in over it.
  veiled: bool,
  blurred: Vec<OutputBlur>,
  /// The blur stretched to the buffer, for (global, width, height).
  image: Option<(ImageKey, Vec<u8>)>,
  /// When the veil and when the blur began to fade in.
  veil_start: Option<Instant>,
  blur_start: Option<Instant>,
  /// What the panel's backdrop shows: the source, the image's key and
  /// the blur's and the veil's opacity.
  shown: Option<(Source, Option<ImageKey>, u32, u32)>,
}

/// The minimal style's panel as last drawn, `ARGB8888` coverage rows
/// ([`backdrop::over`]).
struct Coverage {
  width: u32,
  height: u32,
  rows: Vec<u8>,
}

/// The main queue's source in the loop, kept to dispatch what another
/// thread read for it.
type WaylandDispatcher = Dispatcher<'static, WaylandSource<State>, State>;

struct State {
  connection: Connection,
  wayland: WaylandDispatcher,
  handle: LoopHandle<'static, State>,
  shm: wl_shm::WlShm,
  _seat: Option<wl_seat::WlSeat>,
  cursor_shapes: Option<WpCursorShapeManagerV1>,
  surface: wl_surface::WlSurface,
  layer: ZwlrLayerSurfaceV1,
  xkb: xkb::Context,
  keyboard: Option<Keyboard>,
  pointer: Option<Pointer>,
  size: Option<(u32, u32)>,
  scale: i32,
  viewport: Option<WpViewport>,
  _fractional: Option<WpFractionalScaleV1>,
  scale120: u32,
  icons: IconStore,
  icon_passes: HashSet<u32>,
  buffers: Vec<ShmBuffer>,
  frame_pending: bool,
  dirty: bool,
  /// Whether only the backdrop changed: its fade or its blur.
  backdrop_dirty: bool,
  entered: Option<u32>,
  backdrop: Backdrop,
  coverage: Option<Coverage>,
  model: Model,
  /// The power menu, when the instance is one; the launcher's model is
  /// then empty and unused.
  power: Option<PowerMenu>,
  /// The power actions' system: commands, IPC and the compositor.
  system: RealSystem,
  /// The timer that turns an armed confirmation back, and its deadline.
  expiry: Option<(Instant, RegistrationToken)>,
  theme: Theme,
  renderer: Renderer,
  frame: Option<Frame>,
  options: Options,
  first_frame: Option<Duration>,
  rescan_started: bool,
  /// The command a power action spawned, watched for a moment while the
  /// panel is hidden, with the action and what its trace reports.
  watch: Option<(PowerAction, Value, Watch)>,
  /// Whether the panel is hidden: unmapped, without the keyboard.
  hidden: bool,
  /// Whether the hidden panel asked to be mapped again and waits for the
  /// configure that allows its next buffer.
  remapping: bool,
  /// Why the last power action failed, which the launcher's exit status
  /// reports once it closes.
  failed: Option<String>,
  exit: Option<Exit>,
}

/// The surface and the capture, asked for as soon as the compositor is
/// connected, so that it configures the surface and copies the output
/// while the launcher loads its index and opens the GPU.
pub struct Opened {
  connection: Connection,
  queue: EventQueue<State>,
  shm: wl_shm::WlShm,
  seat: Option<wl_seat::WlSeat>,
  cursor_shapes: Option<WpCursorShapeManagerV1>,
  surface: wl_surface::WlSurface,
  layer: ZwlrLayerSurfaceV1,
  viewport: Option<WpViewport>,
  fractional: Option<WpFractionalScaleV1>,
  /// Bound so that the surface's enter names the output it is on.
  _outputs: Vec<(u32, wl_output::WlOutput)>,
  capture: Option<shingle_screenshot::Capture>,
}

/// Creates the layer surface of `namespace` on `connection` and, for the
/// minimal style with its blur, asks for the capture of every output;
/// `timing` prints when, from `started`.
pub fn open(
  connection: Connection,
  theme: &Theme,
  namespace: &str,
  timing: bool,
  started: Instant,
) -> Result<Opened, String> {
  let (globals, queue) = registry_queue_init::<State>(&connection)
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
  let seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=7, ()).ok();
  let cursor_shapes = globals.bind(&qh, 1..=1, ()).ok();
  let surface = compositor.create_surface(&qh, ());
  // Fractional scales need both: the scale, and a viewport to draw a
  // buffer of device pixels at the surface's logical size.
  let fractional: Option<WpFractionalScaleManagerV1> =
    globals.bind(&qh, 1..=1, ()).ok();
  let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
  let (viewport, fractional) = match (&fractional, &viewporter) {
    (Some(fractional), Some(viewporter)) => (
      Some(viewporter.get_viewport(&surface, &qh, ())),
      Some(fractional.get_fractional_scale(&surface, &qh, ())),
    ),
    _ => (None, None),
  };
  let layer = layer_shell.get_layer_surface(
    &surface,
    None,
    zwlr_layer_shell_v1::Layer::Overlay,
    namespace.to_owned(),
    &qh,
    (),
  );
  use zwlr_layer_surface_v1::Anchor;
  layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
  layer.set_exclusive_zone(-1);
  layer.set_size(0, 0);
  layer.set_keyboard_interactivity(
    zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
  );
  surface.commit();
  let outputs = globals
    .contents()
    .clone_list()
    .into_iter()
    .filter(|global| global.interface == "wl_output")
    .map(|global| {
      let output: wl_output::WlOutput = globals.registry().bind(
        global.name,
        global.version.min(4),
        &qh,
        global.name,
      );
      (global.name, output)
    })
    .collect::<Vec<_>>();
  // The capture is waited for in a thread while the GPU opens, which
  // also blurs it.
  let wants_blur = theme.style == LauncherStyle::Minimal && theme.blur;
  let capture = if wants_blur && !outputs.is_empty() {
    match shingle_screenshot::Capture::new(&connection, &globals) {
      Ok(mut capture) => {
        capture.request(&outputs);
        if timing {
          eprintln!(
            "shingle-launcher: capture asked for after {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0,
          );
        }
        Some(capture)
      }
      Err(error) => {
        eprintln!("shingle-launcher: no blurred backdrop, {error}");
        None
      }
    }
  } else {
    let _ = connection.flush();
    None
  };
  Ok(Opened {
    connection,
    queue,
    shm,
    seat,
    cursor_shapes,
    surface,
    layer,
    viewport,
    fractional,
    _outputs: outputs,
    capture,
  })
}

/// Runs the launcher until it launches something or is closed. `model`
/// and `theme` are ready; `opened` is the surface on the compositor;
/// `renderer` opens the GPU, which it does once the capture thread waits,
/// so that the compositor works meanwhile.
pub fn run(
  opened: Opened,
  model: Model,
  power: Option<PowerMenu>,
  renderer: impl FnOnce() -> Result<Renderer, String>,
  theme: Theme,
  options: Options,
  listener: Option<UnixListener>,
) -> Result<(), String> {
  let mode = mode_name(power.is_some());
  let Opened {
    connection,
    queue,
    shm,
    seat,
    cursor_shapes,
    surface,
    layer,
    viewport,
    fractional,
    _outputs,
    capture,
  } = opened;
  let qh = queue.handle();
  let mut event_loop = EventLoop::<State>::try_new()
    .map_err(|error| format!("event loop: {error}"))?;
  let handle = event_loop.handle();
  let wayland: WaylandDispatcher = Dispatcher::new(
    WaylandSource::new(connection.clone(), queue),
    |_, queue: &mut EventQueue<State>, state: &mut State| {
      queue.dispatch_pending(state)
    },
  );
  handle
    .register_dispatcher(wayland.clone())
    .map_err(|error| format!("Wayland source: {error}"))?;
  let signals =
    Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP])
      .map_err(|error| format!("signals: {error}"))?;
  handle
    .insert_source(signals, |_, _, state| {
      state.exit.get_or_insert(Exit::Closed);
    })
    .map_err(|error| format!("signals: {error}"))?;
  if let Some(listener) = listener {
    listener
      .set_nonblocking(true)
      .map_err(|error| format!("instance socket: {error}"))?;
    handle
      .insert_source(
        Generic::new(listener, Interest::READ, Mode::Level),
        move |_, listener, state| {
          while let Ok((mut stream, _)) = listener.accept() {
            if read_command(&stream).as_deref() == Some("close") {
              // The second instance opens itself when this one is the
              // other mode.
              let _ = stream.write_all(format!("{mode}\n").as_bytes());
              state.trace(json!({"event": "close", "by": "second instance"}));
              state.exit.get_or_insert(Exit::Closed);
            }
          }
          Ok(PostAction::Continue)
        },
      )
      .map_err(|error| format!("instance socket: {error}"))?;
  }

  // Signals are blocked above, before the capture thread starts, so that
  // it inherits the mask.
  let capture_state = match capture {
    Some(capture) => {
      start_capture(&handle, capture, options.started)?;
      Capture::Pending
    }
    None => Capture::Off,
  };
  let renderer = renderer()?;
  if options.timing {
    eprintln!(
      "shingle-launcher: GPU ready after {:.1} ms",
      options.started.elapsed().as_secs_f64() * 1000.0
    );
  }

  // The first frame waits for the capture at most CAPTURE_WAIT from
  // when it could be drawn. While the capture thread reads the
  // connection, a timer dispatches what it read for the main queue,
  // which the loop would not wake for, and wakes the first frame at the
  // deadline.
  let deadline = (capture_state == Capture::Pending).then(|| {
    let deadline = Instant::now() + CAPTURE_WAIT;
    let _ = handle.insert_source(
      Timer::from_duration(DISPATCH_ELSEWHERE),
      move |_, _, state: &mut State| {
        state.dispatch_elsewhere();
        if state.first_frame.is_none() && Instant::now() >= deadline {
          state.backdrop_dirty = true;
        }
        if state.backdrop.capture == Capture::Pending {
          TimeoutAction::ToDuration(DISPATCH_ELSEWHERE)
        } else {
          TimeoutAction::Drop
        }
      },
    );
    deadline
  });
  let system = RealSystem {
    wayland: connection.backend().poll_fd().try_clone_to_owned().ok(),
    watch: None,
  };
  let mut state = State {
    connection,
    wayland,
    handle,
    shm,
    _seat: seat,
    cursor_shapes,
    surface,
    layer,
    xkb: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
    keyboard: None,
    pointer: None,
    size: None,
    scale: 1,
    viewport,
    _fractional: fractional,
    scale120: 120,
    icons: IconStore::default(),
    icon_passes: HashSet::new(),
    buffers: Vec::new(),
    frame_pending: false,
    dirty: true,
    backdrop_dirty: false,
    entered: None,
    backdrop: Backdrop {
      capture: capture_state,
      deadline,
      veiled: false,
      blurred: Vec::new(),
      image: None,
      veil_start: None,
      blur_start: None,
      shown: None,
    },
    coverage: None,
    model,
    power,
    system,
    expiry: None,
    theme,
    renderer,
    frame: None,
    options,
    first_frame: None,
    rescan_started: false,
    watch: None,
    hidden: false,
    remapping: false,
    failed: None,
    exit: None,
  };
  // The capture thread may have read the compositor's first events.
  state.dispatch_elsewhere();
  while state.exit.is_none() {
    event_loop
      .dispatch(None, &mut state)
      .map_err(|error| format!("event loop: {error}"))?;
    if (state.dirty || state.backdrop_dirty)
      && state.exit.is_none()
      && !state.hidden
    {
      state.draw(&qh);
    }
  }
  state.layer.destroy();
  state.surface.destroy();
  let _ = state.connection.flush();
  match (state.exit, state.failed) {
    (Some(Exit::Failed(message)), _) => Err(message),
    // Closed after an action failed: the exit status says so, and the
    // compositor that started the menu logs the reason.
    (Some(Exit::Closed), Some(failed)) => Err(failed),
    _ => Ok(()),
  }
}

/// Waits for `capture` in a thread and blurs what it brings; the results
/// arrive in the loop of `handle`.
fn start_capture(
  handle: &LoopHandle<'static, State>,
  capture: shingle_screenshot::Capture,
  started: Instant,
) -> Result<(), String> {
  let (sender, receiver) = channel::channel::<Captured>();
  handle
    .insert_source(receiver, |event, _, state| {
      if let ChannelEvent::Msg(captured) = event {
        state.captured(captured);
      }
    })
    .map_err(|error| format!("capture: {error}"))?;
  std::thread::Builder::new()
    .name("capture".to_owned())
    .spawn(move || {
      let outcomes = capture.wait(CAPTURE_TIMEOUT);
      let shots = outcomes
        .into_iter()
        .filter_map(|(global, finished)| match finished.outcome {
          Outcome::Captured(shot) => Some((global, shot, finished.requested)),
          _ => None,
        })
        .collect::<Vec<_>>();
      let copied = Instant::now();
      let _ = sender.send(Captured::Copied {
        ms: (copied - started).as_secs_f64() * 1000.0,
        count: shots.len(),
      });
      let blurred = shots
        .into_iter()
        .filter_map(|(global, shot, requested)| {
          let size = (shot.width, shot.height);
          let blurred =
            backdrop::blur(size.0, size.1, &shot.bgra, backdrop::DIM)?;
          let stretched = Some(backdrop::stretch(&blurred, size.0, size.1));
          Some(OutputBlur {
            global,
            size,
            blurred,
            stretched,
            requested,
          })
        })
        .collect();
      let _ = sender.send(Captured::Blurred {
        ms: copied.elapsed().as_secs_f64() * 1000.0,
        blurred,
      });
    })
    .map_err(|error| format!("capture: {error}"))?;
  Ok(())
}

/// The first line a second instance wrote.
fn read_command(stream: &UnixStream) -> Option<String> {
  stream
    .set_read_timeout(Some(Duration::from_millis(200)))
    .ok()?;
  let mut line = String::new();
  BufReader::new(stream).read_line(&mut line).ok()?;
  Some(line.trim().to_owned())
}

/// Asks the instance listening on `path` to close; returns its mode
/// ([`mode_name`]) when one answered, empty from an older launcher that
/// does not say, and `None` when none listens.
pub fn close_running(path: &Path) -> Option<String> {
  let mut stream = UnixStream::connect(path).ok()?;
  stream.write_all(b"close\n").ok()?;
  let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
  let mut line = String::new();
  let _ = BufReader::new(&stream).read_line(&mut line);
  Some(line.trim().to_owned())
}

impl State {
  fn trace(&self, value: Value) {
    if self.options.trace {
      println!("{value}");
    }
  }

  fn fail(&mut self, message: impl Into<String>) {
    self.exit.get_or_insert(Exit::Failed(message.into()));
  }

  /// The output's logical size, the panel's size and its origin on the
  /// output.
  fn geometry(&self) -> Option<(Point, Point, Point)> {
    let (width, height) = self.size?;
    let output = (width as f32, height as f32);
    Some((
      output,
      view::panel_size(&self.theme, output),
      view::panel_origin(&self.theme, output),
    ))
  }

  /// The scale the panel is drawn at: the fractional scale when the
  /// compositor has `wp_fractional_scale_v1` and `wp_viewporter`, else the
  /// integer buffer scale.
  fn scale(&self) -> f64 {
    match self.viewport {
      Some(_) => f64::from(self.scale120) / 120.0,
      None => f64::from(self.scale.max(1)),
    }
  }

  /// The icon size in logical and in device pixels.
  fn icon_pixels(&self) -> (u32, u32) {
    let size = match self.power {
      Some(_) => power_view::icon_size(&self.theme),
      None => view::icon_size(&self.theme),
    };
    let pixels = (f64::from(size) * self.scale()).round().max(1.0) as u32;
    (size as u32, pixels)
  }

  /// The cache file of the icons drawn now.
  fn icon_cache_path(&self) -> PathBuf {
    let (size, pixels) = self.icon_pixels();
    cache_path(
      &self.options.icon_cache,
      &self.options.icon_theme,
      size,
      pixels,
    )
  }

  /// Loads the icon cache of the size drawn now, unless it is loaded;
  /// the power menu draws its built-in icons instead, with slimmer
  /// strokes than the cache's.
  fn load_icons(&mut self) {
    let (_, pixels) = self.icon_pixels();
    if self.icons.pixels == pixels {
      return;
    }
    let Some(menu) = &self.power else {
      self.icons = IconStore::load(&self.icon_cache_path(), pixels);
      return;
    };
    let mut icons = IconStore::new(pixels);
    for button in &menu.buttons {
      let name = power::icon(button.action);
      let drawn = lucide::svg(&name)
        .and_then(|svg| lucide::draw(svg, pixels, power_view::STROKE).ok());
      icons.icons.insert(
        name,
        CachedIcon {
          source: PathBuf::new(),
          modified: 0,
          pixels: drawn.map(std::sync::Arc::new),
        },
      );
    }
    self.icons = icons;
  }

  /// Dispatches the events of the main queue that another thread read
  /// from the connection: the loop sleeps until the connection has more
  /// to read and would not see them.
  fn dispatch_elsewhere(&mut self) {
    let wayland = self.wayland.clone();
    let mut source = wayland.as_source_mut();
    if let Err(error) = source.queue().dispatch_pending(self) {
      self.fail(format!("Wayland: {error}"));
    }
    let _ = source.queue().flush();
  }

  /// Takes what the capture thread sent.
  fn captured(&mut self, captured: Captured) {
    self.dispatch_elsewhere();
    match captured {
      Captured::Copied { ms, count } => {
        self.trace(json!({"event": "captured", "ms": ms, "outputs": count}));
        if self.options.timing {
          eprintln!(
            "shingle-launcher: capture of {count} output(s) ready after \
             {ms:.1} ms"
          );
        }
        if self.backdrop.capture == Capture::Pending {
          self.backdrop.capture = if count > 0 {
            Capture::Done
          } else {
            Capture::Missed
          };
          self.backdrop_dirty = true;
        }
      }
      Captured::Blurred { ms, blurred } => {
        if self.options.timing {
          eprintln!(
            "shingle-launcher: backdrop blurred after {:.1} ms ({ms:.1} ms \
             to blur)",
            self.options.started.elapsed().as_secs_f64() * 1000.0,
          );
        }
        if self.backdrop.capture == Capture::Done {
          // Only copies asked for before the first frame leave the
          // launcher out, however late they arrive.
          let first_commit = self
            .first_frame
            .map(|elapsed| self.options.started + elapsed);
          let blurred = blurred
            .into_iter()
            .filter(|blur| backdrop::usable(blur.requested, first_commit))
            .collect::<Vec<_>>();
          // A capture that could not be blurred or used, as one of no
          // pixels, shows the veil rather than nothing.
          if blurred.is_empty() {
            self.backdrop.capture = Capture::Missed;
          }
          self.backdrop.blurred = blurred;
          self.backdrop_dirty = true;
        }
      }
    }
  }

  /// Whether the first frame still waits for the capture; past
  /// [`CAPTURE_WAIT`] it shows the veil, and the blur fades in over it
  /// when the capture thread, which goes on waiting, brings it.
  fn waits_for_capture(&mut self) -> bool {
    if self.first_frame.is_some() || self.backdrop.capture != Capture::Pending {
      return false;
    }
    if self
      .backdrop
      .deadline
      .is_some_and(|deadline| Instant::now() < deadline)
    {
      return true;
    }
    eprintln!(
      "shingle-launcher: the capture was not ready in {} ms; drawing the \
       veil until it is",
      CAPTURE_WAIT.as_millis()
    );
    self.backdrop.veiled = true;
    false
  }

  /// Decides what the minimal style's backdrop shows in a buffer of
  /// `size`, stretching the blur when it is new or the output changed;
  /// returns the source and its opacity, 0 to 256.
  fn update_backdrop(&mut self, size: (u32, u32)) -> (Source, u32, u32) {
    let backdrop = &mut self.backdrop;
    let source = Source::of(
      backdrop.capture,
      !backdrop.blurred.is_empty(),
      backdrop.veiled,
    );
    let mut key = None;
    if source == Source::Blur {
      let candidates = backdrop
        .blurred
        .iter()
        .map(|blur| (blur.global, None, blur.size))
        .collect::<Vec<_>>();
      let chosen =
        pick_capture(&candidates, self.entered.unwrap_or(u32::MAX), None, size)
          .unwrap_or(0);
      let blur = &mut backdrop.blurred[chosen];
      let wanted = (blur.global, size.0, size.1);
      if backdrop
        .image
        .as_ref()
        .is_none_or(|(key, _)| *key != wanted)
      {
        let image = match blur.stretched.take() {
          Some(image) if blur.size == size => image,
          _ => backdrop::stretch(&blur.blurred, size.0, size.1),
        };
        backdrop.image = Some((wanted, image));
      }
      key = Some(wanted);
    }
    let start = match source {
      Source::Nothing => None,
      Source::Veil => Some(&mut backdrop.veil_start),
      Source::Blur => Some(&mut backdrop.blur_start),
    };
    if let Some(start) = start {
      start.get_or_insert_with(Instant::now);
    }
    let opacity = |start: Option<Instant>| {
      start.map_or(0, |start| {
        backdrop::eased(start.elapsed().as_secs_f32(), FADE)
      })
    };
    let blur = opacity(backdrop.blur_start);
    let veil = if blur >= 256 {
      0
    } else {
      opacity(backdrop.veil_start)
    };
    backdrop.shown = Some((source, key, blur, veil));
    (source, blur, veil)
  }

  /// The minimal style's frame, frosted glass: the buffer is transparent
  /// outside the panel, written once, so the desktop stays sharp there;
  /// inside the panel's rounded rectangle the blurred capture, or the
  /// veil, at its opacity, and the panel's coverage over it, drawn again
  /// only when the panel changed. Returns whether the whole buffer was
  /// written.
  fn draw_minimal(
    &mut self,
    index: usize,
    frame: &mut Frame,
    size: (u32, u32),
    panel: (u32, u32, u32, u32),
  ) -> Result<bool, String> {
    let (source, blur, veil) = self.update_backdrop(size);
    let (left, top, panel_width, panel_height) = panel;
    self.render_coverage(frame, (panel_width, panel_height))?;
    let image = match source {
      Source::Blur => self.backdrop.image.as_ref().map(|(_, image)| image),
      _ => None,
    };
    // The veil at its opacity, under the blur when the blur fades in
    // over it.
    let mut base = [0; 4];
    backdrop::fade(&premultiplied(self.theme.backdrop), veil, &mut base);
    let scale = self.scale() as f32;
    let radius = self.theme.radius * scale;
    let buffer = &mut self.buffers[index];
    let whole = buffer.painted.is_none();
    if whole {
      buffer.fill([0; 4]);
      buffer.painted = Some(0);
    }
    let placed = frame
      .icons
      .iter()
      .filter_map(|slot| {
        let icon = self.icons.get(&slot.icon)?;
        Some(Placed {
          x: (slot.rect.x * scale).round() as i64,
          y: (slot.rect.y * scale).round() as i64,
          icon: icon.as_ref(),
        })
      })
      .collect::<Vec<_>>();
    let coverage = self.coverage.as_ref().expect("drawn above");
    let stride = panel_width as usize * 4;
    let mut under = vec![0_u8; stride];
    let mut out = vec![0_u8; stride];
    for row in 0..panel_height as usize {
      let y = top as usize + row;
      match image {
        Some(image) => {
          let start = (y * size.0 as usize + left as usize) * 4;
          let source = &image[start..start + stride];
          backdrop::fade_over(source, blur, base, &mut under);
        }
        None => {
          for pixel in under.chunks_exact_mut(4) {
            pixel.copy_from_slice(&base);
          }
        }
      }
      backdrop::round_corners(row, panel_height as usize, radius, &mut under);
      // The power menu's white icons go over the panel's tint.
      let (below, above) = if self.power.is_some() {
        (&[][..], &placed[..])
      } else {
        (&placed[..], &[][..])
      };
      backdrop::compose_row(
        row as i64,
        &coverage.rows[row * stride..(row + 1) * stride],
        &mut under,
        below,
        &mut out,
      );
      backdrop::icons_onto(row as i64, &mut out, above);
      buffer.write_row(left, y as u32, &out);
    }
    Ok(whole)
  }

  /// Draws the minimal style's panel of `size` device pixels into
  /// [`State::coverage`] when it changed since the last time.
  fn render_coverage(
    &mut self,
    frame: &mut Frame,
    size: (u32, u32),
  ) -> Result<(), String> {
    let current = !self.dirty
      && self
        .coverage
        .as_ref()
        .is_some_and(|coverage| (coverage.width, coverage.height) == size);
    if current {
      return Ok(());
    }
    let stride = size.0 as usize * 4;
    let mut rows = vec![0_u8; stride * size.1 as usize];
    self.renderer.draw_coverage(frame, |row, bytes| {
      let start = row * stride;
      let count = bytes.len().min(stride);
      rows[start..start + count].copy_from_slice(&bytes[..count]);
    })?;
    self.coverage = Some(Coverage {
      width: size.0,
      height: size.1,
      rows,
    });
    Ok(())
  }

  /// Whether the backdrop is still fading in.
  fn fading(&self) -> bool {
    self.theme.style == LauncherStyle::Minimal
      && self.backdrop.shown.is_none_or(
        |(source, _, blur, veil)| match source {
          Source::Nothing => true,
          Source::Veil => veil < 256,
          Source::Blur => blur < 256,
        },
      )
  }

  fn draw(&mut self, qh: &QueueHandle<Self>) {
    if self.frame_pending {
      return;
    }
    let waiting =
      self.theme.style == LauncherStyle::Minimal && self.waits_for_capture();
    let Some((output, panel, origin)) = self.geometry() else {
      return;
    };
    let scale = self.scale();
    let device = |value: f32| (f64::from(value) * scale).round() as u32;
    let width = device(output.0);
    let height = device(output.1);
    if self
      .buffers
      .first()
      .is_some_and(|buffer| (buffer.width, buffer.height) != (width, height))
    {
      self.buffers.clear();
    }
    while self.buffers.len() < 2 {
      let index = self.buffers.len();
      match ShmBuffer::new(&self.shm, qh, width, height, index) {
        Ok(buffer) => self.buffers.push(buffer),
        Err(error) => return self.fail(format!("shared memory: {error}")),
      }
    }
    let Some(index) = self.buffers.iter().position(|buffer| !buffer.busy)
    else {
      return;
    };
    self.load_icons();
    self.model.page = view::page_size(&self.theme, panel);
    let mut frame = {
      let icons = &self.icons;
      let measure = self.renderer.measurer();
      let loaded = |icon: &str| icons.get(icon).is_some();
      match &self.power {
        Some(menu) => {
          power_view::build(menu, &self.theme, panel, &measure, &loaded)
        }
        None => view::build(&self.model, &self.theme, panel, &measure, &loaded),
      }
    };
    // The panel's device rectangle, from its rounded edges, so that it
    // meets the backdrop without a gap at any scale.
    let left = device(origin.0);
    let top = device(origin.1);
    let panel_width = device(origin.0 + panel.0) - left;
    let panel_height = device(origin.1 + panel.1) - top;
    self
      .renderer
      .resize(panel_width, panel_height, scale as f32);
    // While the first frame waits for the capture, the panel is drawn
    // already; the frame that shows it composes it over the backdrop.
    if waiting {
      if let Err(error) =
        self.render_coverage(&mut frame, (panel_width, panel_height))
      {
        return self.fail(format!("drawing: {error}"));
      }
      self.dirty = false;
      return;
    }
    let drawn = match self.theme.style {
      LauncherStyle::Minimal => self.draw_minimal(
        index,
        &mut frame,
        (width, height),
        (left, top, panel_width, panel_height),
      ),
      LauncherStyle::Classic => {
        let buffer = &mut self.buffers[index];
        let fresh = buffer.painted.is_none();
        if fresh {
          buffer.fill(premultiplied(self.theme.backdrop));
          buffer.painted = Some(0);
        }
        self
          .renderer
          .draw(&mut frame, self.theme.panel, &self.icons, |row, bytes| {
            buffer.write_row(left, top + row as u32, bytes)
          })
          .map(|()| fresh)
      }
    };
    let fresh = match drawn {
      Ok(whole) => whole,
      Err(error) => return self.fail(format!("drawing: {error}")),
    };
    let buffer = &mut self.buffers[index];
    buffer.busy = true;
    match &self.viewport {
      Some(viewport) => {
        self.surface.set_buffer_scale(1);
        viewport.set_destination(output.0 as i32, output.1 as i32);
      }
      None => self.surface.set_buffer_scale(self.scale.max(1)),
    }
    self.surface.attach(Some(&buffer.buffer), 0, 0);
    if fresh {
      self
        .surface
        .damage_buffer(0, 0, width as i32, height as i32);
    } else {
      self.surface.damage_buffer(
        left as i32,
        top as i32,
        panel_width as i32,
        panel_height as i32,
      );
    }
    self.surface.frame(qh, ());
    self.frame_pending = true;
    self.surface.commit();
    self.dirty = false;
    self.backdrop_dirty = false;
    self.frame = Some(frame);
    if self.first_frame.is_none() {
      let elapsed = self.options.started.elapsed();
      self.first_frame = Some(elapsed);
      if self.options.timing {
        eprintln!(
          "shingle-launcher: first frame after {:.1} ms on {}",
          elapsed.as_secs_f64() * 1000.0,
          self.renderer.adapter()
        );
      }
      self.start_rescan();
    }
    self.start_icons();
    if self.options.trace {
      self.trace(self.describe(origin, (width, height)));
    }
  }

  /// Looks up and decodes, in a thread, the icons of the size drawn now
  /// that the cache lacks or whose files changed, once per size; each
  /// arrives in the main loop as it is ready, and the cache is written at
  /// the end.
  fn start_icons(&mut self) {
    let (_, pixels) = self.icon_pixels();
    if self.power.is_some() || !self.icon_passes.insert(pixels) {
      return;
    }
    let names = self.icon_names();
    let cache = self.icon_cache_path();
    // A cache that is old, or missing, is looked up in full.
    let full = std::fs::metadata(&cache)
      .and_then(|metadata| metadata.modified())
      .ok()
      .and_then(|time| SystemTime::now().duration_since(time).ok())
      .is_none_or(|age| age > ICON_RECHECK);
    self.spawn_icon_pass(names, full);
  }

  /// Looks up the icons of the entries a rescan brought that no pass
  /// knows yet, as for an application installed since the index was
  /// cached: they are drawn as soon as they are decoded, not at the next
  /// start. Icons of another size are left to their own pass.
  fn start_new_icons(&mut self) {
    let (_, pixels) = self.icon_pixels();
    if !self.icon_passes.contains(&pixels) {
      return;
    }
    let names = self
      .icon_names()
      .into_iter()
      .filter(|name| !self.icons.knows(name))
      .collect::<Vec<_>>();
    if !names.is_empty() {
      self.spawn_icon_pass(names, false);
    }
  }

  /// Looks up and decodes `names` at the size drawn now in a thread,
  /// all of them when `full`, else only those the store lacks or whose
  /// file changed; each arrives in the main loop as it is ready, and
  /// those that changed are merged into the cache file at the end.
  fn spawn_icon_pass(&mut self, names: Vec<String>, full: bool) {
    let (size, pixels) = self.icon_pixels();
    let (sender, receiver) = channel::channel::<(u32, String, CachedIcon)>();
    let inserted = self.handle.insert_source(receiver, |event, _, state| {
      if let ChannelEvent::Msg((pixels, name, icon)) = event
        && pixels == state.icons.pixels
      {
        state.icons.icons.insert(name, icon);
        state.dirty = true;
      }
    });
    if inserted.is_err() {
      return;
    }
    let cache = self.icon_cache_path();
    let store = self.icons.clone();
    let mut lookup = IconLookup::new(
      self.options.icon_paths.clone(),
      &self.options.icon_theme,
    );
    let scale = self.scale().ceil().max(1.0) as u32;
    let spawned =
      std::thread::Builder::new()
        .name("icons".to_owned())
        .spawn(move || {
          let mut changed = Vec::new();
          for name in names {
            let known = store.icons.get(&name);
            let fresh = known.is_some_and(|known| {
              !full
                && (known.source.as_os_str().is_empty()
                  || modified(&known.source) == known.modified)
            });
            if fresh {
              continue;
            }
            let icon = resolve(&mut lookup, &name, size, scale, pixels, known);
            if known == Some(&icon) {
              continue;
            }
            changed.push((name.clone(), icon.clone()));
            if sender.send((pixels, name, icon)).is_err() {
              return;
            }
          }
          // A full pass writes even an unchanged cache, which renews
          // its time.
          if (!changed.is_empty() || full)
            && let Err(error) = IconStore::save_merged(&cache, pixels, changed)
          {
            eprintln!(
              "shingle-launcher: cannot write {}: {error}",
              cache.display()
            );
          }
        });
    if let Err(error) = spawned {
      eprintln!("shingle-launcher: cannot load icons: {error}");
    }
  }

  /// Every icon name of the index, those of the rows shown first.
  fn icon_names(&self) -> Vec<String> {
    let model = &self.model;
    let mut seen = HashSet::new();
    let shown = model
      .rows()
      .into_iter()
      .skip(model.scroll)
      .take(model.page)
      .filter_map(|row| match row {
        Row::Entry(position) | Row::Action(position, _) => Some(position),
        Row::Run => None,
      });
    let all = 0..model.catalog.entries.len();
    shown
      .chain(all)
      .flat_map(|position| {
        let entry = &model.catalog.entries[position];
        std::iter::once(entry.icon.clone())
          .chain(entry.actions.iter().map(|action| action.icon.clone()))
      })
      .filter(|name| !name.is_empty() && seen.insert(name.clone()))
      .collect()
  }

  /// The power menu's frame as JSON, in output coordinates, for the
  /// harness.
  fn describe_power(
    &self,
    menu: &PowerMenu,
    origin: (f32, f32),
    buffer: (u32, u32),
  ) -> Value {
    let shift = |rect: &Rect| {
      json!({
        "x": rect.x + origin.0, "y": rect.y + origin.1,
        "width": rect.width, "height": rect.height,
      })
    };
    let frame = self.frame.as_ref();
    let buttons = frame
      .map(|frame| frame.regions.as_slice())
      .unwrap_or_default()
      .iter()
      .filter_map(|(rect, target)| match target {
        Target::Row(index) => {
          let button = &menu.buttons[*index];
          let icon =
            frame.and_then(|frame| {
              frame.icons.iter().find(|slot| slot.row == *index).map(
                |slot| json!({"name": slot.icon, "rect": shift(&slot.rect)}),
              )
            });
          Some(json!({
            "action": button.action.as_str(),
            "label": menu.label(*index),
            "selected": *index == menu.selected,
            "armed": menu.is_armed(*index),
            "rect": shift(rect),
            "icon": icon,
          }))
        }
        _ => None,
      })
      .collect::<Vec<_>>();
    let panel = self.geometry().map(|(_, size, _)| size).unwrap_or_default();
    let backdrop = self.backdrop.shown.map(|(source, _, blur, veil)| {
      let opacity = if source == Source::Blur { blur } else { veil };
      json!({"source": source.name(), "opacity": f64::from(opacity) / 256.0})
    });
    json!({
      "event": "frame",
      "mode": "power",
      "ms": self.options.started.elapsed().as_secs_f64() * 1000.0,
      "style": self.theme.style.as_str(),
      "backdrop": backdrop,
      "buttons": buttons,
      "hint": menu.hint(),
      "status": menu.status,
      "panel": {
        "x": origin.0, "y": origin.1, "width": panel.0, "height": panel.1,
      },
      "scale": self.scale(),
      "buffer": {"width": buffer.0, "height": buffer.1},
    })
  }

  /// The frame as JSON, in output coordinates, for the harness.
  fn describe(&self, origin: (f32, f32), buffer: (u32, u32)) -> Value {
    if let Some(menu) = &self.power {
      return self.describe_power(menu, origin, buffer);
    }
    let model = &self.model;
    let shift = |rect: &Rect| {
      json!({
        "x": rect.x + origin.0, "y": rect.y + origin.1,
        "width": rect.width, "height": rect.height,
      })
    };
    let regions = self
      .frame
      .as_ref()
      .map(|frame| frame.regions.as_slice())
      .unwrap_or_default();
    let categories = regions
      .iter()
      .filter_map(|(rect, target)| match target {
        Target::Category(index) => Some(json!({
          "title": model.catalog.categories[*index].title,
          "count": model.catalog.categories[*index].entries.len(),
          "rect": shift(rect),
        })),
        _ => None,
      })
      .collect::<Vec<_>>();
    let all_rows = model.rows();
    // The icon drawn on a row, or null when it shows a letter.
    let icon = |row: usize| {
      self.frame.as_ref().and_then(|frame| {
        frame
          .icons
          .iter()
          .find(|slot| slot.row == row)
          .map(|slot| json!({"name": slot.icon, "rect": shift(&slot.rect)}))
      })
    };
    let rows = regions
      .iter()
      .filter_map(|(rect, target)| match target {
        Target::Row(row) => Some(match all_rows[*row] {
          Row::Entry(position) => json!({
            "id": model.catalog.entries[position].id,
            "name": model.catalog.names[position],
            "armed": model.is_armed(position),
            "favourite": model.catalog.is_favourite(position),
            "selected": *row == model.selected,
            "rect": shift(rect),
            "icon": icon(*row),
          }),
          Row::Action(position, action) => json!({
            "id": model.catalog.entries[position].id,
            "action": model.catalog.entries[position].actions[action].id,
            "name": model.catalog.entries[position].actions[action].name,
            "parent": model.catalog.names[position],
            "selected": *row == model.selected,
            "rect": shift(rect),
            "icon": icon(*row),
          }),
          Row::Run => json!({
            "id": null, "name": format!("Run: {}", model.query.trim()),
            "selected": *row == model.selected, "rect": shift(rect),
          }),
        }),
        _ => None,
      })
      .collect::<Vec<_>>();
    let menu = model.menu.as_ref().map(|menu| {
      regions
        .iter()
        .filter_map(|(rect, target)| match target {
          Target::MenuItem(item) => Some(json!({
            "label": menu.items[*item].1, "rect": shift(rect),
          })),
          _ => None,
        })
        .collect::<Vec<_>>()
    });
    let panel = self.geometry().map(|(_, size, _)| size).unwrap_or_default();
    let field = regions
      .iter()
      .find(|(_, target)| *target == Target::Field)
      .map(|(rect, _)| shift(rect));
    let backdrop = self.backdrop.shown.map(|(source, _, blur, veil)| {
      let opacity = if source == Source::Blur { blur } else { veil };
      json!({"source": source.name(), "opacity": f64::from(opacity) / 256.0})
    });
    json!({
      "event": "frame",
      "ms": self.options.started.elapsed().as_secs_f64() * 1000.0,
      "style": self.theme.style.as_str(),
      "backdrop": backdrop,
      "field": field,
      "query": model.query,
      "prompt": model.prompt.as_ref().map(|prompt| json!({
        "label": prompt.kind.label(), "text": prompt.text,
      })),
      "category": model.catalog.categories[model.category].title,
      "categories": categories,
      "rows": rows,
      "menu": menu,
      "drag": model.drag.as_ref().map(|drag| drag.name.clone()),
      "status": model.status,
      "panel": {
        "x": origin.0, "y": origin.1, "width": panel.0, "height": panel.1,
      },
      "scale": self.scale(),
      "fractional": self.viewport.is_some(),
      "buffer": {"width": buffer.0, "height": buffer.1},
      "icons": self.icons.icons.values().filter(|icon| icon.pixels.is_some())
        .count(),
    })
  }

  /// Rescans the index in a thread after the first frame; a different
  /// result replaces the shown one and the cache.
  fn start_rescan(&mut self) {
    if self.rescan_started || self.power.is_some() {
      return;
    }
    self.rescan_started = true;
    let (sender, receiver) = channel::channel::<Index>();
    let inserted = self.handle.insert_source(receiver, |event, _, state| {
      if let ChannelEvent::Msg(index) = event {
        state.trace(json!({"event": "index", "entries": index.entries.len()}));
        state.model.set_index(index);
        state.start_new_icons();
        state.dirty = true;
      }
    });
    if inserted.is_err() {
      return;
    }
    let paths = self.options.search_paths.clone();
    let cache = self.options.index_cache.clone();
    let current = self.model.index().clone();
    let spawned =
      std::thread::Builder::new()
        .name("index".to_owned())
        .spawn(move || {
          let index = scan(&paths);
          if index != current {
            if let Err(error) = save_cache(&cache, &index) {
              eprintln!(
                "shingle-launcher: cannot write {}: {error}",
                cache.display()
              );
            }
            let _ = sender.send(index);
          }
        });
    if let Err(error) = spawned {
      eprintln!("shingle-launcher: cannot rescan: {error}");
    }
  }

  /// Runs power action `action`; a failure is shown in the status line
  /// and the instance stays open. A command it spawned is watched for
  /// [`watch::WINDOW`] with the panel hidden ([`State::watch_command`]).
  fn run_power(&mut self, action: PowerAction) {
    if self.watch.is_some() {
      return;
    }
    let result = power::execute(
      action,
      &self.options.power,
      &self.options.power_environment,
      &mut self.system,
    );
    match result {
      Ok(ran) => {
        let (how, what) = match &ran {
          Ran::Command(line) => ("command", json!(line)),
          Ran::DryRun(line) => ("dry-run", json!(line)),
          Ran::Ipc(method) => ("ipc", json!(method)),
          Ran::Terminated(pid) => ("sigterm", json!(pid)),
        };
        let traced = json!({
          "event": "power", "action": action.as_str(), "how": how,
          "ran": what,
        });
        if let (Ran::Command(_), Some(watch)) = (&ran, self.system.take_watch())
        {
          self.watch_command(action, traced, watch);
          return;
        }
        self.trace(traced);
        self.exit.get_or_insert(Exit::Launched);
      }
      Err(message) => self.power_failed(action, message),
    }
  }

  /// Shows why power action `action` failed in the status line, with the
  /// panel shown again if it was hidden.
  fn power_failed(&mut self, action: PowerAction, message: String) {
    eprintln!("shingle-launcher: {}: {message}", action.as_str());
    self.trace(json!({
      "event": "power", "action": action.as_str(), "error": message,
    }));
    self.failed = Some(format!("{}: {message}", action.as_str()));
    match &mut self.power {
      Some(menu) => menu.status = message,
      None => self.model.status = message,
    }
    self.show_again();
    self.dirty = true;
  }

  /// Hides the panel, so that a lock client's screenshot does not show
  /// it and the keyboard goes back, and polls `watch` every
  /// [`watch::POLL`]: a command still running when its window ends, or
  /// one that succeeded, closes the launcher; one that failed shows why.
  fn watch_command(
    &mut self,
    action: PowerAction,
    traced: Value,
    watch: Watch,
  ) {
    self.hide();
    self.watch = Some((action, traced, watch));
    let inserted = self.handle.insert_source(
      Timer::from_duration(Duration::ZERO),
      |_, _, state: &mut State| state.poll_watch(),
    );
    if inserted.is_err() {
      self.poll_watch();
    }
  }

  fn poll_watch(&mut self) -> TimeoutAction {
    let Some((_, _, watch)) = &mut self.watch else {
      return TimeoutAction::Drop;
    };
    let outcome = watch.poll(Instant::now(), &mut std::io::stderr());
    if outcome == watch::Outcome::Running {
      return TimeoutAction::ToDuration(watch::POLL);
    }
    let Some((action, traced, watch)) = self.watch.take() else {
      return TimeoutAction::Drop;
    };
    match outcome {
      watch::Outcome::Failed(message) => self.power_failed(action, message),
      _ => {
        watch.release();
        self.trace(traced);
        self.exit.get_or_insert(Exit::Launched);
      }
    }
    TimeoutAction::Drop
  }

  /// Unmaps the panel and gives up the keyboard.
  fn hide(&mut self) {
    if self.hidden {
      return;
    }
    self.hidden = true;
    self.layer.set_keyboard_interactivity(
      zwlr_layer_surface_v1::KeyboardInteractivity::None,
    );
    self.surface.attach(None, 0, 0);
    self.surface.commit();
    self.frame_pending = false;
    self.buffers.clear();
    self.trace(json!({"event": "hidden"}));
    let _ = self.connection.flush();
  }

  /// Maps the panel again after [`State::hide`]: the commit without a
  /// buffer asks for a configure, and the panel stays hidden until it
  /// arrives, since a buffer before it is a protocol error.
  fn show_again(&mut self) {
    if !self.hidden || self.remapping {
      return;
    }
    self.remapping = true;
    self.layer.set_keyboard_interactivity(
      zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
    );
    self.surface.commit();
    self.trace(json!({"event": "shown"}));
    let _ = self.connection.flush();
  }

  /// Applies what the power menu asks for.
  fn apply_power(&mut self, effect: PowerEffect) {
    match effect {
      PowerEffect::None => {}
      PowerEffect::Redraw => self.dirty = true,
      PowerEffect::Close => {
        self.trace(json!({"event": "close"}));
        self.exit.get_or_insert(Exit::Closed);
      }
      PowerEffect::Run(action) => self.run_power(action),
    }
    self.schedule_expiry();
  }

  /// Sets a timer for the deadline of an armed confirmation, so that the
  /// button or row turns back when its time is up.
  fn schedule_expiry(&mut self) {
    let deadline = match &self.power {
      Some(menu) => menu.confirmation.deadline(),
      None => self.model.confirmation.deadline(),
    };
    if self.expiry.map(|(at, _)| at) == deadline {
      return;
    }
    if let Some((_, token)) = self.expiry.take() {
      self.handle.remove(token);
    }
    let Some(deadline) = deadline else {
      return;
    };
    let inserted = self.handle.insert_source(
      Timer::from_deadline(deadline),
      |_, _, state: &mut State| {
        state.expiry = None;
        let now = Instant::now();
        let expired = match &mut state.power {
          Some(menu) => menu.expire(now),
          None => state.model.expire(now),
        };
        if expired {
          state.trace(json!({"event": "disarmed"}));
          state.dirty = true;
        }
        state.schedule_expiry();
        TimeoutAction::Drop
      },
    );
    if let Ok(token) = inserted {
      self.expiry = Some((deadline, token));
    }
  }

  fn apply(&mut self, effect: Effect) {
    if matches!(effect, Effect::Redraw) {
      self.schedule_expiry();
    }
    match effect {
      Effect::None => {}
      Effect::Redraw => self.dirty = true,
      Effect::Power(action) => self.run_power(action),
      Effect::Close => {
        self.trace(json!({"event": "close"}));
        self.exit.get_or_insert(Exit::Closed);
      }
      Effect::Launch(launch) => {
        let Some(line) =
          command_line(&launch, self.options.terminal.as_deref())
        else {
          self.model.status = "No terminal found for this entry".to_owned();
          self.dirty = true;
          return;
        };
        let environment = client_environment(|name| std::env::var_os(name));
        match spawn(&line, &environment) {
          Ok(pid) => {
            self.trace(json!({
              "event": "launch", "id": launch.id, "command": line, "pid": pid,
            }));
            self.exit.get_or_insert(Exit::Launched);
          }
          Err(error) => {
            self.model.status = format!("Cannot run {line}: {error}");
            self.dirty = true;
          }
        }
      }
    }
  }

  /// The pointer's position in panel coordinates and what it is over.
  fn pointer_target(&self, at: (f64, f64)) -> ((f32, f32), Target) {
    let Some((_, panel, origin)) = self.geometry() else {
      return ((0.0, 0.0), Target::Backdrop);
    };
    let point = (at.0 as f32 - origin.0, at.1 as f32 - origin.1);
    let target = self
      .frame
      .as_ref()
      .map(|frame| frame.hit(point, panel))
      .unwrap_or(Target::Backdrop);
    (point, target)
  }

  fn key(&mut self, code: u32, pressed: bool) {
    let Some(keyboard) = &self.keyboard else {
      return;
    };
    let Some(xkb_state) = &keyboard.state else {
      return;
    };
    let keycode = xkb::Keycode::new(code + 8);
    if !pressed {
      if let Some(keyboard) = &mut self.keyboard
        && keyboard.repeat.is_some_and(|(held, _)| held == code)
        && let Some((_, token)) = keyboard.repeat.take()
      {
        self.handle.remove(token);
      }
      return;
    }
    let modifiers = Modifiers {
      ctrl: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
      shift: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
      alt: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE),
    };
    let keysym = xkb_state.key_get_one_sym(keycode);
    let text = xkb_state.key_get_utf8(keycode);
    let repeats = xkb_state.get_keymap().key_repeats(keycode);
    if let Some(key) = translate(keysym, &text, modifiers) {
      self.key_event(key, modifiers);
    }
    if repeats {
      self.start_repeat(code);
    }
  }

  /// Hands a key to the power menu or the launcher.
  fn key_event(&mut self, key: Key, modifiers: Modifiers) {
    match &mut self.power {
      Some(menu) => {
        let effect = menu.key(&key, modifiers, Instant::now());
        self.apply_power(effect);
      }
      None => {
        let effect = self.model.key(key, modifiers);
        self.apply(effect);
      }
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
      move |_, _, state| {
        state.repeat_key(code);
        TimeoutAction::ToDuration(interval)
      },
    );
    if let (Ok(token), Some(keyboard)) = (token, &mut self.keyboard) {
      keyboard.repeat = Some((code, token));
    }
  }

  fn repeat_key(&mut self, code: u32) {
    let Some(xkb_state) = self.keyboard.as_ref().and_then(|k| k.state.as_ref())
    else {
      return;
    };
    let keycode = xkb::Keycode::new(code + 8);
    let modifiers = Modifiers {
      ctrl: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
      shift: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
      alt: xkb_state
        .mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE),
    };
    let keysym = xkb_state.key_get_one_sym(keycode);
    let text = xkb_state.key_get_utf8(keycode);
    if let Some(key) = translate(keysym, &text, modifiers) {
      self.key_event(key, modifiers);
    }
  }
}

/// The launcher's key for `keysym` with `text` under `modifiers`.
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
    keysyms::KEY_Up | keysyms::KEY_KP_Up => Key::Up,
    keysyms::KEY_Down | keysyms::KEY_KP_Down => Key::Down,
    keysyms::KEY_Left | keysyms::KEY_KP_Left => Key::Left,
    keysyms::KEY_Right | keysyms::KEY_KP_Right => Key::Right,
    keysyms::KEY_Page_Up | keysyms::KEY_KP_Page_Up => Key::PageUp,
    keysyms::KEY_Page_Down | keysyms::KEY_KP_Page_Down => Key::PageDown,
    keysyms::KEY_Home | keysyms::KEY_KP_Home => Key::Home,
    keysyms::KEY_End | keysyms::KEY_KP_End => Key::End,
    keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab => Key::Tab,
    keysyms::KEY_F2 => Key::F2,
    keysyms::KEY_F10 => Key::F10,
    keysyms::KEY_Menu => Key::Menu,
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

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _: &(),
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
        state.trace(json!({
          "event": "configure", "width": width, "height": height,
        }));
        if state.remapping {
          state.remapping = false;
          state.hidden = false;
          state.dirty = true;
        }
        // A compositor may configure before it knows the output; the
        // surface is drawn once a configure has a size.
        if width > 0 && height > 0 {
          state.size = Some((width, height));
          state.dirty = true;
        }
      }
      zwlr_layer_surface_v1::Event::Closed => {
        state.exit.get_or_insert(Exit::Closed);
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
  fn event(
    state: &mut Self,
    _: &wl_surface::WlSurface,
    event: wl_surface::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_surface::Event::Enter { output } = &event
      && let Some(global) = output.data::<u32>()
      && state.entered != Some(*global)
    {
      state.entered = Some(*global);
      state.backdrop_dirty = true;
    }
    // With a viewport the fractional scale is used instead.
    if let wl_surface::Event::PreferredBufferScale { factor } = event
      && factor != state.scale
      && factor > 0
      && state.viewport.is_none()
    {
      state.scale = factor;
      state.buffers.clear();
      state.dirty = true;
    }
  }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
  fn event(
    state: &mut Self,
    _: &wl_callback::WlCallback,
    event: wl_callback::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_callback::Event::Done { .. } = event {
      state.frame_pending = false;
      if state.fading() {
        state.backdrop_dirty = true;
      }
    }
  }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for State {
  fn event(
    state: &mut Self,
    _: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    index: &usize,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_buffer::Event::Release = event
      && let Some(buffer) = state.buffers.get_mut(*index)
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
        at: (0.0, 0.0),
        scroll: 0.0,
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
      wl_keyboard::Event::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
        ..
      } => {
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
        key,
        state: WEnum::Value(key_state),
        ..
      } => {
        state.key(key, key_state == wl_keyboard::KeyState::Pressed);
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
        surface_x,
        surface_y,
        ..
      } => {
        if let Some(pointer) = &mut state.pointer {
          pointer.at = (surface_x, surface_y);
          if let Some(shape) = &pointer.shape {
            shape.set_shape(serial, wp_cursor_shape_device_v1::Shape::Default);
          }
        }
        state.pointer_moved();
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
        button,
        state: WEnum::Value(button_state),
        ..
      } => {
        let Some(at) = state.pointer.as_ref().map(|pointer| pointer.at) else {
          return;
        };
        let (point, target) = state.pointer_target(at);
        let button = match button {
          BTN_LEFT => Button::Left,
          BTN_RIGHT => Button::Right,
          _ => Button::Other,
        };
        let pressed = button_state == wl_pointer::ButtonState::Pressed;
        if let Some(menu) = &mut state.power {
          let effect =
            menu.pointer_button(button, pressed, target, Instant::now());
          state.apply_power(effect);
          return;
        }
        let effect = state.model.pointer_button(button, pressed, point, target);
        state.apply(effect);
      }
      wl_pointer::Event::Axis {
        axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
        value,
        ..
      } => {
        let Some(pointer) = &mut state.pointer else {
          return;
        };
        if state.power.is_some() {
          return;
        }
        pointer.scroll += value;
        let rows = (pointer.scroll / AXIS_STEP).trunc();
        if rows != 0.0 {
          pointer.scroll -= rows * AXIS_STEP;
          let effect = state.model.scroll_by(rows as isize);
          state.apply(effect);
        }
      }
      _ => {}
    }
  }
}

impl State {
  fn pointer_moved(&mut self) {
    let Some(at) = self.pointer.as_ref().map(|pointer| pointer.at) else {
      return;
    };
    let (point, target) = self.pointer_target(at);
    if let Some(menu) = &mut self.power {
      let effect = menu.pointer_motion(target);
      self.apply_power(effect);
      return;
    }
    let effect = self.model.pointer_motion(point, target);
    self.apply(effect);
  }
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

impl Dispatch<WpFractionalScaleV1, ()> for State {
  fn event(
    state: &mut Self,
    _: &WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
      && scale != state.scale120
      && scale > 0
    {
      state.trace(json!({"event": "scale", "scale120": scale}));
      state.scale120 = scale;
      state.buffers.clear();
      state.dirty = true;
    }
  }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
  fn event(
    _: &mut Self,
    _: &wl_output::WlOutput,
    _: wl_output::Event,
    _: &u32,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
  }
}

ignore_events!(
  wl_compositor::WlCompositor,
  wl_shm::WlShm,
  wl_shm_pool::WlShmPool,
  ZwlrLayerShellV1,
  WpCursorShapeManagerV1,
  WpCursorShapeDeviceV1,
  WpFractionalScaleManagerV1,
  WpViewporter,
  WpViewport,
);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keys_translate_with_and_without_ctrl() {
    let plain = Modifiers::NONE;
    let ctrl = Modifiers::CTRL;
    let sym = |raw| xkb::Keysym::new(raw);
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_a), "a", plain),
      Some(Key::Text("a".into()))
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_D), "\u{4}", ctrl),
      Some(Key::Char('d'))
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_Return), "\r", plain),
      Some(Key::Enter)
    );
    assert_eq!(
      translate(sym(xkb::keysyms::KEY_ISO_Left_Tab), "", plain),
      Some(Key::Tab)
    );
    assert_eq!(translate(sym(xkb::keysyms::KEY_Shift_L), "", plain), None);
  }
}
