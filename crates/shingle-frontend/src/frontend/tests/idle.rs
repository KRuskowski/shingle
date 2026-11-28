//! Sleeping when idle (docs/design/native-backend.md): an idle frontend
//! asks for no wake-up, and each source of timed work gives the loop its
//! deadline, so that a host sleeping until [`Frontend::next_deadline`]
//! does that work on time.

use std::os::fd::{AsFd, BorrowedFd};

use super::*;

/// Whether `fd` becomes readable within `timeout`.
fn readable(fd: BorrowedFd<'_>, timeout: Duration) -> bool {
  use rustix::event::{PollFd, PollFlags, Timespec, poll};
  let mut fds = [PollFd::new(&fd, PollFlags::IN)];
  let timeout = Timespec {
    tv_sec: timeout.as_secs() as _,
    tv_nsec: timeout.subsec_nanos().into(),
  };
  poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0
}

#[test]
fn an_idle_frontend_asks_for_no_wake_up() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.window("idle");
  for _ in 0..3 {
    fixture.process();
  }
  assert_eq!(fixture.frontend.next_deadline(), None);
  assert_eq!(fixture.frontend.compositor().next_deadline(), None);
}

#[test]
fn work_left_for_the_next_turn_wakes_the_loop_at_once() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.process();
  // Events after this turn drained them, as from a frame drawn after it.
  fixture
    .frontend
    .compositor_mut()
    .switch_workspace(1)
    .expect("the workspace exists");
  let due = fixture.frontend.next_deadline().expect("a wake-up");
  assert!(due <= Instant::now());
  fixture.process();
  assert_eq!(fixture.frontend.next_deadline(), None);
  // The quit binding pressed from an event the turn handled.
  fixture.frontend.quit = true;
  let due = fixture.frontend.next_deadline().expect("a wake-up");
  assert!(due <= Instant::now());
}

#[test]
fn a_held_edge_drag_wakes_the_loop_when_the_workspace_switches() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.process();
  let delay = Duration::from_millis(200);
  let started = Instant::now();
  fixture.frontend.workspace_switch_after = Some(delay);
  fixture.frontend.workspace_switch_started = Some((1, 0, started));
  assert_eq!(fixture.frontend.next_deadline(), Some(started + delay));
  fixture.frontend.workspace_switch_after = None;
  assert_eq!(fixture.frontend.next_deadline(), None);
}

// The config file's inotify descriptor wakes the loop, and a host that
// sleeps until each deadline reloads the file once it settled.
#[test]
fn a_config_change_wakes_the_loop_and_reloads_on_its_deadline() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  assert!(fixture.frontend.config_watched, "inotify watches the file");
  fixture.frontend.auto_reload_config = true;
  let delay = Duration::from_millis(50);
  fixture.frontend.config_reload_delay = delay;
  fixture.process();
  let path = fixture.base.with_extension("yaml");
  std::fs::write(&path, "{}\n").expect("the config is written");
  let written = Instant::now();
  assert!(
    readable(
      fixture.frontend.compositor().as_fd(),
      Duration::from_secs(1)
    ),
    "the write woke the loop"
  );
  let mut reloaded = false;
  for _ in 0..50 {
    fixture.process();
    if fixture.frontend.take_reloaded_config().is_some() {
      reloaded = true;
      break;
    }
    let due = fixture.frontend.next_deadline().expect("the reload is due");
    thread::sleep(due.saturating_duration_since(Instant::now()));
  }
  let _ = std::fs::remove_file(&path);
  assert!(reloaded, "the change was reloaded");
  let took = written.elapsed();
  assert!(took >= delay, "the reload waited out the delay: {took:?}");
  assert!(took < Duration::from_secs(1), "and no longer: {took:?}");
}
