//! How `shingle-shot`, the annotating screenshot tool, saves and draws
//! (docs/design/screenshot.md). Shingle itself does not read it; Wayfire
//! has no screenshot tool, so a Wayfire import keeps the defaults and only
//! gains the Print binding (Decisions 9).

use serde::Deserialize;

use crate::{Binding, ConfigError, ShingleConfig};

/// The command a default Print binding runs.
pub const SCREENSHOT_COMMAND: &str = "shingle-shot";

/// What Enter does with the annotated region (`screenshot.action`).
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotAction {
  /// Copies the PNG to the clipboard and saves it.
  #[default]
  Both,
  /// Only copies.
  Copy,
  /// Only saves.
  Save,
}

impl ScreenshotAction {
  /// The name the config uses: `both`, `copy` or `save`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Both => "both",
      Self::Copy => "copy",
      Self::Save => "save",
    }
  }

  /// Whether the action copies.
  pub fn copies(self) -> bool {
    matches!(self, Self::Both | Self::Copy)
  }

  /// Whether the action saves.
  pub fn saves(self) -> bool {
    matches!(self, Self::Both | Self::Save)
  }
}

impl std::str::FromStr for ScreenshotAction {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    match text.trim() {
      "both" => Ok(Self::Both),
      "copy" => Ok(Self::Copy),
      "save" => Ok(Self::Save),
      other => Err(ConfigError::Invalid(format!(
        "screenshot.action must be both, copy or save, not {other:?}"
      ))),
    }
  }
}

/// The tool `shingle-shot` starts annotating with (`screenshot.tool`).
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotTool {
  /// Arrows.
  #[default]
  Arrow,
  /// Rectangle outlines.
  Box,
  /// Freehand strokes.
  Pen,
  /// Typed labels on a pill.
  Text,
  /// Wide translucent strokes.
  Highlighter,
  /// Pixelated boxes.
  Pixelate,
  /// Selecting, moving and resizing annotations.
  Move,
}

impl ScreenshotTool {
  /// Every tool, in the toolbar's order.
  pub const ALL: [Self; 7] = [
    Self::Move,
    Self::Pen,
    Self::Box,
    Self::Arrow,
    Self::Text,
    Self::Highlighter,
    Self::Pixelate,
  ];

  /// The name the config uses.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Arrow => "arrow",
      Self::Box => "box",
      Self::Pen => "pen",
      Self::Text => "text",
      Self::Highlighter => "highlighter",
      Self::Pixelate => "pixelate",
      Self::Move => "move",
    }
  }
}

impl std::str::FromStr for ScreenshotTool {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    let text = text.trim();
    Self::ALL
      .into_iter()
      .find(|tool| tool.as_str() == text)
      .ok_or_else(|| {
        ConfigError::Invalid(format!(
          "screenshot.tool must be arrow, box, pen, text, highlighter, \
           pixelate or move, not {text:?}"
        ))
      })
  }
}

/// The `screenshot` section.
#[derive(Clone, Debug, Deserialize, PartialEq, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenshotConfig {
  /// Where Ctrl+S saves; `~/` is the home directory. Empty (the default)
  /// is `$XDG_PICTURES_DIR/Screenshots`, else `~/Pictures/Screenshots`.
  pub directory: String,
  /// What Enter does; default `both`.
  pub action: ScreenshotAction,
  /// The tool once a region is chosen; default `arrow`.
  pub tool: ScreenshotTool,
  /// The first stroke width in logical pixels; 1–32; default 4.
  pub width: f64,
  /// The colour presets, keys 1 to 9 in order, `[r, g, b, a]`; 1–9 of
  /// them; default red, yellow, green, blue, white and black.
  pub colors: Vec<[f64; 4]>,
  /// How much the area outside the region is darkened, 0–1; default 0.45.
  pub dim: f64,
}

