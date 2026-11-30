//! The Status & log page: what Shingle made of its config file, and its
//! recent messages with the errors picked out (docs/design/wcm.md,
//! "Log").

use std::time::{SystemTime, UNIX_EPOCH};

use gloomy_core::{Align, Widget};

use super::{
  Ctx, card,
  controls::{fit_text, link, segmented},
  kit::{Boxed, fill, icon, label, paragraph, sized_label},
  page_title, stack,
};
use crate::{app::LogLine, schema::Page, theme};

/// How many messages the page shows.
const SHOWN: usize = 80;

/// Whether a message reads as an error or warning.
pub fn is_problem(text: &str) -> bool {
  let lower = text.to_lowercase();
  [
    "error", "fail", "cannot", "can't", "refus", "invalid", "panic", "warn",
    "unknown", "denied", "lost",
  ]
  .iter()
  .any(|word| lower.contains(word))
}

/// "12 s ago", "3 min ago", "2 h ago" for a time `seconds` since the
/// epoch, at `now`.
pub fn ago(seconds: f64, now: f64) -> String {
  let age = (now - seconds).max(0.0);
  if age < 60.0 {
    format!("{} s ago", age as u64)
  } else if age < 3600.0 {
    format!("{} min ago", (age / 60.0) as u64)
  } else if age < 86400.0 {
    format!("{} h ago", (age / 3600.0) as u64)
  } else {
    format!("{} d ago", (age / 86400.0) as u64)
  }
}

/// The page.
pub fn page(ctx: &Ctx) -> Widget {
  let app = ctx.app;
  let inner = ctx.column - 32.0;
  let mut parts = vec![page_title(ctx, Page::Log)];
  parts.push(heading(ctx, "Configuration", None));
  let mut rows = Vec::new();
  let row = |name: &str, value: Widget| {
    Boxed::row()
      .width(ctx.column)
      .padding(16.0)
      .spacing(16.0)
      .align(Align::Start)
      .child(sized_label(name, theme::BODY, theme::text(), 180.0))
      .child(value)
      .build()
  };
  let value_width = inner - 196.0;
  let text =
    |text: &str, color| paragraph(ctx.m, text, theme::BODY, color, value_width);
  match &app.shingle_status {
    None => {
      rows.push(row(
        "Shingle",
        text(
          "WCM cannot reach Shingle over IPC, so it checks the file \
           itself.",
          theme::dim(),
        ),
      ));
      let (checked, color) = if !app.document.destination.exists() {
        (
          "Not written yet; Shingle starts from its defaults".to_owned(),
          theme::dim(),
        )
      } else {
        match app.document.check_written() {
          None => ("Shingle would read it".to_owned(), theme::text()),
          Some(error) => (error, theme::error()),
        }
      };
      rows.push(row("This file", text(&checked, color)));
    }
    Some(status) => {
      let path = status.path.as_ref().map_or_else(
        || "none yet".to_owned(),
        |path| path.display().to_string(),
      );
      rows.push(row("File Shingle reads", text(&path, theme::text())));
      let (outcome, color) = match &status.error {
        None if status.generation == 0 => {
          ("Not read yet".to_owned(), theme::dim())
        }
        None => ("Applied".to_owned(), theme::text()),
        Some(error) => (format!("Refused: {error}"), theme::error()),
      };
      rows.push(row("Last load", text(&outcome, color)));
      rows.push(row(
        "Loads",
        text(
          &format!(
            "{} since Shingle started; reloading when the file changes is \
             {}",
            status.generation,
            if app.config.behavior.auto_reload {
              "on"
            } else {
              "off"
            }
          ),
          theme::dim(),
        ),
      ));
      let warnings = if status.warnings.is_empty() {
        text("None", theme::dim())
      } else {
        Boxed::column()
          .width(value_width)
          .spacing(4.0)
          .children(status.warnings.iter().map(|warning| {
            paragraph(
              ctx.m,
              warning,
              theme::SMALL + 0.5,
              theme::warning(),
              value_width,
            )
          }))
          .build()
      };
      rows.push(row("Warnings", warnings));
    }
  }
  parts.push(card(ctx, rows));
  parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  // Shingle's messages.
  let options = [
    ("problems".to_owned(), "Problems".to_owned()),
    ("all".to_owned(), "Everything".to_owned()),
  ];
  let filter = segmented(
    ctx,
    "log-filter",
    "messages",
    &options,
    Some(if app.log_problems_only {
      "problems"
    } else {
      "all"
    }),
    220.0,
  );
  parts.push(heading(ctx, "Shingle's messages", Some(filter)));
  match &app.log {
    None => parts.push(paragraph(
      ctx.m,
      "Shingle's messages show here when WCM can reach it over IPC and \
       Shingle has shingle/log.",
      theme::SMALL + 0.5,
      theme::dim(),
      ctx.column,
    )),
    Some(lines) => {
      let shown = lines
        .iter()
        .rev()
        .filter(|line| !app.log_problems_only || is_problem(&line.text))
        .take(SHOWN)
        .collect::<Vec<_>>();
      if shown.is_empty() {
        parts.push(paragraph(
          ctx.m,
          if app.log_problems_only {
            "No errors or warnings lately."
          } else {
            "Shingle has said nothing lately."
          },
          theme::SMALL + 0.5,
          theme::dim(),
          ctx.column,
        ));
      } else {
        let now = SystemTime::now()
          .duration_since(UNIX_EPOCH)
          .map_or(0.0, |since| since.as_secs_f64());
        parts.push(card(
          ctx,
          shown
            .into_iter()
            .map(|line| message(ctx, line, now))
            .collect(),
        ));
      }
    }
  }
  stack(ctx, parts)
}

