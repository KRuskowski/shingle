//! Shingle's recent messages, for IPC `shingle/log`: what it printed to
//! standard error lately, so that WCM can show errors without a
//! terminal (docs/design/wcm.md, "Log").
//!
//! [`report!`](crate::report) prints a line as `eprintln!` does and
//! keeps it here; the last [`KEPT`] lines are kept. Output of the
//! programs Shingle starts is not, nor are the opt-in traces.
//!
//! Once [`enable_timestamps`] has run, as the native backend does, each
//! printed line starts with the local wall-clock time to the millisecond
//! and the seconds since that call ([`stamp`]), so that a log read after
//! the fact shows where the time went. The other backends print lines
//! as they are, which the test harnesses parse.

use std::{
  collections::VecDeque,
  sync::{Mutex, OnceLock},
  time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

/// How many messages are kept.
pub const KEPT: usize = 200;

/// One message.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
  /// When it was reported, in seconds since the Unix epoch.
  pub time: f64,
  /// Its text, one line.
  pub text: String,
}

static MESSAGES: Mutex<VecDeque<Message>> = Mutex::new(VecDeque::new());

/// When [`enable_timestamps`] first ran.
static STAMPS_SINCE: OnceLock<Instant> = OnceLock::new();

/// Puts a timestamp on every line printed from now on ([`stamp`]); the
/// seconds count from the first call.
pub fn enable_timestamps() {
  STAMPS_SINCE.get_or_init(Instant::now);
}

/// `line` with the current timestamp in front, once
/// [`enable_timestamps`] has run, else `line` as it is.
pub fn stamp(line: &str) -> String {
  match STAMPS_SINCE.get() {
    Some(since) => stamped(&wall_clock(), since.elapsed(), line),
    None => line.to_owned(),
  }
}

/// The local time now as `YYYY-MM-DD HH:MM:SS.mmm`; UTC when the system
/// time zone cannot be read.
fn wall_clock() -> String {
  jiff::Zoned::now()
    .strftime("%Y-%m-%d %H:%M:%S%.3f")
    .to_string()
}

/// `line` after the wall-clock time `wall` and `since`, the time since
/// timestamps were turned on, in seconds to the millisecond:
/// `2026-12-05 18:49:27.123 +12.345 shingle: ...`.
pub fn stamped(wall: &str, since: Duration, line: &str) -> String {
  format!(
    "{wall} +{}.{:03} {line}",
    since.as_secs(),
    since.subsec_millis()
  )
}

/// Keeps `text`, a line per line of it.
pub fn record(text: &str) {
  let time = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0.0, |since| since.as_secs_f64());
  // A poisoned lock still holds the messages; a panic elsewhere must not
  // silence them.
  let mut messages = MESSAGES
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  for line in text.lines().filter(|line| !line.trim().is_empty()) {
    if messages.len() == KEPT {
      messages.pop_front();
    }
    messages.push_back(Message {
      time,
      text: line.to_owned(),
    });
  }
}

/// The messages kept, oldest first.
pub fn recent() -> Vec<Message> {
  MESSAGES
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
    .iter()
    .cloned()
    .collect()
}

/// The `shingle/log` reply: `messages`, each with `time` and `text`.
pub fn to_json(messages: &[Message]) -> Value {
  json!({
    "messages": messages
      .iter()
      .map(|message| json!({"time": message.time, "text": message.text}))
      .collect::<Vec<_>>(),
  })
}

/// Prints a line to standard error, as `eprintln!` does but with a
/// timestamp once [`enable_timestamps`] has run, and keeps it for
/// `shingle/log`.
#[macro_export]
macro_rules! report {
  ($($argument:tt)*) => {{
    let line = format!($($argument)*);
    eprintln!("{}", $crate::messages::stamp(&line));
    $crate::messages::record(&line);
  }};
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stamp_has_the_wall_clock_and_the_seconds_since_the_start() {
    assert_eq!(
      stamped(
        "2026-12-05 18:49:27.123",
        Duration::from_millis(38_005),
        "shingle: x"
      ),
      "2026-12-05 18:49:27.123 +38.005 shingle: x"
    );
    assert_eq!(stamped("w", Duration::from_micros(1500), "y"), "w +0.001 y");
  }

  #[test]
  fn the_wall_clock_has_milliseconds() {
    let wall = wall_clock();
    // YYYY-MM-DD HH:MM:SS.mmm
    assert_eq!(wall.len(), 23, "{wall}");
    assert_eq!(&wall[10..11], " ");
    assert_eq!(&wall[19..20], ".");
  }

  #[test]
  fn messages_are_kept_a_line_each_and_the_oldest_go() {
    let marker = format!("marker {:?}", std::thread::current().id());
    crate::report!("shingle: {marker} first\nsecond line");
    let kept = recent();
    let ours = kept
      .iter()
      .filter(|message| message.text.contains(&marker))
      .count();
    assert_eq!(ours, 1);
    assert!(kept.iter().any(|message| message.text == "second line"));
    for index in 0..KEPT {
      record(&format!("filler {index}"));
    }
    let kept = recent();
    assert!(kept.len() <= KEPT);
    assert!(!kept.iter().any(|message| message.text.contains(&marker)));
    let reply = to_json(&kept[kept.len() - 1..]);
    assert!(reply["messages"][0]["text"].as_str().is_some());
    assert!(reply["messages"][0]["time"].as_f64().unwrap() > 1.0e9);
  }
}
