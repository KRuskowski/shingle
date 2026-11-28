use serde_json::json;

use super::*;

/// A system that records what it was asked to do and does none of it.
#[derive(Default)]
struct Fake {
  spawned: Vec<String>,
  calls: Vec<String>,
  terminated: Vec<i32>,
  methods: Vec<&'static str>,
  ipc_fails: bool,
  compositor: Option<Compositor>,
}

impl System for Fake {
  fn spawn(&mut self, line: &str) -> Result<(), String> {
    self.spawned.push(line.to_owned());
    Ok(())
  }

  fn ipc(&mut self, _: &Path, method: &str) -> Result<Value, String> {
    self.calls.push(method.to_owned());
    if self.ipc_fails {
      return Err("refused".into());
    }
    Ok(match method {
      "list-methods" => json!({"methods": self.methods}),
      QUIT_METHOD => json!({"result": "ok"}),
      _ => json!({"error": "unknown"}),
    })
  }

  fn compositor(&mut self) -> Option<Compositor> {
    self.compositor.clone()
  }

  fn terminate(&mut self, pid: i32) -> Result<(), String> {
    self.terminated.push(pid);
    Ok(())
  }
}

fn environment() -> Environment {
  Environment {
    lock_command: "shingle-lock".into(),
    ipc: Some("/run/ipc".into()),
    session_id: Some("c2".into()),
    dry_run: false,
  }
}

fn shingle_ipc() -> Fake {
  Fake {
    methods: vec!["list-methods", QUIT_METHOD],
    ..Fake::default()
  }
}

fn run(action: PowerAction, fake: &mut Fake) -> Result<Ran, String> {
  execute(action, &PowerConfig::default(), &environment(), fake)
}

#[test]
fn the_machine_actions_go_through_systemctl() {
  for (action, line) in [
    (PowerAction::Suspend, "systemctl suspend"),
    (PowerAction::Restart, "systemctl reboot"),
    (PowerAction::Shutdown, "systemctl poweroff"),
    (PowerAction::Lock, "shingle-lock"),
  ] {
    let mut fake = Fake::default();
    assert_eq!(run(action, &mut fake), Ok(Ran::Command(line.into())));
    assert_eq!(fake.spawned, [line]);
  }
}

#[test]
fn overrides_run_instead_even_in_a_dry_run() {
  let mut config = PowerConfig::default();
  config.shutdown.command = "record shutdown".into();
  config.logout.command = "record logout".into();
  let environment = Environment {
    dry_run: true,
    ..environment()
  };
  let mut fake = shingle_ipc();
  for action in [PowerAction::Shutdown, PowerAction::Logout] {
    execute(action, &config, &environment, &mut fake).unwrap();
  }
  assert_eq!(fake.spawned, ["record shutdown", "record logout"]);
  assert!(fake.calls.is_empty());
}

#[test]
fn a_dry_run_runs_none_of_the_actions_own_commands() {
  let environment = Environment {
    dry_run: true,
    ..environment()
  };
  let config = PowerConfig::default();
  let mut fake = Fake {
    compositor: Some(Compositor {
      pid: 7,
      comm: "shingle".into(),
      nested: false,
    }),
    ..Fake::default()
  };
  for action in PowerAction::ALL {
    let ran = execute(action, &config, &environment, &mut fake).unwrap();
    assert!(matches!(ran, Ran::DryRun(_)), "{action:?}: {ran:?}");
  }
  assert!(fake.spawned.is_empty());
  assert!(fake.terminated.is_empty());
  assert!(!fake.calls.contains(&QUIT_METHOD.to_owned()));
}

#[test]
fn log_out_under_shingle_calls_its_quit_method() {
  let mut fake = shingle_ipc();
  assert_eq!(
    run(PowerAction::Logout, &mut fake),
    Ok(Ran::Ipc(QUIT_METHOD.into()))
  );
  assert_eq!(fake.calls, ["list-methods", QUIT_METHOD]);
  assert!(fake.spawned.is_empty());
}

#[test]
fn log_out_without_its_ipc_ends_a_shingle_it_is_connected_to() {
  let mut fake = Fake {
    ipc_fails: true,
    compositor: Some(Compositor {
      pid: 42,
      comm: "shingle".into(),
      nested: true,
    }),
    ..Fake::default()
  };
  assert_eq!(run(PowerAction::Logout, &mut fake), Ok(Ran::Terminated(42)));
  assert_eq!(fake.terminated, [42]);
  assert!(fake.spawned.is_empty());
}