impl Default for ScreenshotConfig {
  fn default() -> Self {
    Self {
      directory: String::new(),
      action: ScreenshotAction::Both,
      tool: ScreenshotTool::Arrow,
      width: 4.0,
      colors: vec![
        [0.93, 0.2, 0.2, 1.0],
        [0.98, 0.8, 0.15, 1.0],
        [0.2, 0.78, 0.35, 1.0],
        [0.2, 0.5, 0.95, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
      ],
      dim: 0.45,
    }
  }
}

impl ScreenshotConfig {
  /// Checks the width, colours and dimming.
  pub fn validate(&self) -> Result<(), ConfigError> {
    let invalid = |message: &str| Err(ConfigError::Invalid(message.into()));
    if !self.width.is_finite() || !(1.0..=32.0).contains(&self.width) {
      return invalid("screenshot.width must be between 1 and 32");
    }
    if self.colors.is_empty() || self.colors.len() > 9 {
      return invalid("screenshot.colors must hold 1 to 9 colours");
    }
    let unit = |value: &f64| value.is_finite() && (0.0..=1.0).contains(value);
    if self
      .colors
      .iter()
      .flatten()
      .any(|component| !unit(component))
    {
      return invalid("screenshot.colors components must be between 0 and 1");
    }
    if !unit(&self.dim) {
      return invalid("screenshot.dim must be between 0 and 1");
    }
    Ok(())
  }
}

/// Whether `text` is a binding of the Print key, with any modifiers: its
/// key is `sysrq` (evdev's `KEY_SYSRQ`, which PC keyboards send for Print
/// Screen), `print` (`KEY_PRINT`) or the keysym `xkb:Print`.
pub fn binds_print(text: &str) -> bool {
  let Ok(binding) = Binding::try_from(text.to_owned()) else {
    return false;
  };
  binding.key == "sysrq"
    || binding.key == "print"
    || binding.key.eq_ignore_ascii_case("xkb:print")
}

/// Whether any binding of `config` uses the Print key: each of its
/// strings is tried as a binding, which finds bindings of every plugin,
/// commands and pointer bindings alike.
pub(crate) fn any_print_binding(config: &ShingleConfig) -> bool {
  fn walk(value: &serde_yaml::Value) -> bool {
    match value {
      serde_yaml::Value::String(text) => binds_print(text),
      serde_yaml::Value::Sequence(items) => items.iter().any(walk),
      serde_yaml::Value::Mapping(map) => map.values().any(walk),
      serde_yaml::Value::Tagged(tagged) => walk(&tagged.value),
      _ => false,
    }
  }
  serde_yaml::to_value(config).is_ok_and(|value| walk(&value))
}

/// Whether any binding of `config` is exactly `wanted`: the same key and
/// the same modifiers, in any order.
pub(crate) fn binds_exactly(config: &ShingleConfig, wanted: &Binding) -> bool {
  fn same(text: &str, wanted: &Binding) -> bool {
    Binding::try_from(text.to_owned()).is_ok_and(|binding| {
      binding.key == wanted.key
        && binding.modifiers.len() == wanted.modifiers.len()
        && wanted
          .modifiers
          .iter()
          .all(|modifier| binding.modifiers.contains(modifier))
    })
  }
  fn walk(value: &serde_yaml::Value, wanted: &Binding) -> bool {
    match value {
      serde_yaml::Value::String(text) => same(text, wanted),
      serde_yaml::Value::Sequence(items) => {
        items.iter().any(|item| walk(item, wanted))
      }
      serde_yaml::Value::Mapping(map) => {
        map.values().any(|item| walk(item, wanted))
      }
      serde_yaml::Value::Tagged(tagged) => walk(&tagged.value, wanted),
      _ => false,
    }
  }
  serde_yaml::to_value(config).is_ok_and(|value| walk(&value, wanted))
}

/// The second key of the region tool in a Wayfire import, for laptops
/// whose Print key is awkward: super+s, which the operator asked for
/// (2026-11-28) and which neither Wayfire's defaults nor its plugins bind.
pub fn super_s() -> Binding {
  Binding::new("s", vec![crate::Modifier::Super])
}

/// Adds super+s running [`SCREENSHOT_COMMAND`] to an imported `config`
/// unless one of its bindings is already super+s; returns whether it did.
pub(crate) fn add_super_s_binding(config: &mut ShingleConfig) -> bool {
  let binding = super_s();
  if binds_exactly(config, &binding) {
    return false;
  }
  config.commands.push(crate::CommandBinding {
    binding,
    command: SCREENSHOT_COMMAND.to_owned(),
    repeatable: false,
    on_release: false,
    always: false,
  });
  true
}

/// Adds Print running [`SCREENSHOT_COMMAND`] to an imported `config`
/// unless one of its bindings already uses Print; returns whether it did.
pub(crate) fn add_print_binding(config: &mut ShingleConfig) -> bool {
  if any_print_binding(config) {
    return false;
  }
  config.commands.push(crate::CommandBinding {
    binding: Binding::new("sysrq", Vec::new()),
    command: SCREENSHOT_COMMAND.to_owned(),
    repeatable: false,
    on_release: false,
    always: false,
  });
  true
}

#[cfg(test)]
mod tests {
  use crate::{ConfigFormat, ShingleConfig};

  use super::*;

  #[test]
  fn the_section_is_optional_and_partial() {
    let (config, _) = ShingleConfig::parse_with_warnings(
      "screenshot:\n  directory: ~/Shots\n  action: save\n  tool: pen\n  \
       width: 6\n",
      ConfigFormat::Yaml,
    )
    .unwrap();
    let screenshot = &config.screenshot;
    assert_eq!(screenshot.directory, "~/Shots");
    assert_eq!(screenshot.action, ScreenshotAction::Save);
    assert_eq!(screenshot.tool, ScreenshotTool::Pen);
    assert_eq!(screenshot.width, 6.0);
    assert_eq!(screenshot.colors.len(), 6);
    let (config, _) =
      ShingleConfig::parse_with_warnings("", ConfigFormat::Yaml).unwrap();
    assert_eq!(config.screenshot, ScreenshotConfig::default());
  }

