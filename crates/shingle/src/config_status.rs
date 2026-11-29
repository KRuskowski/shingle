//! What Shingle made of its config file the last time it read it, for
//! IPC `shingle/config-status`: WCM saves a change and then shows
//! whether Shingle reloaded it or why not (docs/design/wcm.md,
//! "Live apply").

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The outcome of the last load of the config file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigStatus {
  /// The file read, made absolute when it could be; `None` before the
  /// first load is recorded.
  pub path: Option<PathBuf>,
  /// How many loads were recorded: 1 after start-up, one more after
  /// each reload attempt, failed ones included.
  pub generation: u64,
  /// Why the last load failed, as Shingle printed it; `None` when it
  /// was applied.
  pub error: Option<String>,
  /// The warnings of the last applied load, one line each.
  pub warnings: Vec<String>,
}

impl ConfigStatus {
  /// Records one more load of `path`: applied with `warnings`, or failed
  /// with `error`, which keeps the warnings of the load still in effect.
  pub fn record(&mut self, path: &Path, outcome: Result<Vec<String>, String>) {
    self.path =
      Some(std::path::absolute(path).unwrap_or_else(|_| path.to_owned()));
    self.generation += 1;
    match outcome {
      Ok(warnings) => {
        self.error = None;
        self.warnings = warnings;
      }
      Err(error) => self.error = Some(error),
    }
  }

  /// The IPC reply: `path` (or null), `generation`, `loaded` (whether
  /// the last load was applied), `last-error` (or null; not `error`,
  /// which marks a failed request in Wayfire IPC) and `warnings`.
  pub fn to_json(&self) -> Value {
    json!({
      "path": self.path.as_ref().map(|path| path.display().to_string()),
      "generation": self.generation,
      "loaded": self.error.is_none() && self.generation > 0,
      "last-error": self.error,
      "warnings": self.warnings,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn loads_count_up_and_a_failure_keeps_the_applied_warnings() {
    let mut status = ConfigStatus::default();
    assert_eq!(status.to_json()["loaded"], false);
    assert_eq!(status.to_json()["path"], Value::Null);
    status.record(Path::new("/c/shingle.yaml"), Ok(vec!["line 1: x".into()]));
    let reply = status.to_json();
    assert_eq!(reply["generation"], 1);
    assert_eq!(reply["loaded"], true);
    assert_eq!(reply["path"], "/c/shingle.yaml");
    assert_eq!(reply["last-error"], Value::Null);
    status.record(Path::new("/c/shingle.yaml"), Err("bad gap".into()));
    let reply = status.to_json();
    assert_eq!(reply["generation"], 2);
    assert_eq!(reply["loaded"], false);
    assert_eq!(reply["last-error"], "bad gap");
    assert_eq!(reply["warnings"], json!(["line 1: x"]));
    status.record(Path::new("/c/shingle.yaml"), Ok(Vec::new()));
    assert_eq!(status.to_json()["loaded"], true);
    assert_eq!(status.to_json()["warnings"], json!([]));
  }
}
