//! Reading and writing one setting by its YAML key (docs/design/wcm.md,
//! "Settings as data").
//!
//! The config is serialized to a YAML tree, the value at the key is
//! replaced and the tree is read back with Shingle's own strict
//! deserializer and [`ShingleConfig::validate`], so WCM accepts exactly
//! what Shingle accepts and reports the reason Shingle would give.

use serde_yaml::{Mapping, Value};
use shingle_config::ShingleConfig;

use crate::schema::{Editor, Unit};

/// The config as a YAML tree.
pub fn tree(config: &ShingleConfig) -> Value {
  serde_yaml::to_value(config).unwrap_or(Value::Null)
}

/// The value at the dot-separated `key` of `tree`; a part that is a
/// number indexes a list.
pub fn get<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
  key.split('.').try_fold(tree, |node, part| match node {
    Value::Mapping(map) => map.get(part),
    Value::Sequence(list) => list.get(part.parse::<usize>().ok()?),
    _ => None,
  })
}

/// The value of `key` in `config`, cloned.
pub fn read(config: &ShingleConfig, key: &str) -> Option<Value> {
  get(&tree(config), key).cloned()
}

/// Puts `value` at `key` in `tree`, creating mappings on the way; an
/// index one past a list's end appends.
fn put(tree: &mut Value, key: &str, value: Value) -> Result<(), String> {
  let mut parts = key.split('.').peekable();
  let mut node = tree;
  while let Some(part) = parts.next() {
    let last = parts.peek().is_none();
    node = match node {
      Value::Mapping(map) => {
        let name = Value::String(part.to_owned());
        if last {
          map.insert(name, value);
          return Ok(());
        }
        map
          .entry(name)
          .or_insert_with(|| Value::Mapping(Mapping::new()))
      }
      Value::Sequence(list) => {
        let index = part
          .parse::<usize>()
          .map_err(|_| format!("{key}: {part} is not an index"))?;
        if index == list.len() {
          list.push(Value::Null);
        }
        let slot = list
          .get_mut(index)
          .ok_or_else(|| format!("{key}: no item {index}"))?;
        if last {
          *slot = value;
          return Ok(());
        }
        slot
      }
      _ => return Err(format!("{key}: {part} is inside a plain value")),
    };
  }
  Ok(())
}

/// The config with `key` set to `value`, read back and validated as
/// Shingle reads its file; the error says why Shingle would refuse it.
pub fn set(
  config: &ShingleConfig,
  key: &str,
  value: Value,
) -> Result<ShingleConfig, String> {
  let mut tree = tree(config);
  put(&mut tree, key, value)?;
  from_tree(tree, config)
}

/// The config `tree` holds, validated, with `like`'s fields that YAML
/// does not carry.
pub fn from_tree(
  tree: Value,
  like: &ShingleConfig,
) -> Result<ShingleConfig, String> {
  let mut config: ShingleConfig =
    serde_yaml::from_value(tree).map_err(|error| clean(&error.to_string()))?;
  config.format = like.format;
  config.wayfire_values = like.wayfire_values.clone();
  config
    .validate()
    .map_err(|error| clean(&error.to_string()))?;
  Ok(config)
}

/// A serde or validation message without its position, which means
/// nothing in a tree that never was a file.
pub fn clean(message: &str) -> String {
  let message = match message.find(" at line ") {
    Some(index) => &message[..index],
    None => message,
  };
  message
    .strip_prefix("invalid config: ")
    .unwrap_or(message)
    .to_owned()
}

