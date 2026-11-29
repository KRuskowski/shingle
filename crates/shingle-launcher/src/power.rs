//! The power menu (docs/design/power-menu.md): its buttons and what keys,
//! the pointer and time do to them ([`PowerMenu`]), the confirmation that
//! destructive actions ask for ([`Confirmation`]), the launcher's Session
//! entries ([`entries`]) and what each action runs ([`execute`]), all
//! without Wayland or a GPU. What runs goes through [`System`], which the
//! tests fake, so that nothing here ever powers anything off in a test.

use std::{
  ffi::OsString,
  path::{Path, PathBuf},
  time::{Duration, Instant},
};

use serde_json::Value;
pub use shingle_config::PowerAction;
use shingle_config::PowerConfig;

use crate::{
  desktop::shell_quote,
  index::{Entry, EntryKind},
  lucide,
  model::{Button, Key, Modifiers, Target},
};

/// The launcher's category of the power entries.
pub const SESSION: &str = "Session";
/// The prefix of a power entry's ID, followed by the action's name.
pub const ENTRY_PREFIX: &str = "power:";
/// The IPC method that ends a Shingle session, saving it.
pub const QUIT_METHOD: &str = "shingle/quit";
/// The environment variable that, set to 1, makes the actions' own
/// commands print what they would run instead of running it; overrides
/// in `power` still run. The GPU harness sets it.
pub const DRY_RUN: &str = "SHINGLE_POWER_DRY_RUN";

/// The Lucide icon of `action`.
pub fn lucide_name(action: PowerAction) -> &'static str {
  match action {
    PowerAction::Lock => "lock",
    PowerAction::Logout => "log-out",
    PowerAction::Suspend => "moon",
    PowerAction::Restart => "rotate-ccw",
    PowerAction::Shutdown => "power",
  }
}

/// The name the icon store knows `action`'s icon by.
pub fn icon(action: PowerAction) -> String {
  lucide::icon_name(lucide_name(action))
}

/// The key that chooses `action` in the menu: the first letter of its
/// default label but for log out's E and suspend's U, which L and S
/// already take.
pub fn letter(action: PowerAction) -> char {
  match action {
    PowerAction::Lock => 'l',
    PowerAction::Logout => 'e',
    PowerAction::Suspend => 'u',
    PowerAction::Restart => 'r',
    PowerAction::Shutdown => 's',
  }
}

/// The question a destructive action's button shows while it waits for
/// its confirmation.
pub fn question(label: &str) -> String {
  format!("{label}?")
}

/// A pending confirmation of one of several things, `K`: the first
/// request arms it, a second one for the same thing before the deadline
/// confirms it, and the deadline disarms it.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirmation<K> {
  timeout: Duration,
  armed: Option<(K, Instant)>,
}

impl<K: PartialEq + Clone> Confirmation<K> {
  /// A confirmation that waits `timeout`.
  pub fn new(timeout: Duration) -> Self {
    Self {
      timeout,
      armed: None,
    }
  }

  /// What waits for its confirmation.
  pub fn armed(&self) -> Option<&K> {
    self.armed.as_ref().map(|(key, _)| key)
  }

  /// When the armed confirmation lapses.
  pub fn deadline(&self) -> Option<Instant> {
    self.armed.as_ref().map(|(_, deadline)| *deadline)
  }

  /// Asks for `key` at `now`: true when `key` was armed and its deadline
  /// has not passed, which uses the confirmation up; else arms `key`, in
  /// place of anything armed before, and returns false.
  pub fn request(&mut self, key: K, now: Instant) -> bool {
    if self
      .armed
      .as_ref()
      .is_some_and(|(armed, deadline)| *armed == key && now < *deadline)
    {
      self.armed = None;
      return true;
    }
    self.armed = Some((key, now + self.timeout));
    false
  }

  /// Disarms a confirmation whose deadline passed at `now`; returns
  /// whether it did.
  pub fn expire(&mut self, now: Instant) -> bool {
    if self.deadline().is_some_and(|deadline| now >= deadline) {
      self.armed = None;
      return true;
    }
    false
  }

  /// Disarms it; returns whether anything was armed.
  pub fn clear(&mut self) -> bool {
    self.armed.take().is_some()
  }
}

/// How long a destructive action waits for its confirmation.
pub fn confirm_timeout(config: &PowerConfig) -> Duration {
  Duration::from_secs_f64(config.confirm_seconds)
}

