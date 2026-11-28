use std::{
  fs,
  mem::MaybeUninit,
  os::{
    fd::{AsFd, BorrowedFd, OwnedFd},
    unix::fs::MetadataExt,
  },
  path::{Path, PathBuf},
  time::{Duration, Instant, SystemTime},
};

use rustix::{
  fs::inotify::{self, CreateFlags, WatchFlags},
  io::Errno,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileStamp {
  modified: SystemTime,
  length: u64,
  device: u64,
  inode: u64,
  changed_seconds: i64,
  changed_nanoseconds: i64,
}

/// Polls one config file for changes and reports when it has been stable long
/// enough to reload, implementing Wayfire's `auto_reload_config` and
/// `config_reload_delay`.
///
/// A change is any difference in modification time, length, device, inode or
/// ctime, so an editor that saves by renaming a new file over the old one is
/// noticed too, and so is the file appearing or disappearing. The host calls
/// [`ConfigWatcher::poll`] from its loop.
///
/// So that the loop need not poll on a timer, the watcher also has an
/// inotify descriptor ([`ConfigWatcher::notify_fd`]) on the directory that
/// holds the file and, for a symbolic link, the directory of the file it
/// names: it becomes readable when anything in them changes, and the host
/// polls after [`ConfigWatcher::read_notifications`] says so, and again at
/// [`ConfigWatcher::deadline`] for the reload delay. Without inotify (the
/// directory does not exist yet, or the kernel refuses) the host polls
/// whenever its loop wakes.
pub struct ConfigWatcher {
  path: PathBuf,
  stamp: Option<FileStamp>,
  changed_at: Option<Instant>,
  notify: Option<OwnedFd>,
}

impl ConfigWatcher {
  /// Watches `path`, taking its current state as already loaded.
  pub fn new(path: impl Into<PathBuf>) -> Self {
    let path = path.into();
    let stamp = file_stamp(&path);
    let notify = watch_directories(&path);
    Self {
      path,
      stamp,
      changed_at: None,
      notify,
    }
  }

  /// The inotify descriptor that becomes readable when the file's
  /// directory changes, or `None` when there is none and the host must
  /// poll. Read it with [`ConfigWatcher::read_notifications`].
  pub fn notify_fd(&self) -> Option<BorrowedFd<'_>> {
    self.notify.as_ref().map(AsFd::as_fd)
  }

  /// Reads every pending event of an inotify descriptor from
  /// [`ConfigWatcher::notify_fd`] (or a duplicate of it), so that it stops
  /// being readable, and returns whether there was any: then the host
  /// should [`ConfigWatcher::poll`].
  pub fn read_notifications(fd: BorrowedFd<'_>) -> bool {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut reader = inotify::Reader::new(fd, &mut buffer);
    let mut any = false;
    loop {
      match reader.next() {
        Ok(_) => any = true,
        Err(Errno::INTR) => {}
        // EAGAIN once it is empty; anything else leaves it to polling.
        Err(_) => return any,
      }
    }
  }

  /// When a change seen by [`ConfigWatcher::poll`] has gone `delay`
  /// without another and the next poll reloads it, or `None` when no
  /// change waits.
  pub fn deadline(&self, delay: Duration) -> Option<Instant> {
    self.changed_at.map(|changed| changed + delay)
  }

  /// Records any change since the last poll and returns true once, when the
  /// file has gone `delay` without a further change. Each new change restarts
  /// the delay, so a burst of writes yields one reload. `now` is passed in so
  /// tests can control time.
  pub fn poll(&mut self, now: Instant, delay: Duration) -> bool {
    let stamp = file_stamp(&self.path);
    if stamp != self.stamp {
      self.stamp = stamp;
      self.changed_at = Some(now);
    }
    if self
      .changed_at
      .is_some_and(|changed| now.duration_since(changed) >= delay)
    {
      self.changed_at = None;
      return true;
    }
    false
  }

  /// Takes the file's current state as loaded and drops any pending reload, for
  /// example after the host reloaded or saved the file itself.
  pub fn mark_loaded(&mut self) {
    self.stamp = file_stamp(&self.path);
    self.changed_at = None;
  }
}

