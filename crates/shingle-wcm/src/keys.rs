//! Every binding of the config, grouped by area with its action in
//! words, the conflicts between them, and the chords the recorder makes
//! of key presses (docs/design/wcm.md, "Keys").
//!
//! A binding is addressed by its YAML key, such as
//! `keybindings.close` or `commands.2.binding`, so that it is changed
//! with [`crate::value::set`] like any setting.

use serde_yaml::Value;
use shingle_config::{Binding, Modifier, ShingleConfig};

use crate::value;

/// Where a binding belongs on the Keys page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Area {
  /// Window actions.
  Windows,
  /// Moving focus.
  Focus,
  /// Moving and resizing tiles.
  Tiles,
  /// Snapping into slots.
  Snapping,
  /// Workspaces.
  Workspaces,
  /// Overviews and the shell menu.
  Overviews,
  /// Outputs and workspace sets.
  Outputs,
  /// Effects.
  Effects,
  /// Locking, idle, reloading and quitting.
  Session,
  /// Mouse buttons with modifiers.
  Pointer,
  /// `commands`.
  Commands,
}

impl Area {
  /// Every area in page order.
  pub const ALL: [Self; 11] = [
    Self::Windows,
    Self::Focus,
    Self::Tiles,
    Self::Snapping,
    Self::Workspaces,
    Self::Overviews,
    Self::Outputs,
    Self::Effects,
    Self::Session,
    Self::Pointer,
    Self::Commands,
  ];

  /// The heading.
  pub fn title(self) -> &'static str {
    match self {
      Self::Windows => "Windows",
      Self::Focus => "Focus",
      Self::Tiles => "Tiles",
      Self::Snapping => "Snapping",
      Self::Workspaces => "Workspaces",
      Self::Overviews => "Overviews",
      Self::Outputs => "Outputs and workspace sets",
      Self::Effects => "Effects",
      Self::Session => "Session",
      Self::Pointer => "Mouse",
      Self::Commands => "Commands",
    }
  }
}

/// One binding.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
  /// Its YAML key.
  pub id: String,
  /// Its area.
  pub area: Area,
  /// What it does, in words.
  pub action: String,
  /// The binding.
  pub binding: Binding,
}

impl Entry {
  /// Whether it is a mouse button binding, which is typed rather than
  /// recorded.
  pub fn is_pointer(&self) -> bool {
    self.area == Area::Pointer
  }
}

