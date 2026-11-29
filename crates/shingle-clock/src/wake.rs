//! What wakes the widget besides the compositor: a `timerfd` on the
//! real-time clock armed for the next minute (or second), which also
//! fires when the clock is set, and an inotify watch on the calendar
//! file's directory (also used for the subscriptions file). Between
//! them the widget sleeps in `poll(2)`.

use std::{
  ffi::OsString,
  io,
  mem::MaybeUninit,
  os::fd::{AsFd, BorrowedFd, OwnedFd},
  path::{Path, PathBuf},
  time::{SystemTime, UNIX_EPOCH},
};

use rustix::{
  fs::inotify,
  io::Errno,
  time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec,
    timerfd_create, timerfd_settime,
  },
};

/// The current time in whole epoch seconds, shifted by `offset`.
pub fn shifted_now(offset: i64) -> i64 {
  let now = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |since| since.as_secs() as i64);
  now + offset
}

/// Why the timer woke the widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fired {
  /// Nothing yet: the descriptor was not ready.
  No,
  /// The armed time came.
  Due,
  /// The clock was set, so the armed time means something else now.
  ClockSet,
}

/// A one-shot real-time timer.
pub struct Timer {
  fd: OwnedFd,
  /// Seconds added to the real time for the shown time (`--at`).
  pub offset: i64,
}

impl Timer {
  /// A timer for a clock `offset` seconds from the real time.
  pub fn new(offset: i64) -> io::Result<Self> {
    let fd = timerfd_create(
      TimerfdClockId::Realtime,
      TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    Ok(Self { fd, offset })
  }

  /// Arms the timer for shown epoch second `at`.
  pub fn arm(&self, at: i64) -> io::Result<()> {
    let real = at - self.offset;
    let value = Itimerspec {
      it_interval: Timespec {
        tv_sec: 0,
        tv_nsec: 0,
      },
      it_value: Timespec {
        tv_sec: real.max(1),
        tv_nsec: 0,
      },
    };
    timerfd_settime(
      &self.fd,
      TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
      &value,
    )?;
    Ok(())
  }

  /// Reads the timer after `poll` said it is readable.
  pub fn read(&self) -> Fired {
    let mut count = [0_u8; 8];
    match rustix::io::read(&self.fd, &mut count) {
      Ok(8) => Fired::Due,
      Err(Errno::CANCELED) => Fired::ClockSet,
      _ => Fired::No,
    }
  }

  /// The descriptor to poll.
  pub fn fd(&self) -> BorrowedFd<'_> {
    self.fd.as_fd()
  }
}

/// The default calendar file, `$XDG_DATA_HOME/shingle/calendar.ics`.
pub fn default_calendar_path() -> Option<PathBuf> {
  let data = std::env::var_os("XDG_DATA_HOME")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
    .or_else(|| {
      std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/share"))
    })?;
  Some(data.join("shingle/calendar.ics"))
}

/// An inotify watch on one file's directory, which sees the file
/// written, replaced by a rename (as editors and sync tools save),
/// removed or given another mode (`chmod`).
pub struct FileWatch {
  fd: OwnedFd,
  name: OsString,
}

impl FileWatch {
  /// Watches `path`, creating its directory if it is missing.
  pub fn new(path: &Path) -> io::Result<Self> {
    let directory = path
      .parent()
      .filter(|parent| !parent.as_os_str().is_empty())
      .unwrap_or(Path::new("."));
    let name = path
      .file_name()
      .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no name"))?
      .to_owned();
    std::fs::create_dir_all(directory)?;
    let fd = inotify::init(
      inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK,
    )?;
    inotify::add_watch(
      &fd,
      directory,
      inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::ATTRIB
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::MOVED_FROM
        | inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE,
    )?;
    Ok(Self { fd, name })
  }

  /// Drains the events; whether any was about the file.
  pub fn changed(&self) -> bool {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
    let mut changed = false;
    loop {
      match reader.next() {
        Ok(event) => {
          let ours = event.file_name().is_some_and(|name| {
            name.to_bytes() == self.name.as_encoded_bytes()
          });
          changed |=
            ours || event.events().contains(inotify::ReadFlags::QUEUE_OVERFLOW);
        }
        Err(Errno::INTR) => continue,
        Err(_) => break,
      }
    }
    changed
  }

  /// The descriptor to poll.
  pub fn fd(&self) -> BorrowedFd<'_> {
    self.fd.as_fd()
  }
}

#[cfg(test)]
mod tests {
  use rustix::event::PollFlags;

  use super::*;

  /// Reads `timer` once it is readable, waiting at most a second.
  fn wait(timer: &Timer) -> Fired {
    let mut fds = [rustix::event::PollFd::new(&timer.fd, PollFlags::IN)];
    let timeout = Timespec {
      tv_sec: 1,
      tv_nsec: 0,
    };
    let _ = rustix::event::poll(&mut fds, Some(&timeout));
    timer.read()
  }

  #[test]
  fn a_timer_in_the_past_fires_at_once() {
    let timer = Timer::new(0).unwrap();
    assert_eq!(timer.read(), Fired::No);
    timer.arm(shifted_now(0) - 5).unwrap();
    assert_eq!(wait(&timer), Fired::Due);
    // Armed again, it waits.
    timer.arm(shifted_now(0) + 60).unwrap();
    assert_eq!(timer.read(), Fired::No);
  }

  #[test]
  fn an_offset_moves_the_shown_time() {
    let offset = 86_400 * 3;
    let shown = shifted_now(offset);
    assert!((shown - shifted_now(0) - offset).abs() <= 1);
    let timer = Timer::new(offset).unwrap();
    // A shown time an hour ahead of the shifted now is still ahead.
    timer.arm(shown + 3600).unwrap();
    assert_eq!(timer.read(), Fired::No);
    timer.arm(shown - 1).unwrap();
    assert_eq!(wait(&timer), Fired::Due);
  }

  #[test]
  fn the_watch_sees_writes_renames_and_removals_of_its_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sub/calendar.ics");
    let watch = FileWatch::new(&path).unwrap();
    assert!(!watch.changed());
    std::fs::write(directory.path().join("sub/other"), "x").unwrap();
    assert!(!watch.changed());
    std::fs::write(&path, "BEGIN:VCALENDAR").unwrap();
    assert!(watch.changed());
    assert!(!watch.changed());
    let temporary = directory.path().join("sub/.calendar.tmp");
    std::fs::write(&temporary, "x").unwrap();
    assert!(!watch.changed());
    std::fs::rename(&temporary, &path).unwrap();
    assert!(watch.changed());
    std::fs::set_permissions(
      &path,
      std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    assert!(watch.changed());
    std::fs::remove_file(&path).unwrap();
    assert!(watch.changed());
  }

  #[test]
  fn the_default_calendar_is_in_shingle_data_directory() {
    let path = default_calendar_path().unwrap();
    assert!(path.ends_with("shingle/calendar.ics"));
  }
}
