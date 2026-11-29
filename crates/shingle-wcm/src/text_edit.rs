//! A one-line text field's buffer and caret.

/// What a key does to a text field.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
  /// Typed text.
  Insert(String),
  /// Backspace.
  Backspace,
  /// Delete.
  Delete,
  /// Left arrow.
  Left,
  /// Right arrow.
  Right,
  /// Home.
  Home,
  /// End.
  End,
  /// Ctrl+A.
  SelectAll,
  /// Ctrl+Backspace: the word before the caret.
  DeleteWord,
}

/// A text field being edited.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEdit {
  /// The text.
  pub text: String,
  /// The caret, in characters from the start.
  pub caret: usize,
  /// Whether everything is selected, so that typing replaces it.
  pub all_selected: bool,
}

impl TextEdit {
  /// A field holding `text` with the caret at its end and everything
  /// selected, as a field is when it takes focus.
  pub fn new(text: &str) -> Self {
    Self {
      text: text.to_owned(),
      caret: text.chars().count(),
      all_selected: !text.is_empty(),
    }
  }

  fn byte(&self, caret: usize) -> usize {
    self
      .text
      .char_indices()
      .nth(caret)
      .map_or(self.text.len(), |(index, _)| index)
  }

  /// The text before the caret, for placing it.
  pub fn before_caret(&self) -> &str {
    &self.text[..self.byte(self.caret)]
  }

  /// Applies `edit`; returns whether the text changed.
  pub fn apply(&mut self, edit: Edit) -> bool {
    let length = self.text.chars().count();
    if self.all_selected {
      self.all_selected = false;
      match edit {
        Edit::Insert(_) | Edit::Backspace | Edit::Delete | Edit::DeleteWord => {
          self.text.clear();
          self.caret = 0;
          if let Edit::Insert(text) = edit {
            self.apply(Edit::Insert(text));
            return true;
          }
          return length > 0;
        }
        Edit::Left | Edit::Home => {
          self.caret = 0;
          return false;
        }
        _ => {}
      }
    }
    match edit {
      Edit::Insert(text) => {
        let text = text
          .chars()
          .filter(|character| !character.is_control())
          .collect::<String>();
        if text.is_empty() {
          return false;
        }
        let at = self.byte(self.caret);
        self.text.insert_str(at, &text);
        self.caret += text.chars().count();
        true
      }
      Edit::Backspace if self.caret > 0 => {
        let at = self.byte(self.caret - 1);
        self.text.remove(at);
        self.caret -= 1;
        true
      }
      Edit::Delete if self.caret < length => {
        let at = self.byte(self.caret);
        self.text.remove(at);
        true
      }
      Edit::DeleteWord if self.caret > 0 => {
        let before = self.before_caret().to_owned();
        let trimmed = before.trim_end();
        let start = trimmed
          .rfind(char::is_whitespace)
          .map_or(0, |index| index + 1);
        let removed = before[start..].chars().count();
        let end = self.byte(self.caret);
        self.text.replace_range(start..end, "");
        self.caret -= removed;
        removed > 0
      }
      Edit::Left => {
        self.caret = self.caret.saturating_sub(1);
        false
      }
      Edit::Right => {
        self.caret = (self.caret + 1).min(length);
        false
      }
      Edit::Home => {
        self.caret = 0;
        false
      }
      Edit::End => {
        self.caret = length;
        false
      }
      Edit::SelectAll => {
        self.all_selected = !self.text.is_empty();
        self.caret = length;
        false
      }
      _ => false,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn typing_replaces_the_selection_then_edits_at_the_caret() {
    let mut field = TextEdit::new("20");
    assert!(field.all_selected);
    assert!(field.apply(Edit::Insert("1".into())));
    assert_eq!(field.text, "1");
    field.apply(Edit::Insert("25".into()));
    assert_eq!((field.text.as_str(), field.caret), ("125", 3));
    field.apply(Edit::Left);
    field.apply(Edit::Backspace);
    assert_eq!((field.text.as_str(), field.caret), ("15", 1));
    field.apply(Edit::Delete);
    assert_eq!(field.text, "1");
    field.apply(Edit::Home);
    field.apply(Edit::Insert("ä".into()));
    assert_eq!((field.text.as_str(), field.before_caret()), ("ä1", "ä"));
    field.apply(Edit::End);
    assert!(!field.apply(Edit::Delete));
  }

  #[test]
  fn words_are_deleted_and_control_characters_dropped() {
    let mut field = TextEdit::new("rofi -show run");
    field.apply(Edit::End);
    field.apply(Edit::DeleteWord);
    assert_eq!(field.text, "rofi -show ");
    field.apply(Edit::DeleteWord);
    assert_eq!(field.text, "rofi ");
    assert!(!field.apply(Edit::Insert("\u{8}\r".into())));
    field.apply(Edit::SelectAll);
    field.apply(Edit::Backspace);
    assert_eq!(field.text, "");
    assert_eq!(TextEdit::new(""), TextEdit::default());
  }
}
