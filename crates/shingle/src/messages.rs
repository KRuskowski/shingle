//! Shingle's recent messages, for IPC `shingle/log`: what it printed to
//! standard error lately, so that WCM can show errors without a
//! terminal (docs/design/wcm.md, "Log").
//!
//! [`report!`](crate::report) prints a line as `eprintln!` does and
//! keeps it here; the last [`KEPT`] lines are kept. Output of the
//! programs Shingle starts is not, nor are the opt-in traces.

use std::{
  collections::VecDeque,
  sync::Mutex,
  time::{SystemTime, UNIX_EPOCH},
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

/// Prints a line to standard error, as `eprintln!` does, and keeps it
/// for `shingle/log`.
#[macro_export]
macro_rules! report {
  ($($argument:tt)*) => {{
    let line = format!($($argument)*);
    eprintln!("{line}");
    $crate::messages::record(&line);
  }};
}

#[cfg(test)]
mod tests {
  use super::*;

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