/// One of the menu's buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerButton {
  /// What it does.
  pub action: PowerAction,
  /// Its label.
  pub label: String,
}

/// What the caller must do after an event of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEffect {
  /// Nothing changed.
  None,
  /// Draw a new frame.
  Redraw,
  /// Run this action and exit.
  Run(PowerAction),
  /// Exit without running anything.
  Close,
}

/// The power menu's state.
#[derive(Clone, Debug)]
pub struct PowerMenu {
  /// The buttons, in order.
  pub buttons: Vec<PowerButton>,
  /// The focused button.
  pub selected: usize,
  /// What the pointer is over.
  pub hover: Target,
  /// The destructive action waiting for its confirmation.
  pub confirmation: Confirmation<PowerAction>,
  /// A message instead of the hint line, such as a failed action.
  pub status: String,
  press: Option<Target>,
}

impl PowerMenu {
  /// The menu of the actions `config` shows.
  pub fn new(config: &PowerConfig) -> Self {
    Self {
      buttons: config
        .shown()
        .into_iter()
        .map(|action| PowerButton {
          action,
          label: config.label(action),
        })
        .collect(),
      selected: 0,
      hover: Target::Panel,
      confirmation: Confirmation::new(confirm_timeout(config)),
      status: String::new(),
      press: None,
    }
  }

  /// Whether button `index` waits for its confirmation.
  pub fn is_armed(&self, index: usize) -> bool {
    self
      .buttons
      .get(index)
      .is_some_and(|button| self.confirmation.armed() == Some(&button.action))
  }

  /// The text button `index` shows: its label, or its question while it
  /// waits for its confirmation.
  pub fn label(&self, index: usize) -> String {
    let label = &self.buttons[index].label;
    if self.is_armed(index) {
      question(label)
    } else {
      label.clone()
    }
  }

  /// The hint line: the status, the confirmation asked for, or the keys.
  pub fn hint(&self) -> String {
    if !self.status.is_empty() {
      return self.status.clone();
    }
    match self
      .buttons
      .iter()
      .find(|button| self.confirmation.armed() == Some(&button.action))
    {
      Some(button) => format!(
        "Press Enter or click again to {} · Esc cancels",
        button.label.to_lowercase()
      ),
      None => "← → choose · Enter · Esc closes".to_owned(),
    }
  }

  /// Activates button `index` at `now`: runs it, or arms a destructive
  /// one that is not armed yet.
  fn activate(&mut self, index: usize, now: Instant) -> PowerEffect {
    let Some(button) = self.buttons.get(index) else {
      return PowerEffect::None;
    };
    let action = button.action;
    self.selected = index;
    self.status.clear();
    if action.destructive() && !self.confirmation.request(action, now) {
      return PowerEffect::Redraw;
    }
    self.confirmation.clear();
    PowerEffect::Run(action)
  }

  /// Moves the focus by `delta`, wrapping; another button disarms.
  fn step(&mut self, delta: isize) -> PowerEffect {
    let count = self.buttons.len() as isize;
    if count == 0 {
      return PowerEffect::None;
    }
    let next = (self.selected as isize + delta).rem_euclid(count) as usize;
    self.focus(next)
  }

  fn focus(&mut self, index: usize) -> PowerEffect {
    if index == self.selected {
      return PowerEffect::None;
    }
    self.selected = index;
    self.confirmation.clear();
    PowerEffect::Redraw
  }

  /// Handles a key at `now`.
  pub fn key(
    &mut self,
    key: &Key,
    modifiers: Modifiers,
    now: Instant,
  ) -> PowerEffect {
    match key {
      Key::Escape => {
        if self.confirmation.clear() {
          PowerEffect::Redraw
        } else {
          PowerEffect::Close
        }
      }
      Key::Enter => self.activate(self.selected, now),
      Key::Left | Key::Up => self.step(-1),
      Key::Right | Key::Down => self.step(1),
      Key::Tab => self.step(if modifiers.shift { -1 } else { 1 }),
      Key::Home => self.focus(0),
      Key::End => self.focus(self.buttons.len().saturating_sub(1)),
      Key::Text(text) if !modifiers.ctrl && !modifiers.alt => {
        let mut characters = text.chars();
        let (Some(character), None) = (characters.next(), characters.next())
        else {
          return PowerEffect::None;
        };
        let character = character.to_lowercase().next().unwrap_or(character);
        match self
          .buttons
          .iter()
          .position(|button| letter(button.action) == character)
        {
          Some(index) => self.activate(index, now),
          None => PowerEffect::None,
        }
      }
      _ => PowerEffect::None,
    }
  }

