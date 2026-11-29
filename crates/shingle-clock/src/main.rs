//! `shingle-clock`: the desktop clock and calendar widget
//! (docs/design/clock-widget.md).

use std::{
  path::{Path, PathBuf},
  process::ExitCode,
};

use rustix::fs::{FlockOperation, flock};
use shingle_clock::{
  civil::Date,
  client::{self, Options},
  clock::{self, epoch_of},
  feeds::{
    cache, subscriptions,
    worker::{self, Feeds},
  },
  font,
  wake::{default_calendar_path, shifted_now},
  widget::Widget,
};
use shingle_config::ShingleConfig;

const HELP: &str = "\
shingle-clock [OPTIONS]

Shows a clock with the date above it and the month's calendar to its
right on the bottom layer of an output, under the windows. Days with
events in the calendar file get a dot. Its options are the clock_widget
section of Shingle's config (a [shingle-clock] section in a wayfire.ini).

  --config PATH       Read this config (default: $SHINGLE_CONFIG_FILE,
                      else $XDG_CONFIG_HOME/shingle/shingle.yaml if it
                      exists, else $WAYFIRE_CONFIG_FILE)
  --at TIME           Show the clock as if it were TIME now, as
                      YYYY-MM-DDTHH:MM[:SS] local time, running on from
                      there
  --window            Show it as an ordinary window (app_id shingle-clock)
                      that tiles, whatever clock_widget.mode says
  --trace             Print one JSON line per frame
  --screenshot PATH   Draw the widget to a PNG without Wayland and exit
  --scale FACTOR      With --screenshot, draw at this scale (default 1)
  --allow-loopback-http
                      For tests: also fetch http:// subscriptions from
                      127.0.0.1, ::1 or localhost
  --help              Show this help
  --version           Show the version

