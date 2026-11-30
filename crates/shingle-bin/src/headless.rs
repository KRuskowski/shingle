//! The headless backend: the compositor without display or input devices,
//! serving clients and IPC until SIGINT, SIGTERM or a quit request.

use std::{
  collections::BTreeMap,
  error::Error,
  ffi::OsString,
  path::Path,
  process::Child,
  time::{Duration, Instant},
};

use shingle::{
  ClientEnvironment, Compositor, Config, InputDeviceId, InputDeviceInfo,
  InputDeviceKind, OutputInfo,
};
use shingle_config::ShingleConfig;
use shingle_frontend::MAX_SLEEP;
use shingle_session::{
  Durability, SessionSnapshot, SessionStore, SyncCommand, launch_autostart,
  launch_program, launch_saved,
};

/// How many outputs Shingle starts with: `--outputs`, else the backend's
/// variable `variable` as wlroots reads it (`WLR_HEADLESS_OUTPUTS` for
/// headless and offscreen, `WLR_WL_OUTPUTS` for nested), else 1.
///
/// # Errors
///
/// When the variable is set but is not a positive number.
pub fn output_count(
  option: Option<u32>,
  variable: Option<&str>,
) -> Result<u32, crate::cli::UsageError> {
  match (option, variable) {
    (Some(count), _) => Ok(count),
    (None, Some(text)) => crate::cli::output_count(text),
    (None, None) => Ok(1),
  }
}

/// Runs Shingle headless with `config` and `outputs` outputs, named
/// `HEADLESS-1` to `HEADLESS-N` and each sized and placed by its
/// `[output:HEADLESS-N]` entry, and saves the session when it ends.
///
/// With `ipc_path`, Wayfire IPC is served there, and every client finds it
/// as `WAYFIRE_SOCKET`. `config_path` is the file `yaml` was loaded from,
/// `None` for the default one; clients find a Wayfire file as
/// `WAYFIRE_CONFIG_FILE`. `spawn`, if not empty, is a program and its
/// arguments to start as a client.
pub fn run(
  yaml: ShingleConfig,
  config_path: Option<&Path>,
  ipc_path: Option<&Path>,
  spawn: Vec<OsString>,
  outputs: u32,
) -> Result<(), Box<dyn Error>> {
  let store = if let Some(path) = &yaml.session.path {
    SessionStore::new(path)
  } else {
    SessionStore::default_location()?
  };
  let restored = if yaml.session.restore {
    store.load()?
  } else {
    None
  };
  let keymap = yaml.input.load_keymap()?;
  let config = Config::from(yaml.clone());
  let (mut compositor, snapshot) = if let Some((core, snapshot)) = restored {
    (Compositor::with_core(config, core)?, Some(snapshot))
  } else {
    (Compositor::new(config)?, None)
  };
  compositor.set_keymap(&keymap)?;
  let config_path = config_path
    .map(Path::to_owned)
    .unwrap_or_else(shingle_config::default_path);
  compositor
    .set_wayfire_config_file(yaml.wayfire_config_file(&config_path).as_deref());
  add_outputs(&mut compositor, outputs)?;
  // Every output is there, so a restored session's sets are settled
  // before any client connects.
  compositor.restore_outputs();
  register_stipc_devices(&mut compositor);
  if let Some(path) = ipc_path {
    compositor.enable_ipc(path)?;
  }
  let discard_output = yaml.behavior.discard_command_output;
  let environment = compositor.client_environment();
  let mut session_children = snapshot
    .as_ref()
    .map(|snapshot| {
      let report = launch_saved(snapshot, &environment, discard_output);
      for error in &report.failed {
        shingle::report!("shingle: session restore launch failed: {error}");
      }
      report
        .launched
        .into_iter()
        .map(|launched| launched.child)
        .collect::<Vec<_>>()
    })
    .unwrap_or_default();
  let autostart = launch_autostart(
    &yaml.autostart,
    snapshot.as_ref(),
    &environment,
    discard_output,
  );
  for error in &autostart.failed {
    shingle::report!("shingle: {error}");
  }
  session_children.extend(autostart.children);
  println!(
    "WAYLAND_DISPLAY={}",
    compositor.socket_name().to_string_lossy()
  );
  if let Some(display) = compositor.x_display() {
    println!("DISPLAY={display}");
  }
  if let Some(child) = spawn_client(&spawn, &environment)? {
    session_children.push(child);
  }
  // Reaped as they exit, through their pidfds.
  for child in session_children {
    compositor.adopt_child(child);
  }
  run_with_frames(&mut compositor)?;
  // The exit waits for no disk (docs/design/session-exit.md).
  shut_down(compositor, |snapshot| {
    store.save_snapshot_with(
      snapshot,
      Durability::Unsynced,
      &SyncCommand::default(),
    )
  })?;
  Ok(())
}