/// The fixed bindings of `keybindings`: field, area and action.
const KEYBINDINGS: &[(&str, Area, &str)] = &[
  ("close", Area::Windows, "Close the window"),
  ("toggle_fullscreen", Area::Windows, "Fullscreen"),
  ("toggle_maximized", Area::Windows, "Maximize"),
  ("minimize", Area::Windows, "Minimize"),
  ("toggle_tiling", Area::Windows, "Float or tile the window"),
  (
    "toggle_sticky",
    Area::Windows,
    "Show the window on every workspace",
  ),
  (
    "always_on_top",
    Area::Windows,
    "Keep the window above others",
  ),
  (
    "always_on_bottom",
    Area::Windows,
    "Keep the window below others",
  ),
  ("bring_to_front", Area::Windows, "Raise the window"),
  ("send_to_back", Area::Windows, "Lower the window"),
  ("show_desktop", Area::Windows, "Show the desktop"),
  ("focus_left", Area::Focus, "Focus the tile on the left"),
  ("focus_right", Area::Focus, "Focus the tile on the right"),
  ("focus_up", Area::Focus, "Focus the tile above"),
  ("focus_down", Area::Focus, "Focus the tile below"),
  ("focus_next", Area::Focus, "Switch windows (thumbnails)"),
  ("focus_previous", Area::Focus, "Switch windows backwards"),
  (
    "fast_switcher_next",
    Area::Focus,
    "Quick switch to the next window",
  ),
  (
    "fast_switcher_previous",
    Area::Focus,
    "Quick switch to the previous window",
  ),
  (
    "break_grab",
    Area::Focus,
    "Take the keys back from a window that holds them",
  ),
  ("move_left", Area::Tiles, "Move the tile left"),
  ("move_right", Area::Tiles, "Move the tile right"),
  ("move_up", Area::Tiles, "Move the tile up"),
  ("move_down", Area::Tiles, "Move the tile down"),
  ("resize_left", Area::Tiles, "Resize the tile to the left"),
  ("resize_right", Area::Tiles, "Resize the tile to the right"),
  ("resize_up", Area::Tiles, "Resize the tile upwards"),
  ("resize_down", Area::Tiles, "Resize the tile downwards"),
  ("workspace_next", Area::Workspaces, "Next workspace"),
  ("workspace_previous", Area::Workspaces, "Previous workspace"),
  ("workspace_up", Area::Workspaces, "Workspace above"),
  ("workspace_down", Area::Workspaces, "Workspace below"),
  ("workspace_last", Area::Workspaces, "Last workspace"),
  (
    "workspace_move_next",
    Area::Workspaces,
    "Take the window to the next workspace",
  ),
  (
    "workspace_move_previous",
    Area::Workspaces,
    "Take the window to the previous workspace",
  ),
  (
    "workspace_move_up",
    Area::Workspaces,
    "Take the window to the workspace above",
  ),
  (
    "workspace_move_down",
    Area::Workspaces,
    "Take the window to the workspace below",
  ),
  (
    "workspace_move_last",
    Area::Workspaces,
    "Take the window to the last workspace",
  ),
  (
    "workspace_send_next",
    Area::Workspaces,
    "Send the window to the next workspace",
  ),
  (
    "workspace_send_previous",
    Area::Workspaces,
    "Send the window to the previous workspace",
  ),
  (
    "workspace_send_up",
    Area::Workspaces,
    "Send the window to the workspace above",
  ),
  (
    "workspace_send_down",
    Area::Workspaces,
    "Send the window to the workspace below",
  ),
  (
    "workspace_send_last",
    Area::Workspaces,
    "Send the window to the last workspace",
  ),
  ("scale_toggle", Area::Overviews, "Window overview"),
  (
    "scale_toggle_all",
    Area::Overviews,
    "Window overview of every workspace",
  ),
  ("expo_toggle", Area::Overviews, "Workspace overview (Expo)"),
  ("toggle_menu", Area::Overviews, "Open the shell menu"),
  ("invert_toggle", Area::Effects, "Invert the colours"),
  ("wrot_reset_one", Area::Effects, "Straighten the window"),
  ("wrot_reset", Area::Effects, "Straighten every window"),
  ("lock", Area::Session, "Lock the session"),
  ("idle_toggle", Area::Session, "Turn idle timeouts on or off"),
  ("reload", Area::Session, "Reload the configuration"),
  ("quit", Area::Session, "Quit Shingle"),
];

/// The snapping slots, each a list of which WCM edits the first.
const SLOTS: &[(&str, &str)] = &[
  ("grid_slot_top_left", "Snap to the top left"),
  ("grid_slot_top", "Snap to the top half"),
  ("grid_slot_top_right", "Snap to the top right"),
  ("grid_slot_left", "Snap to the left half"),
  ("grid_slot_center", "Snap to the whole output"),
  ("grid_slot_right", "Snap to the right half"),
  ("grid_slot_bottom_left", "Snap to the bottom left"),
  ("grid_slot_bottom", "Snap to the bottom half"),
  ("grid_slot_bottom_right", "Snap to the bottom right"),
  ("grid_restore", "Unsnap"),
];

const OSWITCH: &[(&str, &str)] = &[
  ("next_output", "Focus the next output"),
  ("prev_output", "Focus the previous output"),
  ("next_output_with_win", "Take the window to the next output"),
  (
    "prev_output_with_win",
    "Take the window to the previous output",
  ),
  ("left_output", "Focus the output on the left"),
  ("right_output", "Focus the output on the right"),
  ("above_output", "Focus the output above"),
  ("below_output", "Focus the output below"),
];

const POINTER: &[(&str, &str)] = &[
  ("move_button", "Drag to move or reorder"),
  ("resize_button", "Drag to resize"),
  (
    "resize_preserve_aspect_button",
    "Drag to resize keeping the shape",
  ),
  ("wrot_activate", "Drag to rotate"),
];

