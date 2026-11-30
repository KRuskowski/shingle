//! shingle-wcm, "Shingle Settings": Shingle's configuration manager
//! (docs/design/wcm.md).
//!
//! It edits Shingle's YAML with every change validated, written at once
//! and undoable, shows whether Shingle reloaded it, arranges the
//! outputs, records key bindings and checks them for conflicts. Without
//! a window it validates a file (`--check`), converts a Wayfire or i3
//! file to YAML (`--export-yaml`) and draws pages headlessly
//! (`--screenshot`, `--screenshots`).

mod app;
mod document;
mod history;
mod hit;
mod icons;
mod ipc;
mod keys;
mod monitors;
mod plugins;
mod rules;
mod schema;
mod search;
mod text_edit;
mod theme;
mod ui;
mod value;
mod window;
mod wlr_outputs;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use gloomy_core::{HeadlessConfig, HeadlessRenderer, InteractionState, Vec2};
use shingle_config::{ConfigWarning, ShingleConfig, default_path};

use app::App;
use document::Document;
use ipc::Ipc;
use schema::Page;

fn main() -> Result<()> {
  let Some(options) = Options::parse(std::env::args_os().skip(1))? else {
    print_help();
    return Ok(());
  };
  match &options.mode {
    Mode::Check => {
      let source = options.source.clone().unwrap_or_else(default_path);
      let (_, warnings) = ShingleConfig::load_with_warnings(Some(&source))?;
      print!("{}", warning_report(&source, &warnings));
      println!(
        "Valid configuration: {}{}",
        source.display(),
        warning_count(warnings.len())
      );
      Ok(())
    }
    Mode::Export => {
      let source = options.source.clone().unwrap_or_else(default_path);
      let (config, warnings) =
        ShingleConfig::load_with_warnings(Some(&source))?;
      eprint!("{}", warning_report(&source, &warnings));
      let destination = options.destination.clone().unwrap_or_else(|| {
        if is_yaml(&source) {
          source.clone()
        } else {
          default_path()
        }
      });
      config.save_yaml(&destination)?;
      println!("Saved YAML: {}", destination.display());
      Ok(())
    }
    Mode::Screenshot(_) | Mode::Screenshots(_) => screenshots(&options),
    Mode::Window => {
      let ipc = ipc::socket(options.ipc.clone(), |name| std::env::var_os(name))
        .map(|path| Ipc { path });
      // Without --config, edit the file the running Shingle reads.
      let source = options
        .source
        .clone()
        .or_else(|| {
          ipc
            .as_ref()
            .and_then(|ipc| ipc.config_status().ok())
            .and_then(|status| status.path)
        })
        .unwrap_or_else(default_path);
      let (document, config) = open(&source, options.destination.clone())?;
      for warning in &document.warnings {
        eprintln!("{}: {warning}", source.display());
      }
      let mut app = App::new(document, config, ipc);
      app.trace = options.trace;
      app.wayland_outputs =
        Some(|| wlr_outputs::read(std::time::Duration::from_millis(500)));
      if let Some(page) = options.page {
        app.show_page(page);
      }
      window::run(app)
    }
  }
}

/// Whether `path` names a YAML file.
fn is_yaml(path: &Path) -> bool {
  !path.extension().is_some_and(|extension| {
    matches!(extension.to_str(), Some("ini" | "conf" | "i3"))
  })
}

/// Opens `source`, writing to `destination`: the source itself when it
/// is YAML, otherwise Shingle's default file (Decision 6).
fn open(
  source: &Path,
  destination: Option<PathBuf>,
) -> Result<(Document, ShingleConfig)> {
  let destination = destination.unwrap_or_else(|| {
    if is_yaml(source) {
      source.to_owned()
    } else {
      default_path()
    }
  });
  Document::open(source, &destination).map_err(anyhow::Error::msg)
}

