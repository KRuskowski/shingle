//! `shingle-shot`: freezes every output, lets the user choose and
//! annotate a region, then copies or saves it (docs/design/screenshot.md).

mod client;

use std::{
  ffi::OsString,
  path::{Path, PathBuf},
  process::ExitCode,
  time::Instant,
};

use shingle_config::{ScreenshotConfig, ShingleConfig, default_path};
use shingle_shot::{
  cli::{self, Action, HELP},
  daemon,
};

fn main() -> ExitCode {
  let started = Instant::now();
  let arguments = match cli::parse(std::env::args_os().skip(1)) {
    Ok(Action::Run(arguments)) => arguments,
    Ok(Action::Help) => {
      println!("{HELP}");
      return ExitCode::SUCCESS;
    }
    Ok(Action::Version) => {
      println!("shingle-shot {}", env!("CARGO_PKG_VERSION"));
      return ExitCode::SUCCESS;
    }
    Err(error) => {
      eprintln!("shingle-shot: {error}");
      return ExitCode::from(2);
    }
  };
  // Forked before anything connects or starts a thread, so that the
  // child that serves a copy is a whole process.
  let mut notifier = if arguments.foreground {
    daemon::Notifier::none()
  } else {
    match daemon::daemonize() {
      Ok(Ok(notifier)) => notifier,
      Ok(Err(status)) => return ExitCode::from(status),
      Err(error) => {
        eprintln!("shingle-shot: cannot fork: {error}; serving from here");
        daemon::Notifier::none()
      }
    }
  };
  let config = screenshot_config(arguments.config.as_deref());
  let status = match client::run(arguments, config, &mut notifier, started) {
    Ok(status) => status,
    Err(error) => {
      eprintln!("shingle-shot: {error}");
      1
    }
  };
  notifier.finished(status);
  ExitCode::from(status)
}

/// The `screenshot` section of the config at `path`, or of Shingle's
/// own; the defaults when there is none or it does not load.
fn screenshot_config(path: Option<&Path>) -> ScreenshotConfig {
  let path = path.map(Path::to_owned).unwrap_or_else(default_path);
  if !path.exists() {
    return ScreenshotConfig::default();
  }
  match ShingleConfig::load(Some(&path)) {
    Ok(config) => config.screenshot,
    Err(error) => {
      eprintln!(
        "shingle-shot: {}: {error}; using the defaults",
        path.display()
      );
      ScreenshotConfig::default()
    }
  }
}

/// The environment variable `name`.
pub(crate) fn var(name: &str) -> Option<OsString> {
  std::env::var_os(name)
}

/// `$WAYFIRE_SOCKET`, the compositor's IPC, when it is set.
pub(crate) fn ipc_socket() -> Option<PathBuf> {
  var("WAYFIRE_SOCKET")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
}