/// A binding of the YAML `tree` at `key`, if there is one.
fn binding_at(tree: &Value, key: &str) -> Option<Binding> {
  let text = value::get(tree, key)?.as_str()?;
  Binding::try_from(text.to_owned()).ok()
}

/// Every binding of `config`, in area order.
pub fn inventory(config: &ShingleConfig) -> Vec<Entry> {
  let tree = value::tree(config);
  let mut entries = Vec::new();
  let mut push =
    |id: String, area: Area, action: String, entries: &mut Vec<Entry>| {
      if let Some(binding) = binding_at(&tree, &id) {
        entries.push(Entry {
          id,
          area,
          action,
          binding,
        });
      }
    };
  for (field, area, action) in KEYBINDINGS {
    push(
      format!("keybindings.{field}"),
      *area,
      (*action).to_owned(),
      &mut entries,
    );
  }
  for index in 0..config.keybindings.close_alternatives.len() {
    push(
      format!("keybindings.close_alternatives.{index}"),
      Area::Windows,
      "Close the window (another key)".to_owned(),
      &mut entries,
    );
  }
  for (field, action) in SLOTS {
    let key = format!("keybindings.{field}.0");
    if value::get(&tree, &key).is_some() {
      push(key, Area::Snapping, (*action).to_owned(), &mut entries);
    } else {
      // An empty list: shown unbound, recorded as its first item.
      entries.push(Entry {
        id: key,
        area: Area::Snapping,
        action: (*action).to_owned(),
        binding: Binding::disabled(),
      });
    }
  }
  for index in 0..config.keybindings.workspace_switch.len() {
    push(
      format!("keybindings.workspace_switch.{index}"),
      Area::Workspaces,
      format!("Go to workspace {}", index + 1),
      &mut entries,
    );
  }
  for index in 0..config.keybindings.workspace_move.len() {
    push(
      format!("keybindings.workspace_move.{index}"),
      Area::Workspaces,
      format!("Send the window to workspace {}", index + 1),
      &mut entries,
    );
  }
  for (list, words) in [
    ("workspace_bindings", "Go to workspace"),
    ("workspace_bindings_win", "Take the window to workspace"),
    ("bindings_win", "Send the window to workspace"),
  ] {
    let items = match list {
      "workspace_bindings" => &config.vswitch.workspace_bindings,
      "workspace_bindings_win" => &config.vswitch.workspace_bindings_win,
      _ => &config.vswitch.bindings_win,
    };
    for (index, item) in items.iter().enumerate() {
      push(
        format!("vswitch.{list}.{index}.binding"),
        Area::Workspaces,
        format!("{words} {}", item.workspace),
        &mut entries,
      );
    }
  }
  for (index, item) in config.expo.workspace_bindings.iter().enumerate() {
    push(
      format!("expo.workspace_bindings.{index}.binding"),
      Area::Overviews,
      format!("In Expo, pick workspace {}", item.workspace),
      &mut entries,
    );
  }
  for (field, action) in OSWITCH {
    push(
      format!("oswitch.{field}"),
      Area::Outputs,
      (*action).to_owned(),
      &mut entries,
    );
  }
  for (index, item) in config.wsets.wsets_bindings.iter().enumerate() {
    push(
      format!("wsets.wsets_bindings.{index}.binding"),
      Area::Outputs,
      format!("Show workspace set {}", item.wset),
      &mut entries,
    );
  }
  for (index, item) in config.wsets.send_window_bindings.iter().enumerate() {
    push(
      format!("wsets.send_window_bindings.{index}.binding"),
      Area::Outputs,
      format!("Send the window to workspace set {}", item.wset),
      &mut entries,
    );
  }
  for (field, action) in POINTER {
    push(
      format!("pointer.{field}"),
      Area::Pointer,
      (*action).to_owned(),
      &mut entries,
    );
  }
  for (index, command) in config.commands.iter().enumerate() {
    let shown = if command.command.trim().is_empty() {
      "Run nothing yet".to_owned()
    } else {
      format!("Run {}", command.command.trim())
    };
    push(
      format!("commands.{index}.binding"),
      Area::Commands,
      shown,
      &mut entries,
    );
  }
  entries
}