/// Ends a compositor whose loop has finished: takes the session snapshot,
/// drops the compositor, which stops Xwayland, removes the X display's
/// lock and sockets and closes the Wayland and IPC sockets, and only then
/// hands the snapshot to `save`.
///
/// The display is freed first, so that a SIGKILL sent because the exit
/// took too long leaves nothing behind, as when saving still synced to
/// disk, which took more than 10 s on a busy one.
fn shut_down<E>(
  compositor: Compositor,
  save: impl FnOnce(&SessionSnapshot) -> Result<(), E>,
) -> Result<(), E> {
  let snapshot = compositor.core().snapshot();
  drop(compositor);
  save(&snapshot)
}

/// Adds `HEADLESS-2` to `HEADLESS-count` beside the compositor's first
/// output, each at the size its configuration entry gives.
pub(crate) fn add_outputs(
  compositor: &mut Compositor,
  count: u32,
) -> Result<(), shingle::Error> {
  for number in 2..=count {
    let name = format!("HEADLESS-{number}");
    let physical = compositor.configured_physical_size(&name);
    compositor.add_output(
      OutputInfo {
        name,
        ..OutputInfo::default()
      },
      physical,
    )?;
  }
  Ok(())
}

/// Serves clients until shutdown, reporting a frame for each output at
/// its refresh rate as wlroots' headless backend does for Wayfire, so that
/// clients waiting for frame callbacks or FIFO barriers keep drawing.
/// Without it, a nested Shingle in a headless one drew one frame only.
/// Frames are reported only while one is wanted
/// ([`Compositor::frame_wanted`]), as wlroots schedules a headless frame
/// only when something asks for it, so that an idle headless Shingle
/// sleeps (docs/design/native-backend.md, "Sleeping when idle"); then at
/// most [`MAX_SLEEP`]. Outputs created over IPC are paced as soon as they
/// appear. Events are drained each turn, which is when IPC watchers get
/// them.
fn run_with_frames(compositor: &mut Compositor) -> Result<(), shingle::Error> {
  let mut pacer = FramePacer::default();
  while !compositor.shutdown_requested() {
    let now = Instant::now();
    let wanted = compositor.frame_wanted();
    let outputs = compositor
      .outputs()
      .into_iter()
      .filter(|output| !output.dark)
      .map(|output| (output.handle.name().to_owned(), output.info.refresh_mhz))
      .collect::<Vec<_>>();
    for name in pacer.due(now, &outputs, wanted) {
      compositor.frame_now(&shingle::OutputHandle::new(name));
    }
    let wake = wake_time(
      now,
      wanted.then(|| pacer.next_wake()).flatten(),
      compositor.next_deadline(),
    );
    compositor.poll(Some(wake.saturating_duration_since(Instant::now())))?;
    compositor.drain_events();
  }
  Ok(())
}

/// When the headless loop wakes after a turn at `now`: the next frame
/// while one is wanted, the compositor's next deadline, and otherwise
/// after [`MAX_SLEEP`].
fn wake_time(
  now: Instant,
  frame: Option<Instant>,
  deadline: Option<Instant>,
) -> Instant {
  [Some(now + MAX_SLEEP), frame, deadline]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(now + MAX_SLEEP)
}

/// When each output's next frame is due.
#[derive(Debug, Default)]
struct FramePacer {
  next: BTreeMap<String, Instant>,
}

impl FramePacer {
  /// The outputs, given by name and refresh rate in millihertz, whose
  /// frame is due at `now` while a frame is `wanted`; each gets its next
  /// deadline one interval later, or one interval after `now` if it fell
  /// behind, as after an idle spell. A new output's first frame is one
  /// interval away, and outputs that are gone are forgotten. Unwanted,
  /// no frame is due.
  fn due(
    &mut self,
    now: Instant,
    outputs: &[(String, u32)],
    wanted: bool,
  ) -> Vec<String> {
    self
      .next
      .retain(|name, _| outputs.iter().any(|(output, _)| output == name));
    let mut due = Vec::new();
    for (name, refresh_mhz) in outputs {
      let interval = frame_interval(*refresh_mhz);
      let next = self.next.entry(name.clone()).or_insert(now + interval);
      if wanted && now >= *next {
        due.push(name.clone());
        *next += interval;
        if *next <= now {
          *next = now + interval;
        }
      }
    }
    due
  }

  /// The earliest deadline, if any output is paced.
  fn next_wake(&self) -> Option<Instant> {
    self.next.values().min().copied()
  }
}