  /// The pointer moved over `target`; a button it enters takes the focus
  /// without disarming the one that waits.
  pub fn pointer_motion(&mut self, target: Target) -> PowerEffect {
    if self.hover == target {
      return PowerEffect::None;
    }
    self.hover = target;
    if let Target::Row(index) = target
      && index < self.buttons.len()
    {
      self.selected = index;
    }
    PowerEffect::Redraw
  }

  /// A button went down (`pressed`) or up over `target` at `now`: a click
  /// on a button activates it, one outside the panel closes the menu.
  pub fn pointer_button(
    &mut self,
    button: Button,
    pressed: bool,
    target: Target,
    now: Instant,
  ) -> PowerEffect {
    if button != Button::Left {
      return PowerEffect::None;
    }
    if pressed {
      self.press = Some(target);
      return PowerEffect::None;
    }
    if self.press.take() != Some(target) {
      return PowerEffect::None;
    }
    match target {
      Target::Backdrop => PowerEffect::Close,
      Target::Row(index) => self.activate(index, now),
      _ => PowerEffect::None,
    }
  }

  /// Turns an armed button back once its time is up at `now`; returns
  /// whether that needs a frame.
  pub fn expire(&mut self, now: Instant) -> bool {
    self.confirmation.expire(now)
  }
}

/// The launcher's entries of the actions `config` shows, in the Session
/// category, with the built-in icons.
pub fn entries(config: &PowerConfig) -> Vec<Entry> {
  config
    .shown()
    .into_iter()
    .map(|action| {
      let (comment, keywords): (&str, &[&str]) = match action {
        PowerAction::Lock => ("Lock the screen", &["lock", "screen"]),
        PowerAction::Logout => (
          "End the session",
          &["log out", "logout", "sign out", "exit"],
        ),
        PowerAction::Suspend => {
          ("Suspend to memory", &["sleep", "suspend", "standby"])
        }
        PowerAction::Restart => ("Restart the computer", &["reboot"]),
        PowerAction::Shutdown => {
          ("Power off the computer", &["power off", "poweroff", "halt"])
        }
      };
      Entry {
        id: entry_id(action),
        kind: EntryKind::Power,
        name: config.label(action),
        generic_name: String::new(),
        comment: comment.to_owned(),
        keywords: keywords.iter().map(|word| (*word).to_owned()).collect(),
        program: String::new(),
        command: String::new(),
        terminal: false,
        category: SESSION.to_owned(),
        icon: icon(action),
        actions: Vec::new(),
      }
    })
    .collect()
}

/// The ID of `action`'s launcher entry, `power:NAME`.
pub fn entry_id(action: PowerAction) -> String {
  format!("{ENTRY_PREFIX}{}", action.as_str())
}

/// The action of a power entry's ID.
pub fn entry_action(id: &str) -> Option<PowerAction> {
  id.strip_prefix(ENTRY_PREFIX)?.parse().ok()
}

/// The compositor at the other end of the Wayland connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compositor {
  /// Its process ID.
  pub pid: i32,
  /// Its command name (`/proc/PID/comm`).
  pub comm: String,
  /// Whether it runs nested in another compositor: its own environment
  /// names a Wayland display.
  pub nested: bool,
}

impl Compositor {
  /// Whether it is Shingle.
  pub fn is_shingle(&self) -> bool {
    self.comm == "shingle" || self.comm.starts_with("shingle-")
  }
}

/// What the actions run with, from the environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment {
  /// The lock program: `$SHINGLE_LOCK`, else the config's `lock.command`.
  pub lock_command: String,
  /// `$WAYFIRE_SOCKET`.
  pub ipc: Option<PathBuf>,
  /// `$XDG_SESSION_ID`.
  pub session_id: Option<String>,
  /// The actions' own commands are printed, not run ([`DRY_RUN`]).
  pub dry_run: bool,
}