#[test]
fn log_out_under_wayfire_ends_the_logind_session() {
  // Wayfire's IPC lists no shingle/quit.
  let mut fake = Fake {
    methods: vec!["list-methods", "window-rules/list-views"],
    compositor: Some(Compositor {
      pid: 9,
      comm: "wayfire".into(),
      nested: false,
    }),
    ..Fake::default()
  };
  assert_eq!(
    run(PowerAction::Logout, &mut fake),
    Ok(Ran::Command("loginctl terminate-session c2".into()))
  );
  assert_eq!(fake.calls, ["list-methods"]);
  assert!(fake.terminated.is_empty());
}

#[test]
fn log_out_refuses_to_end_a_nested_compositors_host_session() {
  let mut fake = Fake {
    compositor: Some(Compositor {
      pid: 9,
      comm: "wayfire".into(),
      nested: true,
    }),
    ..Fake::default()
  };
  assert!(run(PowerAction::Logout, &mut fake).is_err());
  let environment = Environment {
    ipc: None,
    session_id: None,
    ..environment()
  };
  let mut fake = Fake::default();
  assert!(
    execute(
      PowerAction::Logout,
      &PowerConfig::default(),
      &environment,
      &mut fake
    )
    .is_err()
  );
  assert!(fake.spawned.is_empty() && fake.terminated.is_empty());
}

#[test]
fn the_environment_names_the_lock_ipc_session_and_dry_run() {
  let values = [
    ("WAYFIRE_SOCKET", "/run/user/1/wayfire.sock"),
    ("XDG_SESSION_ID", "3"),
    (DRY_RUN, "1"),
  ];
  let var = |name: &str| {
    values
      .iter()
      .find(|(key, _)| *key == name)
      .map(|(_, value)| OsString::from(value))
  };
  let environment = Environment::from_env(var, "shingle-lock");
  assert_eq!(environment.lock_command, "shingle-lock");
  assert_eq!(
    environment.ipc.as_deref(),
    Some(Path::new("/run/user/1/wayfire.sock"))
  );
  assert_eq!(environment.session_id.as_deref(), Some("3"));
  assert!(environment.dry_run);
  let locked = |name: &str| {
    (name == "SHINGLE_LOCK").then(|| OsString::from("swaylock -f"))
  };
  let environment = Environment::from_env(locked, "shingle-lock");
  assert_eq!(environment.lock_command, "swaylock -f");
  assert_eq!(environment.ipc, None);
  assert!(!environment.dry_run);
}

#[test]
fn nested_compositors_have_a_wayland_display_of_their_own() {
  assert!(nested(b"HOME=/h\0WAYLAND_DISPLAY=wayland-1\0"));
  assert!(nested(b"WAYLAND_SOCKET=3"));
  assert!(!nested(b"HOME=/h\0WAYLAND_DISPLAY=\0XDG_SESSION_ID=2\0"));
  assert!(!nested(b""));
}

fn now() -> Instant {
  Instant::now()
}

#[test]
fn a_confirmation_arms_confirms_and_lapses() {
  let start = now();
  let mut confirmation = Confirmation::new(Duration::from_secs(4));
  assert!(!confirmation.request("restart", start));
  assert_eq!(confirmation.armed(), Some(&"restart"));
  assert_eq!(
    confirmation.deadline(),
    Some(start + Duration::from_secs(4))
  );
  assert!(!confirmation.expire(start + Duration::from_secs(3)));
  assert!(confirmation.request("restart", start + Duration::from_secs(3)));
  assert_eq!(confirmation.armed(), None);
  // Another thing re-arms; a late second request arms again.
  assert!(!confirmation.request("restart", start));
  assert!(!confirmation.request("shutdown", start));
  assert_eq!(confirmation.armed(), Some(&"shutdown"));
  assert!(!confirmation.request("shutdown", start + Duration::from_secs(5)));
  assert!(confirmation.expire(start + Duration::from_secs(9)));
  assert!(!confirmation.clear());
}

