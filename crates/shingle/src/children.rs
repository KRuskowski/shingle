//! Child processes the compositor reaps: commands IPC started, the
//! Xwayland startup script and the frontend's session clients
//! ([`crate::Compositor::adopt_child`]).
//!
//! Each child gets a pidfd in the event loop, which becomes readable when
//! it exits, so that it is reaped in that turn rather than on a timer
//! (docs/design/native-backend.md, "Sleeping when idle"). Without a
//! pidfd (an old kernel) a child is still reaped on any later turn.
//!
//! A command a binding started ([`crate::Compositor::adopt_command`]) has
//! its standard error on a pipe the loop reads: it goes on to Shingle's
//! own standard error unless the configuration discards command output,
//! and its last lines are kept, so that a command that fails is logged
//! with its exit status and why ([`failure_report`]). A lock command that
//! failed on the workstation left nothing in the log before.

use std::{
  cell::RefCell,
  collections::VecDeque,
  io::Write,
  os::fd::{AsFd, OwnedFd},
  process::{Child, ExitStatus},
  rc::Rc,
  time::{Duration, Instant},
};

use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};

use crate::state::CompositorState;

/// How many of a command's last lines of standard error a failure logs.
pub(crate) const TAIL_LINES: usize = 5;
/// The longest line kept, in bytes; the rest of it is dropped.
const LINE_BYTES: usize = 512;

/// The last lines a command wrote to standard error.
#[derive(Debug, Default)]
pub(crate) struct StderrTail {
  lines: VecDeque<String>,
  partial: Vec<u8>,
}

impl StderrTail {
  /// Takes `bytes` the command wrote.
  pub(crate) fn push(&mut self, bytes: &[u8]) {
    for &byte in bytes {
      if byte == b'\n' {
        let line = String::from_utf8_lossy(&self.partial).into_owned();
        self.partial.clear();
        self.lines.push_back(line);
        if self.lines.len() > TAIL_LINES {
          self.lines.pop_front();
        }
      } else if self.partial.len() < LINE_BYTES {
        self.partial.push(byte);
      }
    }
  }

  /// The last [`TAIL_LINES`] lines, an unfinished last line included,
  /// without empty ones.
  pub(crate) fn lines(&self) -> Vec<String> {
    let mut lines = self.lines.iter().cloned().collect::<Vec<_>>();
    if !self.partial.is_empty() {
      lines.push(String::from_utf8_lossy(&self.partial).into_owned());
    }
    lines.retain(|line| !line.trim().is_empty());
    let skip = lines.len().saturating_sub(TAIL_LINES);
    lines.split_off(skip)
  }
}

/// A command line a binding ran, and its standard error.
struct BindingCommand {
  line: String,
  started: Instant,
  tail: Rc<RefCell<StderrTail>>,
  /// The pipe, for what is left in it when the command exits; the loop's
  /// source reads it through a duplicate.
  stderr: Option<OwnedFd>,
  forward: bool,
}

/// A child and whether its pidfd is in the event loop.
struct Running {
  child: Child,
  watched: bool,
  command: Option<BindingCommand>,
}

/// The lines that log a command that exited with `status` after
/// `elapsed`, having written `tail` to standard error last; none when it
/// succeeded.
pub(crate) fn failure_report(
  line: &str,
  status: ExitStatus,
  elapsed: Duration,
  tail: &[String],
) -> Vec<String> {
  use std::os::unix::process::ExitStatusExt;
  if status.success() {
    return Vec::new();
  }
  let how = match (status.code(), status.signal()) {
    (Some(code), _) => format!("exited with status {code}"),
    (None, Some(signal)) => format!("was killed by signal {signal}"),
    (None, None) => format!("ended with {status}"),
  };
  let seconds = elapsed.as_secs_f64();
  let mut report = vec![if tail.is_empty() {
    format!(
      "shingle: command `{line}` {how} after {seconds:.1} s, writing \
       nothing to standard error"
    )
  } else {
    format!(
      "shingle: command `{line}` {how} after {seconds:.1} s; its last \
       lines of standard error:"
    )
  }];
  report.extend(tail.iter().map(|text| format!("shingle:   | {text}")));
  report
}