/// An inotify descriptor watching the directory of `path` and, if `path`
/// is a symbolic link, that of its target, for entries that are created,
/// removed, renamed, written or changed. `None` when none can be watched.
fn watch_directories(path: &Path) -> Option<OwnedFd> {
  let notify =
    inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()?;
  let flags = WatchFlags::CREATE
    | WatchFlags::DELETE
    | WatchFlags::MODIFY
    | WatchFlags::CLOSE_WRITE
    | WatchFlags::MOVED_FROM
    | WatchFlags::MOVED_TO
    | WatchFlags::ATTRIB
    | WatchFlags::DELETE_SELF
    | WatchFlags::MOVE_SELF;
  let mut directories = Vec::new();
  directories.extend(directory_of(path));
  if let Ok(target) = fs::canonicalize(path) {
    directories.extend(directory_of(&target));
  }
  let mut watched = false;
  for directory in directories {
    watched |= inotify::add_watch(&notify, &directory, flags).is_ok();
  }
  watched.then_some(notify)
}

/// The directory holding `path`, `.` for a bare file name.
fn directory_of(path: &Path) -> Option<PathBuf> {
  match path.parent() {
    Some(parent) if parent.as_os_str().is_empty() => Some(PathBuf::from(".")),
    Some(parent) => Some(parent.to_path_buf()),
    None => None,
  }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
  let metadata = fs::metadata(path).ok()?;
  Some(FileStamp {
    modified: metadata.modified().ok()?,
    length: metadata.len(),
    device: metadata.dev(),
    inode: metadata.ino(),
    changed_seconds: metadata.ctime(),
    changed_nanoseconds: metadata.ctime_nsec(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A fresh directory under the system's temporary directory.
  fn directory(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
      "shingle-config-watcher-{name}-{}",
      std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
  }

  fn readable(fd: BorrowedFd<'_>) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    let timeout = Timespec {
      tv_sec: 0,
      tv_nsec: 200_000_000,
    };
    poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0
  }

  #[test]
  fn a_write_makes_the_descriptor_readable_until_it_is_read() {
    let directory = directory("write");
    let path = directory.join("shingle.yaml");
    fs::write(&path, "a: 1\n").unwrap();
    let mut watcher = ConfigWatcher::new(&path);
    let fd = watcher.notify_fd().expect("inotify").try_clone_to_owned();
    let fd = fd.unwrap();
    assert!(!readable(fd.as_fd()));
    fs::write(&path, "a: 22\n").unwrap();
    assert!(readable(fd.as_fd()));
    assert!(ConfigWatcher::read_notifications(fd.as_fd()));
    assert!(!readable(fd.as_fd()));
    assert!(!ConfigWatcher::read_notifications(fd.as_fd()));
    let now = Instant::now();
    let delay = Duration::from_millis(300);
    assert!(!watcher.poll(now, delay));
    assert_eq!(watcher.deadline(delay), Some(now + delay));
    assert!(watcher.poll(now + delay, delay));
    assert_eq!(watcher.deadline(delay), None);
    fs::remove_dir_all(&directory).unwrap();
  }

  #[test]
  fn a_file_renamed_over_the_config_is_noticed() {
    let directory = directory("rename");
    let path = directory.join("shingle.yaml");
    fs::write(&path, "a: 1\n").unwrap();
    let watcher = ConfigWatcher::new(&path);
    let fd = watcher.notify_fd().expect("inotify");
    let new = directory.join("shingle.yaml.new");
    fs::write(&new, "a: 2\n").unwrap();
    ConfigWatcher::read_notifications(fd);
    fs::rename(&new, &path).unwrap();
    assert!(readable(fd));
    assert!(ConfigWatcher::read_notifications(fd));
    fs::remove_dir_all(&directory).unwrap();
  }

  #[test]
  fn the_target_of_a_link_is_watched_too() {
    let directory = directory("link");
    let elsewhere = directory.join("dotfiles");
    fs::create_dir_all(&elsewhere).unwrap();
    let target = elsewhere.join("shingle.yaml");
    fs::write(&target, "a: 1\n").unwrap();
    let config = directory.join("config");
    fs::create_dir_all(&config).unwrap();
    let path = config.join("shingle.yaml");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let watcher = ConfigWatcher::new(&path);
    let fd = watcher.notify_fd().expect("inotify");
    fs::write(&target, "a: 2\n").unwrap();
    assert!(readable(fd));
    fs::remove_dir_all(&directory).unwrap();
  }

  #[test]
  fn a_missing_directory_leaves_the_host_polling() {
    let watcher = ConfigWatcher::new("/nonexistent-shingle-dir/shingle.yaml");
    assert!(watcher.notify_fd().is_none());
  }
}