impl Environment {
  /// The environment looked up through `var`, locking with `lock` unless
  /// `$SHINGLE_LOCK` is set.
  pub fn from_env(var: impl Fn(&str) -> Option<OsString>, lock: &str) -> Self {
    let text = |name: &str| {
      var(name)
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.trim().is_empty())
    };
    Self {
      lock_command: text("SHINGLE_LOCK").unwrap_or_else(|| lock.to_owned()),
      ipc: text("WAYFIRE_SOCKET").map(PathBuf::from),
      session_id: text("XDG_SESSION_ID"),
      dry_run: text(DRY_RUN).as_deref() == Some("1"),
    }
  }
}

/// What the actions use of the system, so that tests can fake it.
pub trait System {
  /// Runs `line` with `/bin/sh -c` without waiting for it.
  fn spawn(&mut self, line: &str) -> Result<(), String>;
  /// Sends one IPC request without data on `socket` and returns the
  /// reply.
  fn ipc(&mut self, socket: &Path, method: &str) -> Result<Value, String>;
  /// The compositor the launcher is connected to, if it can be told.
  fn compositor(&mut self) -> Option<Compositor>;
  /// Sends SIGTERM to the process `pid`.
  fn terminate(&mut self, pid: i32) -> Result<(), String>;
}

/// What an action did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ran {
  /// Ran this command line.
  Command(String),
  /// Would have run this command line ([`DRY_RUN`]).
  DryRun(String),
  /// Called this IPC method.
  Ipc(String),
  /// Sent SIGTERM to the compositor with this process ID.
  Terminated(i32),
}

/// Runs `action` as `config` and `environment` say through `system`.
///
/// An override in `config` runs as written. Otherwise lock runs the lock
/// command; log out calls Shingle's `shingle/quit` when the IPC lists
/// it, else ends a Shingle it is connected to with SIGTERM (both save the
/// session), else runs `loginctl terminate-session` for a compositor
/// that is not nested; suspend, restart and shut down run `systemctl
/// suspend`, `reboot` and `poweroff`, which logind allows the active
/// local session.
pub fn execute(
  action: PowerAction,
  config: &PowerConfig,
  environment: &Environment,
  system: &mut dyn System,
) -> Result<Ran, String> {
  let configured = config.action(action).command.trim();
  if !configured.is_empty() {
    system.spawn(configured)?;
    return Ok(Ran::Command(configured.to_owned()));
  }
  let run = |system: &mut dyn System, line: String| {
    if environment.dry_run {
      println!("shingle-launcher: {DRY_RUN}: would run {line}");
      return Ok(Ran::DryRun(line));
    }
    system.spawn(&line).map(|()| Ran::Command(line))
  };
  match action {
    PowerAction::Lock => {
      let lock = environment.lock_command.trim();
      if lock.is_empty() {
        return Err("no lock command".to_owned());
      }
      run(system, lock.to_owned())
    }
    PowerAction::Logout => log_out(environment, system, run),
    PowerAction::Suspend => run(system, "systemctl suspend".to_owned()),
    PowerAction::Restart => run(system, "systemctl reboot".to_owned()),
    PowerAction::Shutdown => run(system, "systemctl poweroff".to_owned()),
  }
}

/// Log out's own way: Shingle's IPC, SIGTERM to Shingle, or logind.
fn log_out(
  environment: &Environment,
  system: &mut dyn System,
  run: impl Fn(&mut dyn System, String) -> Result<Ran, String>,
) -> Result<Ran, String> {
  if let Some(socket) = &environment.ipc
    && let Ok(methods) = system.ipc(socket, "list-methods")
    && methods["methods"]
      .as_array()
      .is_some_and(|methods| methods.iter().any(|method| method == QUIT_METHOD))
  {
    if environment.dry_run {
      println!("shingle-launcher: {DRY_RUN}: would call {QUIT_METHOD}");
      return Ok(Ran::DryRun(QUIT_METHOD.to_owned()));
    }
    let reply = system.ipc(socket, QUIT_METHOD)?;
    if reply["result"] != "ok" {
      return Err(format!("{QUIT_METHOD}: {reply}"));
    }
    return Ok(Ran::Ipc(QUIT_METHOD.to_owned()));
  }
  let compositor = system.compositor();
  if let Some(compositor) = &compositor
    && compositor.is_shingle()
  {
    if environment.dry_run {
      println!(
        "shingle-launcher: {DRY_RUN}: would end Shingle ({})",
        compositor.pid
      );
      return Ok(Ran::DryRun(format!("SIGTERM {}", compositor.pid)));
    }
    system.terminate(compositor.pid)?;
    return Ok(Ran::Terminated(compositor.pid));
  }
  // A nested compositor's session is its host's; ending it would end
  // the host's too.
  if compositor
    .as_ref()
    .is_some_and(|compositor| compositor.nested)
  {
    return Err(
      "the compositor runs nested; log out of the one it runs in".to_owned(),
    );
  }
  match &environment.session_id {
    Some(id) => run(
      system,
      format!("loginctl terminate-session {}", shell_quote(id)),
    ),
    None => Err(
      "cannot log out: no Shingle IPC and XDG_SESSION_ID is not set".to_owned(),
    ),
  }
}