  #[test]
  fn bad_values_are_refused() {
    for text in [
      "screenshot:\n  width: 0\n",
      "screenshot:\n  colors: []\n",
      "screenshot:\n  colors: [[2, 0, 0, 1]]\n",
      "screenshot:\n  dim: 1.5\n",
      "screenshot:\n  action: print\n",
      "screenshot:\n  tool: lasso\n",
      "screenshot:\n  colour: x\n",
    ] {
      assert!(
        ShingleConfig::parse_with_warnings(text, ConfigFormat::Yaml).is_err(),
        "{text}"
      );
    }
  }

  #[test]
  fn names_round_trip() {
    for tool in ScreenshotTool::ALL {
      assert_eq!(tool.as_str().parse::<ScreenshotTool>().ok(), Some(tool));
    }
    for action in [
      ScreenshotAction::Both,
      ScreenshotAction::Copy,
      ScreenshotAction::Save,
    ] {
      assert_eq!(
        action.as_str().parse::<ScreenshotAction>().ok(),
        Some(action)
      );
    }
    assert!(ScreenshotAction::Both.copies() && ScreenshotAction::Both.saves());
    assert!(!ScreenshotAction::Copy.saves());
    assert!(!ScreenshotAction::Save.copies());
    assert!("lasso".parse::<ScreenshotTool>().is_err());
  }

  #[test]
  fn print_bindings_are_recognised() {
    for text in ["sysrq", "print", "shift+sysrq", "super+print", "xkb:Print"] {
      assert!(binds_print(text), "{text}");
    }
    for text in ["p", "super+p", "printscreen x", "", "none", "foot"] {
      assert!(!binds_print(text), "{text}");
    }
  }

  #[test]
  fn the_sample_config_binds_print_to_the_region_tool() {
    let sample = include_str!("../../../data/shingle.yaml");
    let (config, _) =
      ShingleConfig::parse_with_warnings(sample, ConfigFormat::Yaml).unwrap();
    assert_eq!(config.screenshot, ScreenshotConfig::default());
    let shot = config
      .commands
      .iter()
      .find(|command| command.command == SCREENSHOT_COMMAND)
      .expect("a screenshot binding");
    assert_eq!(String::from(shot.binding.clone()), "sysrq");
  }

  #[test]
  fn a_wayfire_import_gains_super_s_unless_it_binds_super_s() {
    let shots = |ini: &str| {
      let (config, _) =
        ShingleConfig::parse_with_warnings(ini, ConfigFormat::Wayfire).unwrap();
      config
        .commands
        .iter()
        .filter(|command| command.command == SCREENSHOT_COMMAND)
        .map(|command| String::from(command.binding.clone()))
        .collect::<Vec<_>>()
    };
    let added =
      shots("[command]\nbinding_t = <super> KEY_ENTER\ncommand_t = foot\n");
    assert!(added.contains(&"super+s".to_owned()), "{added:?}");
    assert!(added.contains(&"sysrq".to_owned()), "{added:?}");
    let kept =
      shots("[command]\nbinding_s = <super> KEY_S\ncommand_s = slack\n");
    assert!(!kept.contains(&"super+s".to_owned()), "{kept:?}");
    // Another modifier is another binding.
    let other =
      shots("[command]\nbinding_s = <super> <shift> KEY_S\ncommand_s = x\n");
    assert!(other.contains(&"super+s".to_owned()), "{other:?}");
  }

  #[test]
  fn a_wayfire_import_gains_print_unless_it_binds_print() {
    let (config, _) = ShingleConfig::parse_with_warnings(
      "[command]\nbinding_term = <super> KEY_ENTER\ncommand_term = foot\n",
      ConfigFormat::Wayfire,
    )
    .unwrap();
    let shot = config
      .commands
      .iter()
      .find(|command| command.command == SCREENSHOT_COMMAND)
      .expect("Print added");
    assert_eq!(String::from(shot.binding.clone()), "sysrq");
    assert_eq!(config.screenshot, ScreenshotConfig::default());
    for ini in [
      "[command]\nbinding_shot = KEY_SYSRQ\ncommand_shot = grim\n",
      "[command]\nbinding_shot = <shift> KEY_SYSRQ\ncommand_shot = grim\n",
      "[command]\nbinding_shot = KEY_PRINT\ncommand_shot = grim\n",
    ] {
      let (config, _) =
        ShingleConfig::parse_with_warnings(ini, ConfigFormat::Wayfire).unwrap();
      let commands = config
        .commands
        .iter()
        .map(|command| command.command.as_str())
        .collect::<Vec<_>>();
      // Only super+s and Ctrl+Alt+Delete running the power menu are
      // added, which these files leave free.
      assert_eq!(
        commands,
        ["grim", "shingle-shot", "shingle-launcher --power"],
        "{ini}"
      );
    }
  }
}