/// The time between frames at `refresh_mhz` (millihertz); 60 Hz when it
/// is not known.
pub(crate) fn frame_interval(refresh_mhz: u32) -> Duration {
  let refresh_mhz = if refresh_mhz == 0 {
    60_000
  } else {
    refresh_mhz
  };
  Duration::from_nanos(1_000_000_000_000 / u64::from(refresh_mhz))
}

/// Registers a keyboard, a pointer and a touch device for STIPC input
/// (`stipc/feed_key`, `feed_button`, `move_cursor`, `touch`), which
/// Wayfire's stipc plugin creates as headless input devices on any
/// backend. Headless and offscreen have no other devices.
pub(crate) fn register_stipc_devices(
  compositor: &mut Compositor,
) -> Vec<InputDeviceId> {
  [
    ("Shingle headless keyboard", InputDeviceKind::Keyboard),
    ("Shingle headless pointer", InputDeviceKind::Pointer),
    ("Shingle headless touch", InputDeviceKind::Touch),
  ]
  .into_iter()
  .map(|(name, kind)| {
    compositor.add_input_device(InputDeviceInfo {
      name: name.into(),
      vendor: None,
      product: None,
      kind,
    })
  })
  .collect()
}

/// Starts `spawn`'s program, if any, with its arguments in the client
/// `environment`, as the nested backend does.
fn spawn_client(
  spawn: &[OsString],
  environment: &ClientEnvironment,
) -> std::io::Result<Option<Child>> {
  let Some((program, arguments)) = spawn.split_first() else {
    return Ok(None);
  };
  launch_program(program, arguments, environment).map(Some)
}

#[cfg(test)]
mod tests {
  use std::ffi::OsStr;

  use super::*;

  /// The environment of a compositor on `wayland-9` without IPC.
  fn environment() -> ClientEnvironment {
    ClientEnvironment::new(OsStr::new("wayland-9"), None, None)
  }

  #[test]
  fn frames_follow_the_refresh_rate() {
    assert_eq!(frame_interval(60_000), Duration::from_nanos(16_666_666));
    assert_eq!(frame_interval(0), frame_interval(60_000));
    assert_eq!(frame_interval(144_000), Duration::from_nanos(6_944_444));
  }

  #[test]
  fn the_output_count_prefers_the_option() {
    assert_eq!(output_count(Some(3), Some("2")).unwrap(), 3);
    assert_eq!(output_count(None, Some("2")).unwrap(), 2);
    assert_eq!(output_count(None, None).unwrap(), 1);
    assert!(output_count(None, Some("0")).is_err());
  }

  #[test]
  fn each_output_is_paced_at_its_own_rate() {
    let start = Instant::now();
    let outputs = [("A".to_owned(), 60_000), ("B".to_owned(), 30_000)];
    let mut pacer = FramePacer::default();
    assert!(pacer.due(start, &outputs, true).is_empty());
    let count = |pacer: &mut FramePacer, name: &str| {
      let mut frames = 0;
      for step in 1..=1000 {
        let now = start + Duration::from_millis(step);
        frames += pacer
          .due(now, &outputs, true)
          .iter()
          .filter(|due| due.as_str() == name)
          .count();
      }
      frames
    };
    let mut first = FramePacer::default();
    first.due(start, &outputs, true);
    assert_eq!(count(&mut first, "A"), 60);
    let mut second = FramePacer::default();
    second.due(start, &outputs, true);
    assert_eq!(count(&mut second, "B"), 30);
    // An output that is gone is forgotten; a new one starts one frame on.
    let later = start + Duration::from_secs(2);
    let replaced = [("C".to_owned(), 60_000)];
    assert!(pacer.due(later, &replaced, true).is_empty());
    assert_eq!(
      pacer.next_wake(),
      Some(later + frame_interval(60_000)),
      "only C is paced"
    );
  }

  // Sleeping when idle: no frame is due while none is wanted, and the
  // first one after an idle spell comes at once and paces on from there.
  #[test]
  fn frames_are_due_only_while_one_is_wanted() {
    let start = Instant::now();
    let outputs = [("A".to_owned(), 60_000)];
    let mut pacer = FramePacer::default();
    pacer.due(start, &outputs, true);
    let idle = start + Duration::from_secs(5);
    assert!(pacer.due(idle, &outputs, false).is_empty());
    assert_eq!(pacer.due(idle, &outputs, true), ["A"]);
    let interval = frame_interval(60_000);
    assert_eq!(pacer.next_wake(), Some(idle + interval));
    assert!(pacer.due(idle + interval / 2, &outputs, true).is_empty());
  }