/// The system itself: `/bin/sh` through the launcher's client
/// environment, Wayfire IPC on Unix sockets, the Wayland socket's peer
/// for the compositor and `kill` for SIGTERM.
pub struct RealSystem {
  /// The Wayland connection's socket, whose peer is the compositor.
  pub wayland: Option<std::os::fd::OwnedFd>,
  /// The command spawned last, until the caller takes it to watch it.
  pub watch: Option<watch::Watch>,
}

impl RealSystem {
  /// The command spawned last, to watch for [`watch::WINDOW`].
  pub fn take_watch(&mut self) -> Option<watch::Watch> {
    self.watch.take()
  }
}

impl System for RealSystem {
  fn spawn(&mut self, line: &str) -> Result<(), String> {
    let environment =
      crate::launch::client_environment(|name| std::env::var_os(name));
    let spawned = watch::Watch::spawn(line, &environment, Instant::now())
      .map_err(|error| format!("cannot run {line}: {error}"))?;
    self.watch = Some(spawned);
    Ok(())
  }

  fn ipc(&mut self, socket: &Path, method: &str) -> Result<Value, String> {
    ipc_request(socket, method)
  }

  fn compositor(&mut self) -> Option<Compositor> {
    let socket = self.wayland.as_ref()?;
    let credentials = rustix::net::sockopt::socket_peercred(socket).ok()?;
    let pid = credentials.pid.as_raw_nonzero().get();
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    Some(Compositor {
      pid,
      comm: comm.trim().to_owned(),
      nested: nested(&environ),
    })
  }

  fn terminate(&mut self, pid: i32) -> Result<(), String> {
    let pid = rustix::process::Pid::from_raw(pid).ok_or("no process")?;
    rustix::process::kill_process(pid, rustix::process::Signal::TERM)
      .map_err(|error| format!("cannot end the compositor: {error}"))
  }
}

/// Whether a process environment (`/proc/PID/environ`, NUL-separated)
/// names a Wayland display or socket: the process is a Wayland client.
pub fn nested(environ: &[u8]) -> bool {
  environ.split(|byte| *byte == 0).any(|variable| {
    ["WAYLAND_DISPLAY=", "WAYLAND_SOCKET="].iter().any(|name| {
      variable.starts_with(name.as_bytes()) && variable.len() > name.len()
    })
  })
}

/// One Wayfire IPC request without data on `socket`: a 32-bit length in
/// the machine's byte order, then JSON, as Wayfire and Shingle read it.
pub fn ipc_request(socket: &Path, method: &str) -> Result<Value, String> {
  use std::io::{Read, Write};
  let mut stream = std::os::unix::net::UnixStream::connect(socket)
    .map_err(|error| format!("IPC {}: {error}", socket.display()))?;
  let timeout = Some(Duration::from_secs(2));
  let _ = stream.set_read_timeout(timeout);
  let _ = stream.set_write_timeout(timeout);
  let body = serde_json::json!({"method": method, "data": {}}).to_string();
  let mut message = (body.len() as u32).to_ne_bytes().to_vec();
  message.extend_from_slice(body.as_bytes());
  stream
    .write_all(&message)
    .map_err(|error| format!("IPC: {error}"))?;
  let mut length = [0; 4];
  stream
    .read_exact(&mut length)
    .map_err(|error| format!("IPC: {error}"))?;
  let mut reply = vec![0; u32::from_ne_bytes(length) as usize];
  stream
    .read_exact(&mut reply)
    .map_err(|error| format!("IPC: {error}"))?;
  serde_json::from_slice(&reply).map_err(|error| format!("IPC: {error}"))
}

#[cfg(test)]
mod tests;
pub mod watch;
