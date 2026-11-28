//! Screenshots of every output, taken with wlr-screencopy before the lock
//! is asked for, as swaylock-effects' `--screenshots` does: once the
//! lock is pending, the compositor shows no client any more
//! (docs/design/lock-screen.md). The protocol client is
//! crates/shingle-screenshot, which shingle-launcher shares.

use std::{collections::HashMap, time::Duration};

pub use shingle_screenshot::Screenshot;
use shingle_screenshot::{Capture, Outcome};
use wayland_client::{Connection, globals::GlobalList};

/// Captures every `wl_output` in `globals` without the cursor, waiting at
/// most `timeout` for all of them; returns the screenshots by the
/// output's global name. Outputs that fail or run out of time are left
/// out, and so is everything when the compositor has no screencopy.
pub fn capture_outputs(
  connection: &Connection,
  globals: &GlobalList,
  timeout: Duration,
) -> HashMap<u32, Screenshot> {
  let mut capture = match Capture::new(connection, globals) {
    Ok(capture) => capture,
    Err(error) => {
      eprintln!("shingle-lock: warning: no screenshot, {error}");
      return HashMap::new();
    }
  };
  let outputs = capture.bind_outputs(globals);
  capture.request(&outputs);
  let outcomes = capture.wait(timeout);
  if outcomes
    .values()
    .any(|finished| finished.outcome == Outcome::TimedOut)
  {
    eprintln!("shingle-lock: not every output was captured in time");
  }
  outcomes
    .into_iter()
    .filter_map(|(global, finished)| {
      let name = finished.name.as_deref().unwrap_or("unnamed");
      match finished.outcome {
        Outcome::Captured(shot) => return Some((global, shot)),
        Outcome::TimedOut => eprintln!(
          "shingle-lock: warning: output {global} ({name}) was not captured \
           within {} ms",
          timeout.as_millis()
        ),
        Outcome::Failed => eprintln!(
          "shingle-lock: warning: the capture of output {global} ({name}) \
           failed"
        ),
      }
      None
    })
    .collect()
}
