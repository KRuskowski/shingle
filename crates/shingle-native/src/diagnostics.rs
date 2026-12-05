//! Diagnostics of the native backend.
//!
//! Messages go to standard error and, once [`open_log`] has run, to
//! `$XDG_STATE_HOME/shingle/native.log`, because standard error cannot be
//! seen once the seat has put the VT into graphics mode. A panic hook
//! writes panics there too.
//!
//! [`open_log`] turns timestamps on ([`shingle::messages::stamp`]): every
//! line, in the log and on standard error, starts with the local time to
//! the millisecond and the seconds since. Steps that block the event
//! loop report how long they took when that was [`SLOW`] or longer
//! ([`timed`], [`slow`]).

use std::{
  ffi::OsString,
  fs::{File, OpenOptions},
  io::{self, Write},
  path::{Path, PathBuf},
  sync::Mutex,
  time::{Duration, Instant},
};

/// How long a blocking step may take before its duration is logged.
pub const SLOW: Duration = Duration::from_millis(100);

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// The native log file: `native.log` under `XDG_STATE_HOME/shingle`, or
/// under `HOME/.local/state/shingle` without it. `env` looks up variables
/// by name; empty values count as unset.
pub fn log_path(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
  let set = |name: &str| env(name).filter(|value| !value.is_empty());
  let state = set("XDG_STATE_HOME").map(PathBuf::from).or_else(|| {
    set("HOME").map(|home| Path::new(&home).join(".local/state"))
  })?;
  Some(state.join("shingle/native.log"))
}

/// Appends to the log at `path` from now on, creating it and its
/// directory, and installs a panic hook that logs panics before the
/// default hook runs.
pub fn open_log(path: &Path) -> io::Result<()> {
  shingle::messages::enable_timestamps();
  if let Some(directory) = path.parent() {
    std::fs::create_dir_all(directory)?;
  }
  let file = OpenOptions::new().create(true).append(true).open(path)?;
  if let Ok(mut log) = LOG.lock() {
    *log = Some(file);
  }
  let default = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    write_file(&shingle::messages::stamp(&format!("shingle: {info}")));
    default(info);
  }));
  Ok(())
}

/// Reports `message` on standard error and in the log, as one line
/// prefixed with `shingle: `.
pub fn log(message: &str) {
  let line = format!("shingle: {message}");
  shingle::report!("{line}");
  write_file(&shingle::messages::stamp(&line));
}

/// The log line for blocking step `what` that took `took`, or `None` if
/// it was quicker than [`SLOW`].
pub fn slow_message(what: &str, took: Duration) -> Option<String> {
  (took >= SLOW).then(|| format!("{what} took {} ms", took.as_millis()))
}

/// Logs that blocking step `what` took `took`, if that was [`SLOW`] or
/// longer.
pub fn slow(what: &str, took: Duration) {
  if let Some(message) = slow_message(what, took) {
    log(&message);
  }
}

/// Runs blocking step `what` and logs its duration if it was [`SLOW`].
pub fn timed<T>(what: impl FnOnce() -> String, step: impl FnOnce() -> T) -> T {
  let start = Instant::now();
  let result = step();
  let took = start.elapsed();
  if took >= SLOW {
    slow(&what(), took);
  }
  result
}

fn write_file(line: &str) {
  if let Ok(mut log) = LOG.lock()
    && let Some(file) = log.as_mut()
  {
    let _ = writeln!(file, "{line}");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_log_lives_in_the_state_directory() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
      move |name: &str| {
        pairs
          .iter()
          .find(|(key, _)| *key == name)
          .map(|(_, value)| OsString::from(value))
      }
    };
    assert_eq!(
      log_path(env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])),
      Some(PathBuf::from("/s/shingle/native.log"))
    );
    assert_eq!(
      log_path(env(&[("XDG_STATE_HOME", ""), ("HOME", "/h")])),
      Some(PathBuf::from("/h/.local/state/shingle/native.log"))
    );
    assert_eq!(log_path(env(&[])), None);
  }

  #[test]
  fn only_slow_steps_are_logged() {
    assert_eq!(
      slow_message("the modeset of DP-1", Duration::from_millis(99)),
      None
    );
    assert_eq!(
      slow_message("the modeset of DP-1", Duration::from_millis(3012)),
      Some("the modeset of DP-1 took 3012 ms".into())
    );
  }

  #[test]
  fn a_timed_step_returns_its_result() {
    let mut named = false;
    let value = timed(
      || {
        named = true;
        "a step".into()
      },
      || 7,
    );
    assert_eq!(value, 7);
    assert!(!named, "a quick step is not even named");
  }
}