/// A binding's identity for conflicts: its key and its modifiers in a
/// fixed order; `None` when it is off.
pub fn chord(binding: &Binding) -> Option<(String, Vec<u8>)> {
  if binding.key.is_empty() && binding.modifiers.is_empty() {
    return None;
  }
  let mut modifiers = binding
    .modifiers
    .iter()
    .map(|modifier| match modifier {
      Modifier::Super => 0,
      Modifier::Control => 1,
      Modifier::Alt => 2,
      Modifier::Shift => 3,
    })
    .collect::<Vec<_>>();
  modifiers.sort_unstable();
  modifiers.dedup();
  Some((binding.key.to_lowercase(), modifiers))
}

/// The ids of every other entry bound to the same chord as `id`.
pub fn conflicts_of<'a>(entries: &'a [Entry], id: &str) -> Vec<&'a Entry> {
  let Some(entry) = entries.iter().find(|entry| entry.id == id) else {
    return Vec::new();
  };
  let Some(mine) = chord(&entry.binding) else {
    return Vec::new();
  };
  entries
    .iter()
    .filter(|other| {
      other.id != id && chord(&other.binding).as_ref() == Some(&mine)
    })
    .collect()
}

/// Groups of two or more entries bound to the same chord, in inventory
/// order.
pub fn conflicts(entries: &[Entry]) -> Vec<Vec<&Entry>> {
  let mut groups: Vec<Vec<&Entry>> = Vec::new();
  for entry in entries {
    let Some(mine) = chord(&entry.binding) else {
      continue;
    };
    match groups
      .iter_mut()
      .find(|group| chord(&group[0].binding).as_ref() == Some(&mine))
    {
      Some(group) => group.push(entry),
      None => groups.push(vec![entry]),
    }
  }
  groups.retain(|group| group.len() > 1);
  groups
}

/// A binding as people read it: `Super + Shift + Q`, `Off`.
pub fn describe(binding: &Binding) -> String {
  if binding.key.is_empty() && binding.modifiers.is_empty() {
    return "Off".to_owned();
  }
  let mut parts = binding
    .modifiers
    .iter()
    .map(|modifier| match modifier {
      Modifier::Super => "Super",
      Modifier::Control => "Ctrl",
      Modifier::Alt => "Alt",
      Modifier::Shift => "Shift",
    })
    .map(str::to_owned)
    .collect::<Vec<_>>();
  if !binding.key.is_empty() {
    parts.push(key_label(&binding.key));
  }
  parts.join(" + ")
}

/// A key name as people read it: `q` is `Q`, `btn_left` is `Left
/// button`, `xkb:Print` is `Print`.
pub fn key_label(key: &str) -> String {
  if let Some(symbol) = key.strip_prefix("xkb:") {
    return symbol.to_owned();
  }
  let named = match key {
    "btn_left" => "Left button",
    "btn_right" => "Right button",
    "btn_middle" => "Middle button",
    "btn_side" => "Side button",
    "btn_extra" => "Extra button",
    "enter" => "Enter",
    "escape" => "Esc",
    "space" => "Space",
    "tab" => "Tab",
    "backspace" => "Backspace",
    "leftbrace" => "[",
    "rightbrace" => "]",
    "semicolon" => ";",
    "apostrophe" => "'",
    "grave" => "`",
    "backslash" => "\\",
    "comma" => ",",
    "dot" => ".",
    "slash" => "/",
    "minus" => "-",
    "equal" => "=",
    "sysrq" => "Print",
    _ => "",
  };
  if !named.is_empty() {
    return named.to_owned();
  }
  let mut characters = key.chars();
  match characters.next() {
    Some(first) => {
      first.to_uppercase().collect::<String>() + characters.as_str()
    }
    None => String::new(),
  }
}

