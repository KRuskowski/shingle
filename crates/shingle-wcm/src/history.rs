//! Undo and redo of applied changes (docs/design/wcm.md, "Live apply").
//!
//! Each entry keeps the whole config from before a change: it is small,
//! and a snapshot can never disagree with what was saved.

use shingle_config::ShingleConfig;

/// The most changes kept.
const LIMIT: usize = 200;

/// One applied change.
#[derive(Clone, Debug)]
struct Entry {
  /// The config before the change.
  before: ShingleConfig,
  /// What changed, for the status line.
  label: String,
  /// The key a following change of the same key merges into, such as
  /// the steps of one slider drag.
  merge_key: Option<String>,
}

/// The undo and redo stacks.
#[derive(Clone, Debug, Default)]
pub struct History {
  undo: Vec<Entry>,
  redo: Vec<Entry>,
}

impl History {
  /// Records a change away from `before`. With `merge_key` equal to the
  /// last change's, it joins that change, so one drag undoes at once.
  /// Any new change drops what could be redone.
  pub fn record(
    &mut self,
    before: &ShingleConfig,
    label: impl Into<String>,
    merge_key: Option<&str>,
  ) {
    self.redo.clear();
    if merge_key.is_some()
      && self
        .undo
        .last()
        .is_some_and(|last| last.merge_key.as_deref() == merge_key)
    {
      return;
    }
    self.undo.push(Entry {
      before: before.clone(),
      label: label.into(),
      merge_key: merge_key.map(str::to_owned),
    });
    if self.undo.len() > LIMIT {
      self.undo.remove(0);
    }
  }

  /// Ends merging: the next change starts its own entry even with the
  /// same key.
  pub fn seal(&mut self) {
    if let Some(last) = self.undo.last_mut() {
      last.merge_key = None;
    }
  }

  /// The config before the last change, and its label; `current` can
  /// then be redone.
  pub fn undo(
    &mut self,
    current: &ShingleConfig,
  ) -> Option<(ShingleConfig, String)> {
    let entry = self.undo.pop()?;
    self.redo.push(Entry {
      before: current.clone(),
      label: entry.label.clone(),
      merge_key: None,
    });
    Some((entry.before, entry.label))
  }

  /// The config the last undo went back from, and its label.
  pub fn redo(
    &mut self,
    current: &ShingleConfig,
  ) -> Option<(ShingleConfig, String)> {
    let entry = self.redo.pop()?;
    self.undo.push(Entry {
      before: current.clone(),
      label: entry.label.clone(),
      merge_key: None,
    });
    Some((entry.before, entry.label))
  }

  /// Whether there is something to undo.
  pub fn can_undo(&self) -> bool {
    !self.undo.is_empty()
  }

  /// Whether there is something to redo.
  pub fn can_redo(&self) -> bool {
    !self.redo.is_empty()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn with_gap(gap: u32) -> ShingleConfig {
    let mut config = ShingleConfig::default();
    config.tiling.gaps.inner = gap;
    config
  }

  #[test]
  fn undo_and_redo_walk_the_changes() {
    let mut history = History::default();
    assert!(!history.can_undo() && !history.can_redo());
    history.record(&with_gap(1), "gap 2", None);
    history.record(&with_gap(2), "gap 3", None);
    let (config, label) = history.undo(&with_gap(3)).unwrap();
    assert_eq!((config.tiling.gaps.inner, label.as_str()), (2, "gap 3"));
    let (config, _) = history.undo(&config).unwrap();
    assert_eq!(config.tiling.gaps.inner, 1);
    assert!(history.undo(&config).is_none());
    let (config, _) = history.redo(&config).unwrap();
    assert_eq!(config.tiling.gaps.inner, 2);
    let (config, _) = history.redo(&config).unwrap();
    assert_eq!(config.tiling.gaps.inner, 3);
    assert!(history.redo(&config).is_none());
  }

  #[test]
  fn a_new_change_drops_redo_and_drags_merge_until_sealed() {
    let mut history = History::default();
    history.record(&with_gap(1), "gap", Some("tiling.gaps.inner"));
    history.record(&with_gap(2), "gap", Some("tiling.gaps.inner"));
    history.record(&with_gap(3), "gap", Some("tiling.gaps.inner"));
    let (config, _) = history.undo(&with_gap(4)).unwrap();
    assert_eq!(config.tiling.gaps.inner, 1, "one drag undoes at once");
    assert!(!history.can_undo());
    history.record(&config, "gap", Some("tiling.gaps.inner"));
    assert!(!history.can_redo(), "a change drops redo");
    history.seal();
    history.record(&with_gap(5), "gap", Some("tiling.gaps.inner"));
    history.undo(&with_gap(6)).unwrap();
    assert!(history.can_undo(), "sealed drags stay apart");
  }

  #[test]
  fn the_oldest_changes_fall_off() {
    let mut history = History::default();
    for gap in 0..(LIMIT as u32 + 5) {
      history.record(&with_gap(gap), "gap", None);
    }
    let mut config = with_gap(9999);
    let mut steps = 0;
    while let Some((before, _)) = history.undo(&config) {
      config = before;
      steps += 1;
    }
    assert_eq!(steps, LIMIT);
    assert_eq!(config.tiling.gaps.inner, 5);
  }
}
