//! Child processes the compositor reaps: commands IPC started, the
//! Xwayland startup script and the frontend's session clients
//! ([`crate::Compositor::adopt_child`]).
//!
//! Each child gets a pidfd in the event loop, which becomes readable when
//! it exits, so that it is reaped in that turn rather than on a timer
//! (docs/design/native-backend.md, "Sleeping when idle"). Without a
//! pidfd (an old kernel) a child is still reaped on any later turn.

use std::{os::fd::OwnedFd, process::Child};

use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};

use crate::state::CompositorState;

/// A child and whether its pidfd is in the event loop.
struct Running {
  child: Child,
  watched: bool,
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

  /// Reaps every child that exited.
  pub(crate) fn reap(&mut self) {
    self
      .running
      .retain_mut(|running| matches!(running.child.try_wait(), Ok(None)));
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
    time::{Duration, Instant},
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