/// Reads what `fd` holds now into `tail`, passing it on to Shingle's
/// standard error when `forward`; returns false once the pipe closed or
/// failed.
fn drain(fd: impl AsFd, tail: &RefCell<StderrTail>, forward: bool) -> bool {
  let mut buffer = [0_u8; 4096];
  loop {
    match rustix::io::read(&fd, &mut buffer) {
      Ok(0) => return false,
      Ok(count) => {
        tail.borrow_mut().push(&buffer[..count]);
        if forward {
          let _ = std::io::stderr().write_all(&buffer[..count]);
        }
      }
      Err(rustix::io::Errno::INTR) => {}
      Err(rustix::io::Errno::AGAIN) => return true,
      Err(_) => return false,
    }
  }
}

/// The children not reaped yet.
#[derive(Default)]
pub(crate) struct Children {
  running: Vec<Running>,
}

impl Children {
  /// Adds `child`; the end of the turn watches it.
  pub(crate) fn push(&mut self, child: Child) {
    self.running.push(Running {
      child,
      watched: false,
      command: None,
    });
  }

  /// Adds `child`, which runs the command `line` from a binding, and
  /// reads its standard error, `Child::stderr` when it has one, in the
  /// loop of `handle`; `forward` passes what it reads on to Shingle's.
  pub(crate) fn push_command(
    &mut self,
    mut child: Child,
    line: &str,
    forward: bool,
    handle: &LoopHandle<'static, CompositorState>,
  ) {
    let tail = Rc::new(RefCell::new(StderrTail::default()));
    let stderr = child.stderr.take().map(OwnedFd::from).and_then(|fd| {
      rustix::io::ioctl_fionbio(&fd, true).ok()?;
      let watched = rustix::io::dup(&fd).ok()?;
      let reader = tail.clone();
      handle
        .insert_source(
          Generic::new(watched, Interest::READ, Mode::Level),
          move |_, fd, _| {
            Ok(if drain(fd.as_fd(), &reader, forward) {
              PostAction::Continue
            } else {
              PostAction::Remove
            })
          },
        )
        .ok()?;
      Some(fd)
    });
    self.running.push(Running {
      child,
      watched: false,
      command: Some(BindingCommand {
        line: line.to_owned(),
        started: Instant::now(),
        tail,
        stderr,
        forward,
      }),
    });
  }

  /// How many children were not reaped yet.
  pub(crate) fn len(&self) -> usize {
    self.running.len()
  }

  /// The most recently added child, taken out, for tests.
  #[cfg(test)]
  pub(crate) fn pop(&mut self) -> Option<Child> {
    self.running.pop().map(|running| running.child)
  }

  /// Reaps every child that exited, and logs each command of a binding
  /// that failed ([`failure_report`]); returns the lines logged.
  pub(crate) fn reap(&mut self) -> Vec<String> {
    let mut logged = Vec::new();
    self.running.retain_mut(|running| {
      let status = match running.child.try_wait() {
        Ok(None) => return true,
        Ok(Some(status)) => status,
        Err(_) => return false,
      };
      if let Some(command) = &running.command {
        if let Some(fd) = &command.stderr {
          drain(fd, &command.tail, command.forward);
        }
        let lines = command.tail.borrow().lines();
        logged.extend(failure_report(
          &command.line,
          status,
          command.started.elapsed(),
          &lines,
        ));
      }
      false
    });
    for line in &logged {
      crate::report!("{line}");
    }
    logged
  }

  /// Puts a pidfd of each child not watched yet into the loop of
  /// `handle`. Its source removes itself once the child exited, and the
  /// turn it wakes reaps the child.
  pub(crate) fn watch(
    &mut self,
    handle: &LoopHandle<'static, CompositorState>,
  ) {
    for running in self.running.iter_mut().filter(|running| !running.watched) {
      running.watched = true;
      let Some(pidfd) = pidfd(&running.child) else {
        continue;
      };
      let _ = handle.insert_source(
        Generic::new(pidfd, Interest::READ, Mode::Level),
        |_, _, _| Ok(PostAction::Remove),
      );
    }
  }
}

/// A pidfd of `child`, or `None` when the kernel has none.
fn pidfd(child: &Child) -> Option<OwnedFd> {
  use rustix::process::{Pid, PidfdFlags, pidfd_open};
  let pid = Pid::from_raw(i32::try_from(child.id()).ok()?)?;
  pidfd_open(pid, PidfdFlags::empty()).ok()
}

#[cfg(test)]
mod tests {
  use std::{
    os::fd::AsFd,
    process::{Command, Stdio},
  };

  use super::*;

  fn spawn(script: &str) -> Child {
    Command::new("sh")
      .args(["-c", script])
      .stdin(Stdio::null())
      .spawn()
      .expect("sh starts")
  }

