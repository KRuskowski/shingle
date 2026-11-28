//! The background process that keeps serving a copy, as wl-copy forks:
//! the tool forks before it connects or starts a thread, the parent waits
//! on a pipe until the child reports how the tool ended and exits with
//! that status, and the child serves the clipboard on until another
//! selection replaces it.

use std::{
  fs::File,
  io::{Read, Write},
  os::fd::{FromRawFd, OwnedFd},
};

/// What the child keeps to report its status.
pub struct Notifier(Option<File>);

impl Notifier {
  /// A notifier that reports nothing, with `--foreground`.
  pub fn none() -> Self {
    Self(None)
  }

  /// Tells the waiting parent to exit with `status`; only the first call
  /// does anything.
  pub fn finished(&mut self, status: u8) {
    if let Some(mut pipe) = self.0.take() {
      let _ = pipe.write_all(&[b'S', status]);
    }
  }

  /// Whether a parent still waits.
  pub fn waiting(&self) -> bool {
    self.0.is_some()
  }
}

/// The status the parent exits with for what came through the pipe: the
/// child's, else 1 when it ended without reporting.
pub fn parent_status(read: &[u8]) -> u8 {
  match read {
    [b'S', status, ..] => *status,
    _ => 1,
  }
}

/// Forks. In the parent this waits for the child's report and returns the
/// status to exit with; in the child, in a session of its own, it returns
/// the notifier.
///
/// # Errors
///
/// When the pipe or the fork fails.
pub fn daemonize() -> std::io::Result<Result<Notifier, u8>> {
  let mut fds = [0; 2];
  // SAFETY: `fds` has room for the two descriptors pipe2 writes.
  if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
    return Err(std::io::Error::last_os_error());
  }
  // SAFETY: pipe2 returned two descriptors that nothing else owns.
  let (read, write) =
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
  // SAFETY: called before this process starts any thread, so the child
  // gets the whole process.
  match unsafe { libc::fork() } {
    -1 => Err(std::io::Error::last_os_error()),
    0 => {
      drop(read);
      // SAFETY: setsid has no memory effects; failing is harmless.
      unsafe { libc::setsid() };
      Ok(Ok(Notifier(Some(File::from(write)))))
    }
    _ => {
      drop(write);
      let mut buffer = Vec::new();
      let _ = File::from(read).take(2).read_to_end(&mut buffer);
      Ok(Err(parent_status(&buffer)))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_parent_exits_with_the_reported_status() {
    assert_eq!(parent_status(b"S\0"), 0);
    assert_eq!(parent_status(&[b'S', 1]), 1);
    assert_eq!(parent_status(b""), 1);
    assert_eq!(parent_status(b"S"), 1);
    let mut nothing = Notifier::none();
    assert!(!nothing.waiting());
    nothing.finished(0);
  }
}
