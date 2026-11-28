//! The command line.

use std::{ffi::OsString, path::PathBuf};

use crate::model::Finish;

/// `--help`.
pub const HELP: &str = "\
shingle-shot [OPTIONS]

Freezes every output and lets you choose what to keep. While choosing,
the bar at the top picks the mode:

  R region (drag, the default)   W window (click one)   S screen (click
  one)   Space or F take the screen under the pointer   Esc cancels

Then annotate; the toolbar's first three buttons switch the capture again
without losing annotations the new rectangle contains:

  V move   P pen   R box   A arrow   T text   H highlighter   X pixelate
  1-9 colours   [ ] stroke width   Delete removes   arrows nudge
  Ctrl+Z undo   Ctrl+Shift+Z redo   Ctrl+C copy   Ctrl+S save
  Enter copies and saves (screenshot.action)   Esc cancels

A copy stays on the clipboard after the tool closes: a background process
serves it until something else is copied.

  --region            Choose a region, a window or an output (the default)
  --output [NAME]     Start with all of output NAME, else the focused one
  --save-only         Enter only saves
  --copy-only         Enter only copies
  --path PATH         Save to PATH, or into it when it is a directory,
                      instead of screenshot.directory
  --config PATH       Read the screenshot section of this Shingle config
                      (default: Shingle's own)
  --foreground        Serve a copy from this process instead of forking
  --trace             Print one JSON line per change, save and copy
  --timing            Print how long the first frame took
  --help              Show this help
  --version           Show the version";

/// What the tool was asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arguments {
  /// `--output`: `Some(None)` for the focused output, `Some(Some(NAME))`
  /// for that one.
  pub output: Option<Option<String>>,
  /// What Enter does, when `--save-only` or `--copy-only` says.
  pub action: Option<Finish>,
  /// `--path`.
  pub path: Option<PathBuf>,
  /// `--config`.
  pub config: Option<PathBuf>,
  /// `--foreground`.
  pub foreground: bool,
  /// `--trace`.
  pub trace: bool,
  /// `--timing`.
  pub timing: bool,
}

/// What to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
  /// Run with these arguments.
  Run(Arguments),
  /// Print the help.
  Help,
  /// Print the version.
  Version,
}

/// Parses the arguments after the program's name.
pub fn parse(
  arguments: impl IntoIterator<Item = OsString>,
) -> Result<Action, String> {
  let mut parsed = Arguments::default();
  let mut arguments = arguments.into_iter().peekable();
  while let Some(argument) = arguments.next() {
    let text = argument.to_string_lossy().into_owned();
    let mut value = |name: &str| {
      arguments
        .next()
        .ok_or_else(|| format!("{name} needs a value"))
    };
    match text.as_str() {
      "--region" => parsed.output = None,
      "--output" => {
        let name = arguments
          .next_if(|next| !next.to_string_lossy().starts_with("--"))
          .map(|name| name.to_string_lossy().into_owned());
        parsed.output = Some(name);
      }
      "--save-only" | "--copy-only" => {
        let action = if text == "--save-only" {
          Finish::Save
        } else {
          Finish::Copy
        };
        if parsed.action.is_some_and(|other| other != action) {
          return Err("--save-only and --copy-only exclude each other".into());
        }
        parsed.action = Some(action);
      }
      "--path" => parsed.path = Some(PathBuf::from(value("--path")?)),
      "--config" => parsed.config = Some(PathBuf::from(value("--config")?)),
      "--foreground" => parsed.foreground = true,
      "--trace" => parsed.trace = true,
      "--timing" => parsed.timing = true,
      "--help" | "-h" => return Ok(Action::Help),
      "--version" | "-V" => return Ok(Action::Version),
      _ => return Err(format!("unknown argument {text}; see --help")),
    }
  }
  Ok(Action::Run(parsed))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn arguments(items: &[&str]) -> Result<Action, String> {
    parse(items.iter().map(OsString::from))
  }

  #[test]
  fn options_parse() {
    let Ok(Action::Run(parsed)) = arguments(&[
      "--output",
      "DP-1",
      "--save-only",
      "--path",
      "/tmp/x.png",
      "--trace",
      "--foreground",
    ]) else {
      panic!("not parsed");
    };
    assert_eq!(parsed.output, Some(Some("DP-1".into())));
    assert_eq!(parsed.action, Some(Finish::Save));
    assert_eq!(parsed.path, Some("/tmp/x.png".into()));
    assert!(parsed.trace && parsed.foreground && !parsed.timing);
    let Ok(Action::Run(parsed)) = arguments(&["--output", "--copy-only"])
    else {
      panic!("not parsed");
    };
    assert_eq!(parsed.output, Some(None));
    assert_eq!(parsed.action, Some(Finish::Copy));
    let Ok(Action::Run(parsed)) = arguments(&["--output", "--region"]) else {
      panic!("not parsed");
    };
    assert_eq!(parsed.output, None);
    assert_eq!(arguments(&["--help"]), Ok(Action::Help));
    assert_eq!(arguments(&["-V"]), Ok(Action::Version));
    assert!(arguments(&["--save-only", "--copy-only"]).is_err());
    assert!(arguments(&["--path"]).is_err());
    assert!(arguments(&["--bogus"]).is_err());
  }
}