/// A heading with "Read again" and `extra` on the right.
fn heading(ctx: &Ctx, title: &str, extra: Option<Widget>) -> Widget {
  let mut row = Boxed::row()
    .width(ctx.column)
    .height(40.0)
    .child(Boxed::row().width(2.0).height(1.0).build())
    .child(label(ctx.m, title, theme::BODY - 0.5, theme::dim()))
    .child(fill());
  if let Some(extra) = extra {
    row = row.child(extra);
  } else if ctx.app.ipc.is_some() {
    row = row.child(link(ctx, "refresh-log", "refresh-cw", "Read again"));
  }
  row.build()
}

/// One message: its age, and its text in red when it is a problem.
fn message(ctx: &Ctx, line: &LogLine, now: f64) -> Widget {
  let inner = ctx.column - 28.0;
  let problem = is_problem(&line.text);
  let color = if problem {
    theme::error()
  } else {
    theme::text()
  };
  let text_width = inner - 110.0 - 24.0;
  Boxed::row()
    .width(ctx.column)
    .padding(14.0)
    .spacing(12.0)
    .align(Align::Start)
    .child(if problem {
      icon("triangle-alert", 14, theme::error())
    } else {
      icon("info", 14, theme::faint())
    })
    .child(sized_label(
      &ago(line.time, now),
      theme::SMALL,
      theme::dim(),
      110.0,
    ))
    .child(paragraph(
      ctx.m,
      &fit_text(ctx, &line.text, theme::SMALL + 0.5, text_width * 3.0),
      theme::SMALL + 0.5,
      color,
      text_width,
    ))
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn problems_are_picked_out_and_ages_read_well() {
    assert!(is_problem("shingle: config reload failed: bad"));
    assert!(is_problem("shingle: cannot open the card"));
    assert!(!is_problem("shingle: output DP-1 placed at 0,0"));
    assert_eq!(ago(100.0, 112.5), "12 s ago");
    assert_eq!(ago(0.0, 600.0), "10 min ago");
    assert_eq!(ago(0.0, 7300.0), "2 h ago");
    assert_eq!(ago(0.0, 200000.0), "2 d ago");
    assert_eq!(ago(10.0, 5.0), "0 s ago");
  }
}