  #[test]
  fn an_idle_headless_loop_sleeps_until_the_cap_or_a_deadline() {
    let now = Instant::now();
    assert_eq!(wake_time(now, None, None), now + MAX_SLEEP);
    let frame = now + Duration::from_millis(16);
    assert_eq!(wake_time(now, Some(frame), None), frame);
    let deadline = now + Duration::from_millis(300);
    assert_eq!(wake_time(now, None, Some(deadline)), deadline);
    let late = now + Duration::from_secs(5);
    assert_eq!(wake_time(now, None, Some(late)), now + MAX_SLEEP);
  }

  // An idle compositor wants no headless frame, so its loop sleeps.
  #[test]
  fn an_idle_compositor_wants_no_frame() {
    let path = std::env::temp_dir()
      .join(format!("shingle-headless-wanted-{}", std::process::id()));
    let mut compositor =
      Compositor::with_socket_path(Config::default(), &path).unwrap();
    compositor.dispatch_pending().unwrap();
    assert!(!compositor.frame_wanted(), "an idle compositor wants none");
    drop(compositor);
    let _ = std::fs::remove_file(path);
  }

  #[test]
  fn extra_outputs_are_headless_2_onwards_side_by_side() {
    let path = std::env::temp_dir()
      .join(format!("shingle-headless-outputs-{}", std::process::id()));
    let mut compositor =
      Compositor::with_socket_path(Config::default(), &path).unwrap();
    add_outputs(&mut compositor, 3).unwrap();
    let outputs = compositor
      .outputs()
      .into_iter()
      .map(|output| (output.handle.name().to_owned(), output.rect.x))
      .collect::<Vec<_>>();
    assert_eq!(
      outputs,
      [
        ("HEADLESS-1".to_owned(), 0),
        ("HEADLESS-2".to_owned(), 1280),
        ("HEADLESS-3".to_owned(), 2560),
      ]
    );
    drop(compositor);
    let _ = std::fs::remove_file(path);
  }

  #[test]
  fn stipc_devices_are_registered() {
    let path = std::env::temp_dir()
      .join(format!("shingle-headless-test-{}", std::process::id()));
    let mut compositor =
      Compositor::with_socket_path(Config::default(), &path).unwrap();
    let ids = register_stipc_devices(&mut compositor);
    let kinds = ids
      .iter()
      .map(|id| compositor.input_device(*id).unwrap().kind)
      .collect::<Vec<_>>();
    assert_eq!(
      kinds,
      [
        InputDeviceKind::Keyboard,
        InputDeviceKind::Pointer,
        InputDeviceKind::Touch
      ]
    );
    drop(compositor);
    let _ = std::fs::remove_file(path);
  }

  #[test]
  fn shutdown_frees_the_displays_before_the_session_is_saved() {
    let directory = std::env::temp_dir()
      .join(format!("shingle-headless-shutdown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let config = Config {
      xwayland: shingle::XwaylandSettings {
        mode: shingle_config::XwaylandMode::Lazy,
        socket_base: directory.clone(),
        program: Some("/nonexistent/shingle-test-xwayland".into()),
        ..shingle::XwaylandSettings::default()
      },
      ..Config::default()
    };
    let socket = directory.join("wayland");
    let compositor = Compositor::with_socket_path(config, &socket).unwrap();
    assert!(directory.join(".X0-lock").exists());
    assert!(socket.exists());
    let mut outputs = 0;
    shut_down(compositor, |snapshot| {
      // What a SIGKILL during a slow save would leave behind.
      assert!(!directory.join(".X0-lock").exists());
      assert!(!directory.join(".X11-unix/X0").exists());
      assert!(!socket.exists());
      outputs = snapshot.wsets.len();
      Ok::<(), ()>(())
    })
    .unwrap();
    assert_eq!(outputs, 1);
    std::fs::remove_dir_all(directory).unwrap();
  }

  #[test]
  fn nothing_to_spawn() {
    assert!(spawn_client(&[], &environment()).unwrap().is_none());
  }

  #[test]
  fn spawned_client_gets_the_socket_and_arguments() {
    let spawn = [
      "sh",
      "-c",
      concat!(
        r#"test "$WAYLAND_DISPLAY" = wayland-9 && test "$0" = x"#,
        r#" && test -z "${DISPLAY+set}${WAYFIRE_SOCKET+set}""#,
      ),
      "x",
    ]
    .map(OsString::from);
    let mut child = spawn_client(&spawn, &environment())
      .expect("sh starts")
      .expect("a child");
    assert!(child.wait().expect("sh exits").success());
  }

  #[test]
  fn missing_program_is_an_error() {
    let spawn = [OsString::from("/nonexistent/shingle-test-program")];
    assert!(spawn_client(&spawn, &environment()).is_err());
  }
}