/// Draws the pages headlessly: one with `--screenshot`, every page into
/// a directory with `--screenshots`. Only `--config` is read and only
/// `--ipc` asked, never the session's files or socket.
fn screenshots(options: &Options) -> Result<()> {
  let (width, height) = options.size;
  let (document, config) = match &options.source {
    Some(source) => open(source, options.destination.clone())?,
    None => {
      let destination = options
        .destination
        .clone()
        .unwrap_or_else(|| PathBuf::from("shingle.yaml"));
      (
        Document::open(Path::new("/nonexistent/shingle.yaml"), &destination)
          .map_err(anyhow::Error::msg)?
          .0,
        ShingleConfig::default(),
      )
    }
  };
  let ipc = options.ipc.clone().map(|path| Ipc { path });
  let mut app = App::new(document, config, ipc);
  app.trace = options.trace;
  // The size is logical; the image has it times the scale.
  let scale = options.scale;
  let mut renderer = HeadlessRenderer::new(HeadlessConfig {
    width: (width as f32 * scale).round() as u32,
    height: (height as f32 * scale).round() as u32,
    scale_factor: scale,
    ..HeadlessConfig::default()
  })?;
  let textures = icons::textures(renderer.device(), renderer.queue(), scale);
  icons::register(renderer.renderer_mut(), textures);
  let pages: Vec<(Page, PathBuf)> = match &options.mode {
    Mode::Screenshot(path) => {
      vec![(options.page.unwrap_or(Page::General), path.clone())]
    }
    Mode::Screenshots(directory) => {
      std::fs::create_dir_all(directory)
        .with_context(|| directory.display().to_string())?;
      Page::ALL
        .into_iter()
        .map(|page| (page, directory.join(format!("{}.png", page.name()))))
        .collect()
    }
    _ => Vec::new(),
  };
  for (page, path) in pages {
    app.show_page(page);
    if let Some(query) = &options.search {
      app.search = text_edit::TextEdit::new(query);
      app.search.all_selected = false;
      app.focus = Some("search".into());
    }
    let measure =
      renderer.renderer_mut().text() as &gloomy_core::text::TextRenderer;
    let mut widget = ui::build(&app, width as f32, height as f32, measure);
    let mut interaction = InteractionState::default();
    interaction
      .scroll_offsets
      .insert(ui::kit::CONTENT.to_owned(), Vec2::new(0.0, app.scroll));
    // Laid out as Gloomy will, so that its own layout finds this one
    // cached, with the icons placed in device pixels.
    let (logical_width, logical_height) = (
      (width as f32 * scale).round() / scale,
      (height as f32 * scale).round() / scale,
    );
    if let gloomy_core::Widget::Container { bounds, .. } = &mut widget {
      bounds.width = logical_width;
      bounds.height = logical_height;
    }
    gloomy_core::compute_layout(
      &mut widget,
      0.0,
      0.0,
      logical_width,
      logical_height,
    );
    ui::scale::place_icons(&mut widget, app.scroll, scale);
    renderer.save_screenshot(&mut widget, &path, Some(&interaction), None)?;
    println!("Saved screenshot: {}", path.display());
  }
  Ok(())
}

/// What the command line asks for.
#[derive(Debug, Default, PartialEq)]
struct Options {
  source: Option<PathBuf>,
  destination: Option<PathBuf>,
  ipc: Option<PathBuf>,
  mode: Mode,
  page: Option<Page>,
  size: (u32, u32),
  scale: f32,
  search: Option<String>,
  trace: bool,
}

#[derive(Debug, Default, PartialEq)]
enum Mode {
  #[default]
  Window,
  Check,
  Export,
  Screenshot(PathBuf),
  Screenshots(PathBuf),
}

impl Options {
  /// Parses `arguments`; `None` for `--help`.
  fn parse(
    arguments: impl IntoIterator<Item = std::ffi::OsString>,
  ) -> Result<Option<Self>> {
    let mut options = Self {
      size: (1100, 780),
      scale: 1.0,
      ..Self::default()
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
      let mut next = |flag: &str| -> Result<String> {
        arguments
          .next()
          .map(|value| value.to_string_lossy().into_owned())
          .ok_or_else(|| anyhow::anyhow!("{flag} needs a value"))
      };
      match argument.to_str() {
        Some("--config") => options.source = Some(next("--config")?.into()),
        Some("--output") => {
          options.destination = Some(next("--output")?.into())
        }
        Some("--ipc") => options.ipc = Some(next("--ipc")?.into()),
        Some("--check") => options.mode = Mode::Check,
        Some("--export-yaml") => options.mode = Mode::Export,
        Some("--page") => {
          let name = next("--page")?;
          options.page = Some(
            Page::named(&name)
              .ok_or_else(|| anyhow::anyhow!("unknown WCM page: {name}"))?,
          );
        }
        Some("--screenshot") => {
          options.mode = Mode::Screenshot(next("--screenshot")?.into())
        }
        Some("--screenshots") => {
          options.mode = Mode::Screenshots(next("--screenshots")?.into())
        }
        Some("--size") => {
          let size = next("--size")?;
          let parsed = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .filter(|(w, h): &(u32, u32)| *w >= 200 && *h >= 200);
          options.size = parsed
            .ok_or_else(|| anyhow::anyhow!("--size takes WxH, not {size}"))?;
        }
        Some("--search") => options.search = Some(next("--search")?),
        Some("--scale") => {
          let scale = next("--scale")?;
          options.scale = scale
            .parse::<f32>()
            .ok()
            .filter(|scale| (0.5..=4.0).contains(scale))
            .ok_or_else(|| {
              anyhow::anyhow!("--scale takes 0.5 to 4, not {scale}")
            })?;
        }
        Some("--trace") => options.trace = true,
        Some("--help" | "-h") => return Ok(None),
        _ => bail!("unknown argument: {}", argument.to_string_lossy()),
      }
    }
    Ok(Some(options))
  }
}