fn menu() -> PowerMenu {
  PowerMenu::new(&PowerConfig::default())
}

fn text(text: &str) -> Key {
  Key::Text(text.into())
}

#[test]
fn the_menu_shows_the_shown_actions_with_their_labels() {
  let menu = menu();
  let labels = menu
    .buttons
    .iter()
    .map(|button| button.label.as_str())
    .collect::<Vec<_>>();
  assert_eq!(
    labels,
    ["Lock", "Log out", "Suspend", "Restart", "Shut down"]
  );
  let mut config = PowerConfig::default();
  config.suspend.hidden = true;
  config.restart.label = "Reboot".into();
  let menu = PowerMenu::new(&config);
  let labels = menu
    .buttons
    .iter()
    .map(|button| button.label.as_str())
    .collect::<Vec<_>>();
  assert_eq!(labels, ["Lock", "Log out", "Reboot", "Shut down"]);
  assert_eq!(menu.hint(), "← → choose · Enter · Esc closes");
}

#[test]
fn arrows_and_tab_move_the_focus_and_wrap() {
  let mut menu = menu();
  let at = now();
  let none = Modifiers::NONE;
  let shift = Modifiers {
    shift: true,
    ..Modifiers::NONE
  };
  assert_eq!(menu.key(&Key::Left, none, at), PowerEffect::Redraw);
  assert_eq!(menu.selected, 4);
  menu.key(&Key::Right, none, at);
  assert_eq!(menu.selected, 0);
  menu.key(&Key::Tab, none, at);
  menu.key(&Key::Down, none, at);
  assert_eq!(menu.selected, 2);
  menu.key(&Key::Tab, shift, at);
  assert_eq!(menu.selected, 1);
  menu.key(&Key::End, none, at);
  assert_eq!(menu.selected, 4);
  assert_eq!(menu.key(&Key::End, none, at), PowerEffect::None);
  menu.key(&Key::Home, none, at);
  assert_eq!(menu.selected, 0);
}

#[test]
fn lock_and_suspend_run_at_once() {
  let mut menu = menu();
  let at = now();
  assert_eq!(
    menu.key(&Key::Enter, Modifiers::NONE, at),
    PowerEffect::Run(PowerAction::Lock)
  );
  assert_eq!(
    menu.key(&text("u"), Modifiers::NONE, at),
    PowerEffect::Run(PowerAction::Suspend)
  );
  assert_eq!(
    menu.key(&text("L"), Modifiers::NONE, at),
    PowerEffect::Run(PowerAction::Lock)
  );
  assert_eq!(menu.key(&text("x"), Modifiers::NONE, at), PowerEffect::None);
  assert_eq!(
    menu.key(&text("l"), Modifiers::CTRL, at),
    PowerEffect::None,
    "Ctrl+L is no letter"
  );
}

#[test]
fn destructive_actions_ask_once_more_in_place() {
  let mut menu = menu();
  let at = now();
  let none = Modifiers::NONE;
  assert_eq!(menu.key(&text("r"), none, at), PowerEffect::Redraw);
  assert_eq!(menu.selected, 3);
  assert!(menu.is_armed(3));
  assert_eq!(menu.label(3), "Restart?");
  assert_eq!(menu.label(4), "Shut down");
  assert_eq!(
    menu.hint(),
    "Press Enter or click again to restart · Esc cancels"
  );
  assert_eq!(
    menu.key(&Key::Enter, none, at),
    PowerEffect::Run(PowerAction::Restart)
  );
  // The same letter twice confirms too.
  assert_eq!(menu.key(&text("s"), none, at), PowerEffect::Redraw);
  assert_eq!(
    menu.key(&text("s"), none, at),
    PowerEffect::Run(PowerAction::Shutdown)
  );
  // E for log out, then another letter re-arms that one.
  menu.key(&text("e"), none, at);
  assert_eq!(menu.label(1), "Log out?");
  menu.key(&text("r"), none, at);
  assert!(!menu.is_armed(1) && menu.is_armed(3));
}