/// The config with `key` set to what the text `text` means for
/// `editor`: a number (in the editor's shown unit), a colour, a path
/// that is `null` when empty, a list, or a scalar tried first as a
/// string and then as YAML (`true`, `lazy`).
pub fn set_text(
  config: &ShingleConfig,
  key: &str,
  editor: Editor,
  text: &str,
) -> Result<ShingleConfig, String> {
  let text = text.trim();
  let current = read(config, key).unwrap_or(Value::Null);
  let value = match editor {
    Editor::Slider { unit, .. } | Editor::Number { unit } => {
      number(text, unit, &current)?
    }
    Editor::Duration { .. } => number(text, Unit::Ms, &current)?,
    Editor::Optional { .. } if text.is_empty() => Value::Null,
    Editor::Optional { unit, whole, .. } => {
      let like = if whole {
        Value::Number(0.into())
      } else {
        Value::Number(0.5.into())
      };
      number(text, unit, &like)?
    }
    // An empty colour unsets one that may be unset; Shingle refuses it
    // for the others.
    Editor::Color if text.is_empty() => Value::Null,
    Editor::Color => color(text)?,
    Editor::Colors => Value::Sequence(
      text
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(color)
        .collect::<Result<_, _>>()?,
    ),
    Editor::Path(_) if text.is_empty() => Value::Null,
    Editor::Bindings => Value::Sequence(
      text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| Value::String(part.to_owned()))
        .collect(),
    ),
    _ => Value::String(text.to_owned()),
  };
  match set(config, key, value.clone()) {
    Ok(config) => Ok(config),
    Err(error) if matches!(value, Value::String(_)) => {
      let scalar: Value =
        serde_yaml::from_str(text).map_err(|_| error.clone())?;
      if matches!(scalar, Value::String(_)) {
        return Err(error);
      }
      set(config, key, scalar).map_err(|_| error)
    }
    Err(error) => Err(error),
  }
}

/// A typed number as the stored value: whole when the current value is
/// whole, divided by 100 for percentages.
fn number(text: &str, unit: Unit, current: &Value) -> Result<Value, String> {
  let shown: f64 = text
    .trim_end_matches(unit.suffix())
    .trim()
    .parse()
    .map_err(|_| format!("{text:?} is not a number"))?;
  if !shown.is_finite() {
    return Err(format!("{text:?} is not a number"));
  }
  let stored = unit.stored(shown);
  let whole = matches!(current, Value::Number(number) if !number.is_f64());
  if whole {
    if stored.fract().abs() > 1e-9 {
      return Err(format!("{text} is not a whole number"));
    }
    let rounded = stored.round();
    return Ok(if rounded < 0.0 {
      Value::Number((rounded as i64).into())
    } else {
      Value::Number((rounded as u64).into())
    });
  }
  Ok(Value::Number(stored.into()))
}

/// A colour typed as hex or `R G B A` as the stored list.
fn color(text: &str) -> Result<Value, String> {
  let rgba = shingle_config::parse_color(text).map_err(|error| {
    format!("{text:?} is not a colour: use #RRGGBB or #RRGGBBAA ({error})")
  })?;
  Ok(Value::Sequence(
    rgba
      .iter()
      .map(|&part| Value::Number(part.into()))
      .collect(),
  ))
}

/// A number as a float, if `value` is one.
pub fn as_f64(value: &Value) -> Option<f64> {
  match value {
    Value::Number(number) => number.as_f64(),
    _ => None,
  }
}

/// A colour list as RGBA, if `value` is one.
pub fn as_rgba(value: &Value) -> Option<[f64; 4]> {
  let Value::Sequence(list) = value else {
    return None;
  };
  let parts = list.iter().map(as_f64).collect::<Option<Vec<_>>>()?;
  parts.try_into().ok()
}

/// `#RRGGBB`, or `#RRGGBBAA` when not opaque.
pub fn hex(rgba: [f64; 4]) -> String {
  let byte = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
  let [r, g, b, a] = rgba.map(byte);
  if a == 255 {
    format!("#{r:02X}{g:02X}{b:02X}")
  } else {
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
  }
}

