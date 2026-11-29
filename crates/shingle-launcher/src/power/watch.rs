//! Watching the command a power action ran for a moment
//! (docs/design/power-menu.md, "A command that fails at once"): a lock
//! command that exits with an error at once, as `shingle-lock` did on the
//! workstation without `session-lock` in `[core] plugins`, is shown in the
//! menu instead of leaving the operator with nothing happening.
//!
//! The command's standard error is a pipe the launcher reads while it
//! watches, passing everything on to its own standard error and keeping
//! the last line. A command still running when the watch ends keeps its
//! pipe: [`Watch::release`] hands it to a `cat` that copies the rest to
//! the launcher's standard error after the launcher has exited, so that a
//! long-running lock client neither loses its output nor gets `EPIPE`.

use std::{
  ffi::OsStr,
  io::{self, Write},
  os::fd::{AsFd, OwnedFd},
  process::{Child, Command, ExitStatus, Stdio},
  time::{Duration, Instant},
};

use shingle_session::ClientEnvironment;

/// How long a command is watched: one that exits unsuccessfully within it
/// failed at once, one that runs longer is left to itself.
pub const WINDOW: Duration = Duration::from_secs(1);
/// How often the watch looks at the command.
pub const POLL: Duration = Duration::from_millis(20);
/// The longest last line kept, in bytes.
const LINE_BYTES: usize = 300;

/// What the watched command did so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
  /// Still running, within the window.
  Running,
  /// Exited successfully, or still ran when the window ended.
  Started,
  /// Exited unsuccessfully within the window, with this message.
  Failed(String),
}

/// A command a power action spawned, watched for [`WINDOW`].
pub struct Watch {
  line: String,
  child: Child,
  stderr: Option<OwnedFd>,
  last_line: String,
  partial: Vec<u8>,
  deadline: Instant,
}

impl Watch {
  /// Runs `line` through `/bin/sh -c` in `environment` with its standard
  /// error on a pipe, watched from `now`.
  pub fn spawn(
    line: &str,
    environment: &ClientEnvironment,
    now: Instant,
  ) -> io::Result<Self> {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(line).stderr(Stdio::piped());
    environment.apply(&mut command);
    let mut child = command.spawn()?;
    let stderr = child.stderr.take().map(OwnedFd::from);
    if let Some(fd) = &stderr {
      rustix::io::ioctl_fionbio(fd, true)?;
    }
    Ok(Self {
      line: line.to_owned(),
      child,
      stderr,
      last_line: String::new(),
      partial: Vec::new(),
      deadline: now + WINDOW,
    })
  }

  /// Reads what the command wrote, passing it on to `out`, and looks at
  /// it at `now`.
  pub fn poll(&mut self, now: Instant, out: &mut dyn Write) -> Outcome {
    self.read(out);
    match self.child.try_wait() {
      Ok(Some(status)) => {
        self.read(out);
        match failure(&self.line, status, &self.last_line()) {
          Some(message) => Outcome::Failed(message),
          None => Outcome::Started,
        }
      }
      Ok(None) if now >= self.deadline => Outcome::Started,
      Ok(None) => Outcome::Running,
      Err(_) => Outcome::Started,
    }
  }

  /// The last non-empty line the command wrote to standard error.
  pub fn last_line(&self) -> String {
    let partial = String::from_utf8_lossy(&self.partial);
    if partial.trim().is_empty() {
      self.last_line.clone()
    } else {
      partial.trim().to_owned()
    }
  }

  fn read(&mut self, out: &mut dyn Write) {
    let mut buffer = [0_u8; 4096];
    loop {
      let Some(fd) = &self.stderr else {
        return;
      };
      match rustix::io::read(fd, &mut buffer) {
        Ok(0) => {
          self.stderr = None;
          return;
        }
        Ok(count) => {
          let _ = out.write_all(&buffer[..count]);
          self.keep(&buffer[..count]);
        }
        Err(rustix::io::Errno::INTR) => {}
        Err(_) => return,
      }
    }
  }

  fn keep(&mut self, bytes: &[u8]) {
    for &byte in bytes {
      if byte == b'\n' {
        let line = String::from_utf8_lossy(&self.partial).trim().to_owned();
        if !line.is_empty() {
          self.last_line = line;
        }
        self.partial.clear();
      } else if self.partial.len() < LINE_BYTES {
        self.partial.push(byte);
      }
    }
  }

