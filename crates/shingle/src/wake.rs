//! Waking the event loop for the compositor's own deadlines, with no
//! fixed tick (docs/design/native-backend.md, "Sleeping when idle").
//!
//! A backend sleeps on the compositor's event-loop descriptor
//! ([`crate::Compositor`]'s `AsFd`). Client requests, connections, IPC,
//! signals and child processes make it readable through their own
//! descriptors; what the compositor only knows as a time — the idle,
//! lock and DPMS timeouts, `ext-idle-notify` timeouts, the delay before
//! a removed output's global goes, the X drop timeout and X events read
//! ahead by x11rb — is collected by [`next_deadline`], and a one-shot
//! timerfd in the loop, the [`WakeTimer`], is armed for the earliest one
//! at the end of each turn. Nothing due means the timer is disarmed and
//! an idle compositor never wakes on its own.

use std::{
  os::fd::{AsFd, BorrowedFd, OwnedFd},
  time::{Duration, Instant},
};

use crate::state::CompositorState;

/// The one-shot timerfd that wakes the event loop at the compositor's
/// next deadline. It remembers what it was armed for, so that a turn
/// with an unchanged deadline makes no system call.
pub(crate) struct WakeTimer {
  fd: OwnedFd,
  armed: Option<Instant>,
}

impl WakeTimer {
  /// Wraps `fd`, a disarmed one-shot `CLOCK_MONOTONIC` timerfd that is
  /// also registered with the event loop.
  pub(crate) fn new(fd: OwnedFd) -> Self {
    Self { fd, armed: None }
  }

  /// Arms the timer for `deadline` at `now`, or disarms it for `None`.
  pub(crate) fn arm(&mut self, deadline: Option<Instant>, now: Instant) {
    if deadline == self.armed {
      return;
    }
    self.armed = deadline;
    set_timer(self.fd.as_fd(), deadline, now);
  }

  /// Forgets what the timer was armed for, once it fired, so that the
  /// same deadline arms it again if it is still due.
  pub(crate) fn fired(&mut self) {
    self.armed = None;
  }

  /// The deadline the timer is armed for.
  #[cfg(test)]
  pub(crate) fn armed(&self) -> Option<Instant> {
    self.armed
  }
}

/// Sets the one-shot timerfd `timer` to expire at `deadline` (at once if
/// it passed) seen from `now`, or disarms it for `None`.
pub(crate) fn set_timer(
  timer: BorrowedFd<'_>,
  deadline: Option<Instant>,
  now: Instant,
) {
  use rustix::time::{Itimerspec, TimerfdTimerFlags, Timespec};
  let zero = Timespec {
    tv_sec: 0,
    tv_nsec: 0,
  };
  let value = match deadline {
    // A deadline that passed fires at once; zero would disarm.
    Some(deadline) => {
      let wait = deadline
        .saturating_duration_since(now)
        .max(Duration::from_nanos(1));
      Timespec {
        tv_sec: wait.as_secs() as _,
        tv_nsec: wait.subsec_nanos().into(),
      }
    }
    None => zero,
  };
  let _ = rustix::time::timerfd_settime(
    timer,
    TimerfdTimerFlags::empty(),
    &Itimerspec {
      it_interval: zero,
      it_value: value,
    },
  );
}

/// Reads a timerfd's expirations, so that it stops being readable.
pub(crate) fn drain_timer(timer: BorrowedFd<'_>) {
  let mut expirations = [0; 8];
  let _ = rustix::io::read(timer, &mut expirations);
}

/// The earliest time the compositor has work of its own, or `None` when
/// nothing is due until a descriptor wakes the loop. A time already
/// passed means at once. `xwm_buffered` says that the X window manager
/// holds events x11rb read ahead, which no descriptor announces.
pub(crate) fn next_deadline(
  state: &CompositorState,
  xwm_buffered: bool,
) -> Option<Instant> {
  let now = xwm_buffered.then(Instant::now);
  [
    now,
    idle_deadline(state),
    crate::idle_notify::deadline(state).map(|at| state.started + at),
    crate::output::retired_deadline(state),
    // The layout's warnings are due once the host has placed its outputs.
    state.outputs.layout_changed.then(Instant::now),
    crate::plugin_globals::retired_deadline(state),
    crate::data_device::drop_deadline(state),
  ]
  .into_iter()
  .flatten()
  .min()
}

/// When the idle coordinator's next timeout (idle, lock, DPMS or the
/// lock's start) falls due.
fn idle_deadline(state: &CompositorState) -> Option<Instant> {
  state.idle.next_deadline().map(|at| state.started + at)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn readable(fd: BorrowedFd<'_>, timeout: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    let timeout = Timespec {
      tv_sec: timeout.as_secs() as _,
      tv_nsec: timeout.subsec_nanos().into(),
    };
    poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0
  }

  fn timer() -> OwnedFd {
    use rustix::time::{TimerfdClockId, TimerfdFlags, timerfd_create};
    timerfd_create(
      TimerfdClockId::Monotonic,
      TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
    )
    .expect("a timerfd")
  }

  #[test]
  fn the_timer_fires_at_its_deadline_and_not_before() {
    let fd = timer();
    let watched = fd.try_clone().unwrap();
    let mut wake = WakeTimer::new(fd);
    let now = Instant::now();
    wake.arm(Some(now + Duration::from_millis(50)), now);
    assert!(!readable(watched.as_fd(), Duration::from_millis(10)));
    assert!(readable(watched.as_fd(), Duration::from_millis(500)));
    drain_timer(watched.as_fd());
    assert!(!readable(watched.as_fd(), Duration::ZERO));
  }

  #[test]
  fn a_passed_deadline_fires_at_once() {
    let fd = timer();
    let watched = fd.try_clone().unwrap();
    let mut wake = WakeTimer::new(fd);
    let now = Instant::now();
    wake.arm(Some(now - Duration::from_secs(1)), now);
    assert!(readable(watched.as_fd(), Duration::from_millis(100)));
  }

  #[test]
  fn no_deadline_disarms_the_timer() {
    let fd = timer();
    let watched = fd.try_clone().unwrap();
    let mut wake = WakeTimer::new(fd);
    let now = Instant::now();
    wake.arm(Some(now + Duration::from_millis(30)), now);
    wake.arm(None, now);
    assert_eq!(wake.armed(), None);
    assert!(!readable(watched.as_fd(), Duration::from_millis(100)));
  }

  #[test]
  fn a_fired_timer_is_armed_again_for_the_same_deadline() {
    let fd = timer();
    let watched = fd.try_clone().unwrap();
    let mut wake = WakeTimer::new(fd);
    let now = Instant::now();
    let deadline = now + Duration::from_millis(20);
    wake.arm(Some(deadline), now);
    assert!(readable(watched.as_fd(), Duration::from_millis(500)));
    drain_timer(watched.as_fd());
    wake.fired();
    wake.arm(Some(deadline), Instant::now());
    assert!(readable(watched.as_fd(), Duration::from_millis(100)));
  }
}