/// A shown number without needless digits: `0.35`, `20`, `-1`.
pub fn format_number(value: f64) -> String {
  if value.fract().abs() < 1e-9 && value.abs() < 1e15 {
    return format!("{}", value.round() as i64);
  }
  let text = format!("{value:.4}");
  text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What a text field shows for `value` under `editor`.
pub fn text(value: &Value, editor: Editor) -> String {
  match (editor, value) {
    (Editor::Slider { unit, .. } | Editor::Number { unit }, value) => {
      as_f64(value)
        .map_or_else(String::new, |number| format_number(unit.shown(number)))
    }
    (Editor::Duration { .. }, value) => {
      as_f64(value).map_or_else(String::new, format_number)
    }
    (Editor::Optional { unit, .. }, value) => as_f64(value)
      .map_or_else(String::new, |number| format_number(unit.shown(number))),
    (Editor::Color, value) => as_rgba(value).map(hex).unwrap_or_default(),
    (Editor::Colors, Value::Sequence(list)) => list
      .iter()
      .filter_map(as_rgba)
      .map(hex)
      .collect::<Vec<_>>()
      .join("; "),
    (Editor::Bindings, Value::Sequence(list)) => list
      .iter()
      .filter_map(Value::as_str)
      .collect::<Vec<_>>()
      .join(", "),
    (_, Value::String(text)) => text.clone(),
    (_, Value::Bool(value)) => value.to_string(),
    (_, Value::Number(number)) => number.to_string(),
    (_, Value::Null) => String::new(),
    (_, other) => serde_yaml::to_string(other)
      .unwrap_or_default()
      .trim()
      .to_owned(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::schema::{self, Editor};

  #[test]
  fn every_setting_key_exists_and_round_trips_its_text() {
    let config = ShingleConfig::default();
    let tree = tree(&config);
    for (_, setting) in schema::all() {
      let optional =
        matches!(setting.editor, Editor::Path(_) | Editor::Optional { .. });
      let value = match get(&tree, setting.key) {
        Some(value) => value,
        // Unset optional values are left out of the YAML.
        None if optional => &Value::Null,
        None => panic!("{} is not in the config", setting.key),
      };
      if let Some(easing) = match setting.editor {
        Editor::Duration { easing, .. } => easing,
        _ => None,
      } {
        assert!(get(&tree, easing).is_some(), "{easing} is missing");
      }
      if setting.editor == Editor::Switch {
        assert!(value.is_bool(), "{} is not a boolean", setting.key);
        continue;
      }
      let shown = text(value, setting.editor);
      let again = set_text(&config, setting.key, setting.editor, &shown)
        .unwrap_or_else(|error| panic!("{}: {shown:?}: {error}", setting.key));
      let after = get(&super::tree(&again), setting.key)
        .cloned()
        .or(optional.then_some(Value::Null));
      if matches!(setting.editor, Editor::Color | Editor::Colors) {
        // Hex has 8 bits a channel; the text must survive.
        let after = after.unwrap_or(Value::Null);
        assert_eq!(text(&after, setting.editor), shown, "{}", setting.key);
      } else {
        assert_eq!(
          after.as_ref(),
          Some(value),
          "{} changed after a round trip of {shown:?}",
          setting.key
        );
      }
    }
  }

  #[test]
  fn numbers_follow_the_unit_and_stay_whole() {
    let config = ShingleConfig::default();
    let editor = schema::find("tiling.gaps.inner").unwrap().1.editor;
    let changed = set_text(&config, "tiling.gaps.inner", editor, "12").unwrap();
    assert_eq!(changed.tiling.gaps.inner, 12);
    let error =
      set_text(&config, "tiling.gaps.inner", editor, "1.5").unwrap_err();
    assert!(error.contains("whole"), "{error}");
    let error =
      set_text(&config, "tiling.gaps.inner", editor, "wide").unwrap_err();
    assert!(error.contains("not a number"), "{error}");
    let error =
      set_text(&config, "tiling.gaps.inner", editor, "-3").unwrap_err();
    assert!(!error.contains(" at line "), "{error}");
    let percent = schema::find("expo.inactive_brightness").unwrap().1.editor;
    let changed =
      set_text(&config, "expo.inactive_brightness", percent, "40 %").unwrap();
    assert!((changed.expo.inactive_brightness - 0.4).abs() < 1e-6);
    assert_eq!(text(&Value::from(0.4), percent), "40");
  }

  #[test]
  fn validation_refuses_what_shingle_refuses() {
    let config = ShingleConfig::default();
    let width = schema::find("focus.highlight.width").unwrap().1.editor;
    let error =
      set_text(&config, "focus.highlight.width", width, "0").unwrap_err();
    assert!(error.contains("focus.highlight.width"), "{error}");
    let style = schema::find("focus.highlight.style").unwrap().1.editor;
    assert!(set_text(&config, "focus.highlight.style", style, "spin").is_err());
  }

  #[test]
  fn scalars_fall_back_to_yaml_and_paths_to_null() {
    let config = ShingleConfig::default();
    let mode = schema::find("xwayland.mode").unwrap().1.editor;
    let eager = set_text(&config, "xwayland.mode", mode, "true").unwrap();
    assert_eq!(eager.xwayland.mode, shingle_config::XwaylandMode::Eager);
    let lazy = set_text(&eager, "xwayland.mode", mode, "lazy").unwrap();
    assert_eq!(lazy.xwayland.mode, shingle_config::XwaylandMode::Lazy);
    assert_eq!(text(&read(&eager, "xwayland.mode").unwrap(), mode), "true");
    let wrap = schema::find("workspaces.wraparound").unwrap().1.editor;
    let wrapped = set_text(&config, "workspaces.wraparound", wrap, "true");
    assert_eq!(wrapped.unwrap().workspaces.wraparound, "true");
    let path = schema::find("session.path").unwrap().1.editor;
    let set = set_text(&config, "session.path", path, "/s.json").unwrap();
    assert_eq!(set.session.path, Some("/s.json".into()));
    let unset = set_text(&set, "session.path", path, " ").unwrap();
    assert_eq!(unset.session.path, None);
    let scale = schema::find("clock_widget.clock_scale").unwrap().1.editor;
    let set_scale =
      set_text(&config, "clock_widget.clock_scale", scale, "0.4").unwrap();
    assert_eq!(set_scale.clock_widget.clock_scale, Some(0.4));
    assert!(set_text(&config, "clock_widget.clock_scale", scale, "5").is_err());
    let idle = schema::find("idle.dpms_seconds").unwrap().1.editor;
    let on = set_text(&config, "idle.dpms_seconds", idle, "300").unwrap();
    assert_eq!(on.idle.dpms_seconds, Some(300));
    let off = set_text(&on, "idle.dpms_seconds", idle, "").unwrap();
    assert_eq!(off.idle.dpms_seconds, None);
  }

  #[test]
  fn colours_are_hex_and_lists_split() {
    let config = ShingleConfig::default();
    let changed =
      set_text(&config, "background_color", Editor::Color, "#336699").unwrap();
    assert_eq!(hex(changed.background_color), "#336699");
    assert_eq!(hex([1.0, 0.0, 0.0, 0.5]), "#FF000080");
    assert!(
      set_text(&config, "background_color", Editor::Color, "#12").is_err()
    );
    // The clock's colour may be unset; the others may not.
    let green = set_text(
      &config,
      "clock_widget.clock_color",
      Editor::Color,
      "#B5E853",
    )
    .unwrap();
    assert_eq!(
      green.clock_widget.clock_color.map(hex).as_deref(),
      Some("#B5E853")
    );
    let unset =
      set_text(&green, "clock_widget.clock_color", Editor::Color, "").unwrap();
    assert_eq!(unset.clock_widget.clock_color, None);
    assert!(set_text(&config, "background_color", Editor::Color, "").is_err());
    assert!(
      crate::schema::COLOR_FALLBACKS
        .iter()
        .all(|(key, other)| read(&config, key).is_some()
          && read(&config, other).is_some())
    );
    let colours = set_text(
      &config,
      "screenshot.colors",
      Editor::Colors,
      "#ff0000; #0000ff;",
    )
    .unwrap();
    assert_eq!(colours.screenshot.colors.len(), 2);
    let buttons = set_text(
      &config,
      "focus.buttons",
      Editor::Bindings,
      "btn_left, btn_right",
    )
    .unwrap();
    assert_eq!(buttons.focus.buttons.len(), 2);
  }

  #[test]
  fn list_items_are_set_by_index_and_appended() {
    let config = ShingleConfig::default();
    let changed = set(
      &config,
      "keybindings.grid_slot_top.0",
      Value::String("super+kp8".into()),
    )
    .unwrap();
    assert_eq!(
      String::from(changed.keybindings.grid_slot_top[0].clone()),
      "super+kp8"
    );
    assert!(set(&config, "keybindings.grid_slot_top.7", Value::Null).is_err());
    assert_eq!(format_number(0.35), "0.35");
    assert_eq!(format_number(20.0), "20");
    assert_eq!(format_number(-1.0), "-1");
  }
}