  /// Leaves a command that is still running to itself: its standard
  /// error goes on to `cat`, which copies it to the launcher's own until
  /// the command closes it. Without `cat` the pipe is closed, and the
  /// command's next write to it fails.
  pub fn release(mut self) {
    let mut sink = io::stderr();
    self.read(&mut sink);
    let Some(fd) = self.stderr.take() else {
      return;
    };
    let _ = rustix::io::ioctl_fionbio(&fd, false);
    let Ok(stderr) = io::stderr().as_fd().try_clone_to_owned() else {
      return;
    };
    let relay = Command::new("cat")
      .stdin(Stdio::from(fd))
      .stdout(Stdio::from(stderr))
      .stderr(Stdio::null())
      .env_clear()
      .env("PATH", std::env::var_os("PATH").unwrap_or_default())
      .spawn();
    if let Err(error) = relay {
      eprintln!(
        "shingle-launcher: cannot pass on the output of {}: {error}",
        self.line
      );
    }
  }
}

/// The message for `line`, which exited with `status` after writing
/// `last` to standard error last; `None` when it succeeded.
pub fn failure(line: &str, status: ExitStatus, last: &str) -> Option<String> {
  use std::os::unix::process::ExitStatusExt;
  if status.success() {
    return None;
  }
  let how = match (status.code(), status.signal()) {
    (Some(code), _) => format!("exited with status {code}"),
    (None, Some(signal)) => format!("was killed by signal {signal}"),
    (None, None) => format!("ended with {status}"),
  };
  let program = OsStr::new(line.split_whitespace().next().unwrap_or(line));
  let name = std::path::Path::new(program)
    .file_name()
    .map_or_else(|| line.to_owned(), |name| name.to_string_lossy().into());
  Some(if last.is_empty() {
    format!("{name} {how}")
  } else {
    format!("{name} {how}: {last}")
  })
}

#[cfg(test)]
mod tests {
  use std::ffi::OsString;

  use super::*;

  fn environment() -> ClientEnvironment {
    crate::launch::client_environment(|name| -> Option<OsString> {
      (name == "WAYLAND_DISPLAY").then(|| "wayland-9".into())
    })
  }

  /// Polls `watch` from `now` until it is no longer running.
  fn settle(watch: &mut Watch, out: &mut Vec<u8>) -> Outcome {
    let started = Instant::now();
    loop {
      let outcome = watch.poll(Instant::now(), out);
      if outcome != Outcome::Running
        || started.elapsed() > Duration::from_secs(5)
      {
        return outcome;
      }
      std::thread::sleep(Duration::from_millis(5));
    }
  }

  #[test]
  fn a_command_that_fails_at_once_gives_its_status_and_last_line() {
    let script = "echo first >&2; echo \"$WAYLAND_DISPLAY: no lock\" >&2; \
                  exit 3";
    let mut watch =
      Watch::spawn(script, &environment(), Instant::now()).unwrap();
    let mut out = Vec::new();
    assert_eq!(
      settle(&mut watch, &mut out),
      Outcome::Failed("echo exited with status 3: wayland-9: no lock".into())
    );
    assert_eq!(out, b"first\nwayland-9: no lock\n");
  }

  #[test]
  fn a_command_that_runs_on_is_started_once_the_window_ends() {
    let start = Instant::now();
    let mut watch = Watch::spawn(
      "echo up >&2; sleep 0.5; echo late >&2",
      &environment(),
      start,
    )
    .unwrap();
    let mut out = Vec::new();
    assert_eq!(watch.poll(start, &mut out), Outcome::Running);
    assert_eq!(watch.poll(start + WINDOW, &mut out), Outcome::Started);
    watch.release();
  }

  #[test]
  fn a_command_that_succeeds_is_started() {
    let mut watch =
      Watch::spawn("printf done >&2", &environment(), Instant::now()).unwrap();
    let mut out = Vec::new();
    assert_eq!(settle(&mut watch, &mut out), Outcome::Started);
    assert_eq!(watch.last_line(), "done");
  }

  #[test]
  fn failures_name_the_program_and_how_it_ended() {
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(failure("true", ExitStatus::from_raw(0), "x"), None);
    assert_eq!(
      failure("/usr/bin/shingle-lock -f", ExitStatus::from_raw(1 << 8), ""),
      Some("shingle-lock exited with status 1".into())
    );
    assert_eq!(
      failure("swaylock", ExitStatus::from_raw(9), "gone"),
      Some("swaylock was killed by signal 9: gone".into())
    );
  }
}