  #[test]
  fn an_exited_child_wakes_the_loop_and_is_reaped() {
    let event_loop = calloop::EventLoop::<CompositorState>::try_new().unwrap();
    let mut children = Children::default();
    children.push(spawn("exit 0"));
    children.watch(&event_loop.handle());
    let fd = event_loop.as_fd();
    let started = Instant::now();
    let readable = {
      use rustix::event::{PollFd, PollFlags, Timespec, poll};
      let mut fds = [PollFd::new(&fd, PollFlags::IN)];
      let timeout = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
      };
      poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0
    };
    assert!(readable, "the pidfd woke the loop");
    assert!(started.elapsed() < Duration::from_secs(5));
    let deadline = Instant::now() + Duration::from_secs(5);
    while children.len() > 0 && Instant::now() < deadline {
      children.reap();
    }
    assert_eq!(children.len(), 0);
  }

  /// Reaps `children` until something exited, within five seconds;
  /// returns what was logged.
  fn reap_until_gone(children: &mut Children) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
      let logged = children.reap();
      if children.len() == 0 || Instant::now() > deadline {
        return logged;
      }
      std::thread::sleep(Duration::from_millis(5));
    }
  }

  #[test]
  fn a_failed_command_is_logged_with_its_last_lines_of_stderr() {
    let event_loop = calloop::EventLoop::<CompositorState>::try_new().unwrap();
    let mut children = Children::default();
    let script = "for n in 1 2 3 4 5 6 7; do echo line $n >&2; done; \
                  printf 'no newline' >&2; exit 3";
    let child = Command::new("sh")
      .args(["-c", script])
      .stdin(Stdio::null())
      .stderr(Stdio::piped())
      .spawn()
      .expect("sh starts");
    children.push_command(child, "failing-lock", false, &event_loop.handle());
    let logged = reap_until_gone(&mut children);
    assert_eq!(logged.len(), 1 + TAIL_LINES);
    assert!(
      logged[0].starts_with(
        "shingle: command `failing-lock` exited with status 3 after "
      ),
      "{logged:?}"
    );
    assert_eq!(
      logged[1..],
      [
        "shingle:   | line 4",
        "shingle:   | line 5",
        "shingle:   | line 6",
        "shingle:   | line 7",
        "shingle:   | no newline",
      ]
    );
  }

  #[test]
  fn a_command_that_succeeds_is_not_logged() {
    let event_loop = calloop::EventLoop::<CompositorState>::try_new().unwrap();
    let mut children = Children::default();
    let child = Command::new("sh")
      .args(["-c", "echo chatty >&2"])
      .stdin(Stdio::null())
      .stderr(Stdio::piped())
      .spawn()
      .expect("sh starts");
    children.push_command(child, "chatty", false, &event_loop.handle());
    assert_eq!(reap_until_gone(&mut children), Vec::<String>::new());
    assert_eq!(children.len(), 0);
  }

  #[test]
  fn failures_are_reported_by_status_or_signal() {
    use std::os::unix::process::ExitStatusExt;
    let second = Duration::from_millis(1500);
    assert_eq!(
      failure_report("ok", ExitStatus::from_raw(0), second, &[]),
      Vec::<String>::new()
    );
    assert_eq!(
      failure_report("quiet", ExitStatus::from_raw(1 << 8), second, &[]),
      [
        "shingle: command `quiet` exited with status 1 after 1.5 s, writing \
        nothing to standard error"
      ]
    );
    assert_eq!(
      failure_report(
        "killed",
        ExitStatus::from_raw(9),
        second,
        &["oops".into()]
      ),
      [
        "shingle: command `killed` was killed by signal 9 after 1.5 s; its \
         last lines of standard error:",
        "shingle:   | oops",
      ]
    );
  }

  #[test]
  fn the_tail_keeps_the_last_lines_and_cuts_long_ones() {
    let mut tail = StderrTail::default();
    tail.push(b"one\n\ntwo\nthr");
    tail.push(b"ee\n");
    assert_eq!(tail.lines(), ["one", "two", "three"]);
    tail.push(&[b'x'; 2000]);
    assert_eq!(tail.lines().last().map(String::len), Some(LINE_BYTES));
  }

  #[test]
  fn a_running_child_is_kept() {
    let mut children = Children::default();
    children.push(spawn("sleep 0.2"));
    children.reap();
    assert_eq!(children.len(), 1);
    let mut child = children.pop().unwrap();
    child.wait().expect("the child ends");
  }
}
