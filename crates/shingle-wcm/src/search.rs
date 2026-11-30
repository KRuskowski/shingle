//! The search field: finds any setting by its label, YAML key or
//! description, and pages and bindings by name (docs/design/wcm.md,
//! "Search").

use crate::schema::{self, Page};

/// Where a result jumps to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
  /// A setting row, by key.
  Setting(String),
  /// A page.
  Page(Page),
  /// A binding row of the Keys page, by its id.
  Binding(String),
  /// Another row of a page, by its row id.
  Row(Page, String),
}

/// One searchable thing.
#[derive(Clone, Debug)]
pub struct Item {
  /// Where it jumps to.
  pub target: Target,
  /// The page it is on.
  pub page: Page,
  /// Its label.
  pub title: String,
  /// Page and section, shown under the title.
  pub path: String,
  /// The YAML key or binding, searched and shown dimmed.
  pub key: String,
  /// Its description, searched but not shown.
  pub help: String,
}

/// Every page and setting, with `extra` items such as bindings.
pub fn index(extra: impl IntoIterator<Item = Item>) -> Vec<Item> {
  let mut items = Page::ALL
    .into_iter()
    .map(|page| Item {
      target: Target::Page(page),
      page,
      title: page.title().to_owned(),
      path: "Page".to_owned(),
      key: page.name().to_owned(),
      help: page.summary().to_owned(),
    })
    .collect::<Vec<_>>();
  items.extend(schema::all().map(|(section, setting)| Item {
    target: Target::Setting(setting.key.to_owned()),
    page: section.page,
    title: setting.label.to_owned(),
    path: format!("{} › {}", section.page.title(), section.title),
    key: setting.key.to_owned(),
    help: setting.help.to_owned(),
  }));
  items.extend(extra);
  items
}

/// How well `item` matches the lower-case `words`: `None` unless every
/// word is in its title, path, key or description. Title matches weigh
/// most, the start of the title more still, then the key and section,
/// then the description.
pub fn score(item: &Item, words: &[String]) -> Option<u32> {
  let title = item.title.to_lowercase();
  let key = item.key.to_lowercase().replace(['_', '.'], " ");
  let raw_key = item.key.to_lowercase();
  let path = item.path.to_lowercase();
  let help = item.help.to_lowercase();
  let mut total = 0;
  for word in words {
    let in_title = title
      .split(|character: char| !character.is_alphanumeric())
      .any(|part| part.starts_with(word.as_str()));
    total += if title.starts_with(word.as_str()) {
      100
    } else if in_title {
      60
    } else if title.contains(word.as_str()) {
      40
    } else if key.contains(word.as_str()) || raw_key.contains(word.as_str()) {
      30
    } else if path.contains(word.as_str()) {
      20
    } else if help.contains(word.as_str()) {
      10
    } else {
      return None;
    };
  }
  Some(total)
}

/// The items matching `query`, best first and otherwise in page order;
/// none for an empty query.
pub fn search<'a>(items: &'a [Item], query: &str) -> Vec<&'a Item> {
  let words = query
    .split_whitespace()
    .map(str::to_lowercase)
    .collect::<Vec<_>>();
  if words.is_empty() {
    return Vec::new();
  }
  let mut hits = items
    .iter()
    .enumerate()
    .filter_map(|(order, item)| {
      score(item, &words).map(|score| (score, order, item))
    })
    .collect::<Vec<_>>();
  hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
  hits.into_iter().map(|(_, _, item)| item).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn first(items: &[Item], query: &str) -> Option<Target> {
    search(items, query).first().map(|item| item.target.clone())
  }

  #[test]
  fn finds_settings_by_label_key_and_description() {
    let items = index([]);
    let setting = |key: &str| Some(Target::Setting(key.to_owned()));
    assert_eq!(first(&items, "between tiles"), setting("tiling.gaps.inner"));
    assert_eq!(first(&items, "gaps.inner"), setting("tiling.gaps.inner"));
    assert_eq!(first(&items, "gaps inner"), setting("tiling.gaps.inner"));
    assert_eq!(
      first(&items, "inactive_brightness"),
      setting("expo.inactive_brightness")
    );
    // Only in the description.
    assert_eq!(
      first(&items, "flatpak"),
      setting("security_context.privileged_protocols")
    );
    assert_eq!(
      first(&items, "Monitors"),
      Some(Target::Page(Page::Monitors))
    );
    assert!(search(&items, "").is_empty());
    assert!(search(&items, "zzzz-nothing").is_empty());
  }

  #[test]
  fn every_word_must_match_and_titles_win() {
    let items = index([Item {
      target: Target::Binding("keybindings.close".into()),
      page: Page::Keys,
      title: "Close the focused window".into(),
      path: "Keys › Windows".into(),
      key: "super+q".into(),
      help: String::new(),
    }]);
    assert_eq!(
      first(&items, "close focused"),
      Some(Target::Binding("keybindings.close".into()))
    );
    assert_eq!(
      first(&items, "super+q"),
      Some(Target::Binding("keybindings.close".into()))
    );
    let hits = search(&items, "gap");
    assert!(hits.len() > 3);
    // Titles that start with the word come before descriptions.
    let position = |key: &str| {
      hits
        .iter()
        .position(|item| item.key == key)
        .unwrap_or(usize::MAX)
    };
    assert!(position("vswitch.gap") < position("tiling.minimum_extent"));
  }
}