#[test]
fn escape_and_moving_on_disarm_and_time_reverts() {
  let mut menu = menu();
  let at = now();
  let none = Modifiers::NONE;
  menu.key(&text("s"), none, at);
  assert_eq!(menu.key(&Key::Escape, none, at), PowerEffect::Redraw);
  assert!(!menu.is_armed(4));
  assert_eq!(menu.key(&Key::Escape, none, at), PowerEffect::Close);
  menu.key(&text("s"), none, at);
  menu.key(&Key::Left, none, at);
  assert!(!menu.is_armed(4));
  menu.key(&text("s"), none, at);
  assert!(!menu.expire(at + Duration::from_secs(3)));
  assert!(menu.expire(at + Duration::from_secs(4)));
  assert_eq!(menu.label(4), "Shut down");
  // After the time is up Enter only asks again.
  assert_eq!(
    menu.key(&Key::Enter, none, at + Duration::from_secs(5)),
    PowerEffect::Redraw
  );
}

#[test]
fn hover_focuses_and_a_click_activates_or_closes() {
  let mut menu = menu();
  let at = now();
  assert_eq!(menu.pointer_motion(Target::Row(2)), PowerEffect::Redraw);
  assert_eq!(menu.selected, 2);
  assert_eq!(menu.pointer_motion(Target::Row(2)), PowerEffect::None);
  let click = |menu: &mut PowerMenu, target| {
    menu.pointer_button(Button::Left, true, target, at);
    menu.pointer_button(Button::Left, false, target, at)
  };
  assert_eq!(
    click(&mut menu, Target::Row(2)),
    PowerEffect::Run(PowerAction::Suspend)
  );
  assert_eq!(click(&mut menu, Target::Row(4)), PowerEffect::Redraw);
  // Hovering elsewhere keeps the question; a second click confirms.
  menu.pointer_motion(Target::Row(3));
  assert!(menu.is_armed(4));
  assert_eq!(
    click(&mut menu, Target::Row(4)),
    PowerEffect::Run(PowerAction::Shutdown)
  );
  assert_eq!(click(&mut menu, Target::Panel), PowerEffect::None);
  assert_eq!(click(&mut menu, Target::Backdrop), PowerEffect::Close);
  // A press on a button released outside does nothing.
  menu.pointer_button(Button::Left, true, Target::Row(0), at);
  assert_eq!(
    menu.pointer_button(Button::Left, false, Target::Backdrop, at),
    PowerEffect::None
  );
  assert_eq!(
    menu.pointer_button(Button::Right, false, Target::Backdrop, at),
    PowerEffect::None
  );
}

#[test]
fn entries_are_in_the_session_category_with_built_in_icons() {
  let mut config = PowerConfig::default();
  config.lock.hidden = true;
  config.shutdown.label = "Power off".into();
  let entries = entries(&config);
  let names = entries
    .iter()
    .map(|entry| entry.name.as_str())
    .collect::<Vec<_>>();
  assert_eq!(names, ["Log out", "Suspend", "Restart", "Power off"]);
  for entry in &entries {
    assert_eq!(entry.kind, EntryKind::Power);
    assert_eq!(entry.category, SESSION);
    assert!(lucide::svg(&entry.icon).is_some(), "{}", entry.icon);
    let action = entry_action(&entry.id).unwrap();
    assert_eq!(entry.id, entry_id(action));
  }
  assert_eq!(entry_action("power:hibernate"), None);
  assert_eq!(entry_action("firefox.desktop"), None);
  assert_eq!(letter(PowerAction::Logout), 'e');
}

#[test]
fn ipc_requests_are_length_prefixed_json() {
  use std::io::{Read, Write};
  let directory = tempfile::tempdir().unwrap();
  let path = directory.path().join("ipc");
  let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
  let server = std::thread::spawn(move || {
    let (mut stream, _) = listener.accept().unwrap();
    let mut length = [0; 4];
    stream.read_exact(&mut length).unwrap();
    let mut body = vec![0; u32::from_ne_bytes(length) as usize];
    stream.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    let reply = json!({"result": "ok", "asked": request["method"]});
    let reply = reply.to_string();
    stream
      .write_all(&(reply.len() as u32).to_ne_bytes())
      .unwrap();
    stream.write_all(reply.as_bytes()).unwrap();
  });
  let reply = ipc_request(&path, QUIT_METHOD).unwrap();
  server.join().unwrap();
  assert_eq!(reply["asked"], QUIT_METHOD);
  assert!(ipc_request(&directory.path().join("none"), "x").is_err());
}