/// One line per warning, `PATH: line N: MESSAGE`.
fn warning_report(path: &Path, warnings: &[ConfigWarning]) -> String {
  warnings
    .iter()
    .map(|warning| format!("{}: {warning}\n", path.display()))
    .collect()
}

/// `""`, or how many warnings there were, in parentheses.
fn warning_count(count: usize) -> String {
  match count {
    0 => String::new(),
    1 => " (1 warning)".into(),
    count => format!(" ({count} warnings)"),
  }
}

fn print_help() {
  let pages = Page::ALL
    .into_iter()
    .map(Page::name)
    .collect::<Vec<_>>()
    .join(", ");
  println!(
    "shingle-wcm [OPTIONS]  (Shingle Settings)\n\
     \n\
     --config PATH       Edit this file: YAML, or a Wayfire or i3 file to\n\
     \x20                   import (default: the file the running Shingle\n\
     \x20                   reads, else Shingle's default)\n\
     --output PATH       Where changes go (default: the YAML source, or\n\
     \x20                   Shingle's default file for an import)\n\
     --ipc PATH          Shingle's IPC socket (default: WAYFIRE_SOCKET)\n\
     --check             Validate the file and print its warnings\n\
     --export-yaml       Convert the file to YAML and save it\n\
     --page NAME         Open this page: {pages}\n\
     --screenshot PATH   Draw the page headlessly into a PNG\n\
     --screenshots DIR   Draw every page into DIR/NAME.png\n\
     --size WxH          Logical size of the screenshots (default\n\
     \x20                   1100x780)\n\
     --scale FACTOR      Scale of the screenshots, such as 1.5 (default 1)\n\
     --search TEXT       Screenshots with this search typed\n\
     --trace             Print JSON lines of what happens\n\
     --help              Show this help"
  );
}

/// A new empty directory for one test under the workspace's
/// `target/tmp`, never a shared `/tmp`.
#[cfg(test)]
pub fn test_directory(name: &str) -> PathBuf {
  use std::sync::atomic::{AtomicU32, Ordering};
  static NEXT: AtomicU32 = AtomicU32::new(0);
  let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
  std::fs::create_dir_all(&base).expect("target/tmp");
  // Short enough for a Unix socket inside it.
  let path = base.canonicalize().expect("target/tmp").join(format!(
    "wcm-{name}-{}-{}",
    std::process::id(),
    NEXT.fetch_add(1, Ordering::Relaxed)
  ));
  let _ = std::fs::remove_dir_all(&path);
  std::fs::create_dir_all(&path).expect("a test directory");
  path
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn warnings_are_reported_with_path_and_line() {
    let warnings = [
      ConfigWarning {
        line: Some(4),
        message: "[core] vwidth: invalid number \"x\"".into(),
      },
      ConfigWarning {
        line: None,
        message: "whole file".into(),
      },
    ];
    assert_eq!(
      warning_report(Path::new("/c/wayfire.ini"), &warnings),
      concat!(
        "/c/wayfire.ini: line 4: [core] vwidth: invalid number \"x\"\n",
        "/c/wayfire.ini: whole file\n"
      )
    );
    assert_eq!(warning_count(0), "");
    assert_eq!(warning_count(1), " (1 warning)");
    assert_eq!(warning_count(3), " (3 warnings)");
  }

  #[test]
  fn options_are_parsed() {
    let parse = |words: &[&str]| {
      Options::parse(words.iter().map(std::ffi::OsString::from))
    };
    let options = parse(&[
      "--config",
      "w.ini",
      "--page",
      "keybindings",
      "--screenshots",
      "d",
      "--size",
      "640x480",
      "--scale",
      "1.5",
      "--ipc",
      "/s",
      "--trace",
    ])
    .unwrap()
    .unwrap();
    assert_eq!(options.source, Some("w.ini".into()));
    assert_eq!(options.page, Some(Page::Keys));
    assert_eq!(options.mode, Mode::Screenshots("d".into()));
    assert_eq!(options.size, (640, 480));
    assert_eq!(options.scale, 1.5);
    assert!(parse(&["--scale", "9"]).is_err());
    assert_eq!(options.ipc, Some("/s".into()));
    assert!(options.trace);
    assert!(parse(&["--size", "10x10"]).is_err());
    assert!(parse(&["--page", "nope"]).is_err());
    assert!(parse(&["--bogus"]).is_err());
    assert_eq!(parse(&["--help"]).unwrap(), None);
    assert!(is_yaml(Path::new("a.yaml")) && !is_yaml(Path::new("a.ini")));
  }
}