Files: the clock_widget calendar_file, by default
$XDG_DATA_HOME/shingle/calendar.ics, watched for changes; calendar
subscriptions in $XDG_CONFIG_HOME/shingle/calendars.yaml, which must be
mode 0600 (a list of name, url, color and enabled; https:// or
webcal:// URLs, never logged), fetched every refresh_minutes and cached
in $XDG_CACHE_HOME/shingle/calendars.";

/// The command line.
#[derive(Debug, Default, PartialEq)]
struct Arguments {
  config: Option<PathBuf>,
  at: Option<(Date, u32, u32, u32)>,
  trace: bool,
  screenshot: Option<PathBuf>,
  scale: Option<f32>,
  allow_loopback_http: bool,
  window: bool,
}

enum Action {
  Run(Arguments),
  Help,
  Version,
}

/// `YYYY-MM-DDTHH:MM[:SS]`.
fn parse_time(text: &str) -> Option<(Date, u32, u32, u32)> {
  let (date, time) = text.split_once(['T', ' '])?;
  let mut date_parts = date.splitn(3, '-');
  let date = Date::new(
    date_parts.next()?.parse().ok()?,
    date_parts.next()?.parse().ok()?,
    date_parts.next()?.parse().ok()?,
  )?;
  let mut time_parts = time.splitn(3, ':');
  let hour: u32 = time_parts.next()?.parse().ok()?;
  let minute: u32 = time_parts.next()?.parse().ok()?;
  let second: u32 = time_parts.next().map_or(Some(0), |s| s.parse().ok())?;
  (hour < 24 && minute < 60 && second < 60)
    .then_some((date, hour, minute, second))
}

fn parse(mut words: impl Iterator<Item = String>) -> Result<Action, String> {
  let mut arguments = Arguments::default();
  while let Some(word) = words.next() {
    let mut value =
      |name: &str| words.next().ok_or_else(|| format!("{name} needs a value"));
    match word.as_str() {
      "--help" | "-h" => return Ok(Action::Help),
      "--version" => return Ok(Action::Version),
      "--trace" => arguments.trace = true,
      "--window" => arguments.window = true,
      "--allow-loopback-http" => arguments.allow_loopback_http = true,
      "--config" => arguments.config = Some(value("--config")?.into()),
      "--screenshot" => {
        arguments.screenshot = Some(value("--screenshot")?.into())
      }
      "--at" => {
        let text = value("--at")?;
        arguments.at = Some(
          parse_time(&text)
            .ok_or_else(|| format!("--at: not YYYY-MM-DDTHH:MM: {text}"))?,
        );
      }
      "--scale" => {
        let text = value("--scale")?;
        let scale = text
          .parse::<f32>()
          .ok()
          .filter(|scale| (0.25..=8.0).contains(scale))
          .ok_or_else(|| {
            format!("--scale: not a scale from 0.25 to 8: {text}")
          })?;
        arguments.scale = Some(scale);
      }
      other => return Err(format!("unknown option {other}; see --help")),
    }
  }
  if arguments.scale.is_some() && arguments.screenshot.is_none() {
    return Err("--scale needs --screenshot".into());
  }
  Ok(Action::Run(arguments))
}

/// The config to read: `--config`, else `SHINGLE_CONFIG_FILE` (which
/// Shingle sets for the widget), else Shingle's default file when it
/// exists, else `WAYFIRE_CONFIG_FILE` (which Wayfire sets), else none,
/// for the defaults.
fn config_path(
  argument: Option<&Path>,
  shingle: Option<PathBuf>,
  default: PathBuf,
  wayfire: Option<PathBuf>,
) -> Option<PathBuf> {
  let set =
    |path: Option<PathBuf>| path.filter(|path| !path.as_os_str().is_empty());
  argument
    .map(Path::to_owned)
    .or_else(|| set(shingle))
    .or_else(|| default.exists().then_some(default))
    .or_else(|| set(wayfire))
}

/// The lock file of the Wayland socket that `WAYLAND_DISPLAY` names in
/// `runtime`: beside the socket, named after it, whether the variable is
/// a name or an absolute path; one per mode, so that a window opens
/// beside the desktop widget. `None` without a display.
fn lock_path(
  runtime: Option<&Path>,
  display: Option<&str>,
  window: bool,
) -> Option<PathBuf> {
  let display = Path::new(display.filter(|display| !display.is_empty())?);
  let socket = if display.is_absolute() {
    display.to_owned()
  } else {
    runtime?.join(display)
  };
  let name = socket.file_name()?.to_string_lossy().into_owned();
  let mode = if window { "-window" } else { "" };
  Some(socket.with_file_name(format!("{name}.shingle-clock{mode}.lock")))
}

/// Holds an exclusive lock for this Wayland display and mode, so that a
/// second widget in the same mode (an `[autostart]` line besides
/// `enabled`, say) leaves at once.
/// `Some(None)` when another holds it; `None` when no lock can be taken,
/// which does not stop the widget.
fn single_instance(window: bool) -> Option<Option<std::fs::File>> {
  let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
  let display = std::env::var("WAYLAND_DISPLAY").ok();
  let path = lock_path(runtime.as_deref(), display.as_deref(), window)?;
  let file = std::fs::OpenOptions::new()
    .create(true)
    .truncate(false)
    .write(true)
    .open(path)
    .ok()?;
  match flock(&file, FlockOperation::NonBlockingLockExclusive) {
    Ok(()) => Some(Some(file)),
    Err(rustix::io::Errno::WOULDBLOCK) => Some(None),
    Err(_) => None,
  }
}

fn run(arguments: Arguments) -> Result<(), String> {
  clock::use_locale();
  let path = config_path(
    arguments.config.as_deref(),
    std::env::var_os("SHINGLE_CONFIG_FILE").map(PathBuf::from),
    shingle_config::default_path(),
    std::env::var_os("WAYFIRE_CONFIG_FILE").map(PathBuf::from),
  );
  let (config, _) = match &path {
    Some(path) => ShingleConfig::load_with_warnings(Some(path))
      .map_err(|error| format!("{}: {error}", path.display()))?,
    None => (ShingleConfig::default(), Vec::new()),
  };
  let config = config.clock_widget;
  let window =
    arguments.window || config.mode == shingle_config::ClockMode::Window;
  let offset = match arguments.at {
    Some((date, hour, minute, second)) => {
      let at =
        epoch_of(date, hour, minute, second).ok_or("--at: not a local time")?;
      at - shifted_now(0)
    }
    None => 0,
  };
  let faces = font::load(&config.font, config.weight);
  let calendar = config.calendar_file.clone().or_else(default_calendar_path);
  let feed_options =
    subscriptions::default_path().map(|path| worker::Options {
      path,
      cache: cache::default_directory(),
      refresh: i64::from(config.refresh_minutes) * 60,
      allow_loopback_http: arguments.allow_loopback_http,
      trace: arguments.trace,
    });
  let mut widget = Widget::new(config, faces, calendar);
  widget.window = window;
  if let Some(path) = &arguments.screenshot {
    // Subscriptions as cached, without the network.
    if let Some(options) = &feed_options {
      widget.set_feeds(worker::cached(options));
    }
    widget.set_time(clock::local_time(shifted_now(offset)));
    let pixmap = widget
      .draw(arguments.scale.unwrap_or(1.0), [0.1, 0.1, 0.1, 1.0])
      .ok_or("nothing to draw")?;
    return pixmap
      .save_png(path)
      .map_err(|error| format!("{}: {error}", path.display()));
  }
  let _lock = match single_instance(window) {
    Some(None) => {
      eprintln!("shingle-clock: already running on this display");
      return Ok(());
    }
    Some(Some(file)) => Some(file),
    None => None,
  };
  eprintln!("shingle-clock: {}", widget.faces.description);
  let feeds = feed_options.and_then(|options| {
    let (feeds, cached) = Feeds::start(options)
      .inspect_err(|error| {
        eprintln!("shingle-clock: cannot start fetching subscriptions: {error}")
      })
      .ok()?;
    widget.set_feeds(cached);
    Some(feeds)
  });
  client::run(
    widget,
    Options {
      trace: arguments.trace,
      offset,
      feeds: feeds.map(std::sync::Arc::new),
      window,
    },
  )
}

fn main() -> ExitCode {
  match parse(std::env::args().skip(1)) {
    Ok(Action::Help) => {
      println!("{HELP}");
      ExitCode::SUCCESS
    }
    Ok(Action::Version) => {
      println!("shingle-clock {}", env!("CARGO_PKG_VERSION"));
      ExitCode::SUCCESS
    }
    Ok(Action::Run(arguments)) => match run(arguments) {
      Ok(()) => ExitCode::SUCCESS,
      Err(message) => {
        eprintln!("shingle-clock: {message}");
        ExitCode::FAILURE
      }
    },
    Err(message) => {
      eprintln!("shingle-clock: {message}");
      ExitCode::from(2)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn arguments(words: &[&str]) -> Result<Arguments, String> {
    match parse(words.iter().map(|word| (*word).to_owned()))? {
      Action::Run(arguments) => Ok(arguments),
      _ => Err("not a run".into()),
    }
  }

  #[test]
  fn options_parse() {
    let parsed = arguments(&[
      "--config",
      "/x.yaml",
      "--trace",
      "--allow-loopback-http",
      "--window",
      "--at",
      "2026-11-30T23:59:50",
      "--screenshot",
      "/tmp/a.png",
      "--scale",
      "1.5",
    ])
    .unwrap();
    assert_eq!(parsed.config, Some("/x.yaml".into()));
    assert!(parsed.trace);
    assert!(parsed.allow_loopback_http);
    assert!(parsed.window);
    assert_eq!(
      parsed.at,
      Some((Date::new(2026, 11, 30).unwrap(), 23, 59, 50))
    );
    assert_eq!(parsed.scale, Some(1.5));
    assert_eq!(
      arguments(&["--at", "2026-02-28 07:05"]).unwrap().at,
      Some((Date::new(2026, 2, 28).unwrap(), 7, 5, 0))
    );
    for bad in [
      &["--at", "2026-02-29T10:00"][..],
      &["--at", "2026-02-20T24:00"],
      &["--scale", "2"],
      &["--screenshot", "a.png", "--scale", "0"],
      &["--bogus"],
      &["--config"],
    ] {
      assert!(arguments(bad).is_err(), "{bad:?}");
    }
    assert!(matches!(
      parse(["--help".to_owned()].into_iter()),
      Ok(Action::Help)
    ));
  }

  #[test]
  fn the_lock_sits_beside_the_socket() {
    let runtime = Path::new("/run/user/7");
    assert_eq!(
      lock_path(Some(runtime), Some("wayland-1"), false),
      Some("/run/user/7/wayland-1.shingle-clock.lock".into())
    );
    // A window has a lock of its own.
    assert_eq!(
      lock_path(Some(runtime), Some("wayland-1"), true),
      Some("/run/user/7/wayland-1.shingle-clock-window.lock".into())
    );
    // The same socket by its absolute path takes the same lock.
    assert_eq!(
      lock_path(None, Some("/run/user/7/wayland-1"), false),
      Some("/run/user/7/wayland-1.shingle-clock.lock".into())
    );
    assert_eq!(lock_path(Some(runtime), None, false), None);
    assert_eq!(lock_path(Some(runtime), Some(""), false), None);
    assert_eq!(lock_path(None, Some("wayland-1"), true), None);
  }

  #[test]
  fn the_config_comes_from_the_first_source_set() {
    let directory = tempfile::tempdir().unwrap();
    let default = directory.path().join("shingle.yaml");
    let missing = directory.path().join("missing.yaml");
    let wayfire = Some(PathBuf::from("/w.ini"));
    let shingle = Some(PathBuf::from("/s.yaml"));
    assert_eq!(
      config_path(
        Some(Path::new("/a.yaml")),
        shingle.clone(),
        default.clone(),
        wayfire.clone()
      ),
      Some("/a.yaml".into())
    );
    assert_eq!(
      config_path(None, shingle, default.clone(), wayfire.clone()),
      Some("/s.yaml".into())
    );
    assert_eq!(
      config_path(None, Some("".into()), missing.clone(), wayfire.clone()),
      Some("/w.ini".into())
    );
    std::fs::write(&default, "{}").unwrap();
    assert_eq!(
      config_path(None, None, default.clone(), wayfire),
      Some(default)
    );
    assert_eq!(config_path(None, None, missing, None), None);
  }
}