/// Whether evdev key `code` is a modifier, which alone does not finish
/// a recording.
pub fn is_modifier_code(code: u32) -> bool {
  // KEY_LEFTCTRL, KEY_LEFTSHIFT, KEY_RIGHTSHIFT, KEY_LEFTALT,
  // KEY_RIGHTCTRL, KEY_RIGHTALT, KEY_LEFTMETA, KEY_RIGHTMETA.
  matches!(code, 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126)
}

/// What the recorder makes of evdev key `code` pressed with
/// `modifiers` held: `None` for a modifier alone or a code without a
/// name.
pub fn recorded(code: u32, modifiers: &[Modifier]) -> Option<Binding> {
  if is_modifier_code(code) {
    return None;
  }
  let name = shingle_config::key_names::key_name(code)?;
  Some(Binding::new(name, modifiers.to_vec()))
}

#[cfg(test)]
mod tests {
  use shingle_config::CommandBinding;

  use super::*;

  #[test]
  fn every_fixed_binding_is_listed_once() {
    let config = ShingleConfig::default();
    let entries = inventory(&config);
    for (field, _, _) in KEYBINDINGS {
      let id = format!("keybindings.{field}");
      assert_eq!(
        entries.iter().filter(|entry| entry.id == id).count(),
        1,
        "{id}"
      );
    }
    let mut ids = entries.iter().map(|entry| &entry.id).collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), entries.len());
    assert_eq!(
      entries
        .iter()
        .filter(|entry| entry.id.starts_with("keybindings.workspace_switch."))
        .count(),
      10
    );
    // Every id can be written back as it is.
    for entry in &entries {
      let text = String::from(entry.binding.clone());
      value::set(&config, &entry.id, Value::String(text))
        .unwrap_or_else(|error| panic!("{}: {error}", entry.id));
    }
    // Shingle's own field list and this one agree.
    let fields = match value::get(&value::tree(&config), "keybindings") {
      Some(Value::Mapping(map)) => map.len(),
      _ => 0,
    };
    let lists = ["close_alternatives", "workspace_switch", "workspace_move"];
    assert_eq!(fields, KEYBINDINGS.len() + SLOTS.len() + lists.len());
  }

  #[test]
  fn a_command_on_a_plugins_key_is_a_conflict() {
    let mut config = ShingleConfig::default();
    config.keybindings.reload =
      Binding::try_from("super+r".to_owned()).unwrap();
    config.commands.push(CommandBinding {
      binding: Binding::try_from("super+r".to_owned()).unwrap(),
      command: "rofi -show run".into(),
      repeatable: false,
      on_release: false,
      always: false,
    });
    let entries = inventory(&config);
    let groups = conflicts(&entries);
    let group = groups
      .iter()
      .find(|group| group.iter().any(|entry| entry.id == "commands.0.binding"))
      .expect("the command conflicts");
    assert!(group.iter().any(|entry| entry.id == "keybindings.reload"));
    let others = conflicts_of(&entries, "commands.0.binding");
    assert!(
      others
        .iter()
        .any(|other| other.action == "Reload the configuration")
    );
    assert_eq!(
      entries.last().unwrap().action,
      "Run rofi -show run",
      "commands come last with their command"
    );
    // Modifier order does not matter; disabled bindings never conflict.
    let a = Binding::try_from("shift+super+x".to_owned()).unwrap();
    let b = Binding::try_from("super+shift+x".to_owned()).unwrap();
    assert_eq!(chord(&a), chord(&b));
    assert_eq!(chord(&Binding::disabled()), None);
  }

  #[test]
  fn the_recorder_names_keys_as_shingle_does() {
    let binding = recorded(19, &[Modifier::Super, Modifier::Shift]).unwrap();
    assert_eq!(String::from(binding.clone()), "super+shift+r");
    assert_eq!(describe(&binding), "Super + Shift + R");
    assert_eq!(recorded(125, &[Modifier::Super]), None);
    assert_eq!(
      String::from(recorded(28, &[]).unwrap()),
      "enter",
      "no modifier is allowed for keys such as Print"
    );
    assert_eq!(describe(&Binding::disabled()), "Off");
    assert_eq!(key_label("btn_left"), "Left button");
    assert_eq!(key_label("xkb:Print"), "Print");
    assert_eq!(key_label("f11"), "F11");
  }
}
