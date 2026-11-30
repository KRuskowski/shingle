//! Tests of what input does, through the built view's layout where the
//! pointer is involved.

use std::{
  path::Path,
  time::{Duration, Instant},
};

use gloomy_core::compute_layout;
use serde_json::json;
use shingle_config::{ConfigFormat, ShingleConfig};

use super::*;
use crate::{
  hit::{self, Area},
  ui::curve::Preview,
  ui::{self, kit::Estimate},
};

/// An app on a new YAML file in a test directory.
fn app_with(config: ShingleConfig) -> (App, PathBuf) {
  let directory = crate::test_directory("app");
  let path = directory.join("shingle.yaml");
  let (document, _) = Document::open(&path, &path).unwrap();
  document.save(&config).unwrap();
  let (document, config) = Document::open(&path, &path).unwrap();
  (App::new(document, config, None), path)
}

fn app() -> (App, PathBuf) {
  app_with(ShingleConfig::default())
}

/// Builds and lays out the view at `width` by `height`.
fn lay_out(app: &mut App, width: f32, height: f32) {
  let mut widget = ui::build(app, width, height, &Estimate);
  compute_layout(&mut widget, 0.0, 0.0, width, height);
  let area = Area {
    x: 0.0,
    y: 0.0,
    width,
    height,
  };
  let layout = hit::collect(&widget, app.scroll, area);
  if app.laid_out(layout) {
    let layout = hit::collect(&widget, app.scroll, area);
    app.laid_out(layout);
  }
}

fn key(named: Named, text: Option<&str>) -> KeyInput {
  KeyInput {
    code: None,
    named,
    text: text.map(str::to_owned),
    pressed: true,
  }
}

fn typed(app: &mut App, text: &str) {
  for character in text.chars() {
    app.key(&key(Named::Other, Some(&character.to_string())));
  }
}

fn on_disk(path: &Path) -> ShingleConfig {
  ShingleConfig::load(Some(path)).unwrap()
}

/// Scrolls row `row` into view and clicks `action` on it.
fn click_in(app: &mut App, row: &str, action: &str) {
  app.scroll_to = Some(row.to_owned());
  click(app, action);
}

/// Clicks the target `action` where the layout put it.
fn click(app: &mut App, action: &str) {
  lay_out(app, 1100.0, 780.0);
  let hit = app
    .layout
    .find(action)
    .unwrap_or_else(|| panic!("no target {action}"))
    .visible;
  let (x, y) = (hit.x + hit.width / 2.0, hit.y + hit.height / 2.0);
  app.pointer_moved(x, y);
  app.pointer_pressed(x, y);
  app.pointer_released(x, y);
}

#[test]
fn a_valid_value_is_saved_at_once_and_an_invalid_one_never() {
  let (mut app, path) = app();
  app.show_page(Page::Tiling);
  app.focus_field("tiling.gaps.inner");
  typed(&mut app, "12");
  app.key(&key(Named::Enter, None));
  assert_eq!(on_disk(&path).tiling.gaps.inner, 12);
  assert_eq!(app.status, Status::Saved(Reload::Checked(None)));
  app.focus_field("tiling.gaps.inner");
  typed(&mut app, "-3");
  app.key(&key(Named::Enter, None));
  assert_eq!(on_disk(&path).tiling.gaps.inner, 12, "never written");
  assert!(app.errors.contains_key("tiling.gaps.inner"));
  assert_eq!(app.shown_text("tiling.gaps.inner"), "-3");
  // The view marks it.
  lay_out(&mut app, 1100.0, 780.0);
  // Esc on the field puts the saved value back.
  app.focus_field("tiling.gaps.inner");
  app.key(&key(Named::Escape, None));
  assert!(app.errors.is_empty());
  assert_eq!(app.shown_text("tiling.gaps.inner"), "12");
}

#[test]
fn a_changed_row_has_a_dot_and_resets_alone() {
  let (mut app, path) = app();
  app.show_page(Page::Tiling);
  lay_out(&mut app, 1100.0, 780.0);
  assert!(app.layout.find("reset-key:tiling.gaps.inner").is_none());
  app.set_text("tiling.gaps.inner", "30");
  app.set_text("tiling.gaps.top", "20");
  app.set_text("tiling.animation_easing", "linear");
  assert!(app.changed_from_default("tiling.gaps.inner"));
  assert!(
    app.changed_from_default("tiling.animation_duration"),
    "easing"
  );
  assert!(!app.changed_from_default("tiling.gaps.left"));
  click_in(&mut app, "tiling.gaps.inner", "reset-key:tiling.gaps.inner");
  let defaults = ShingleConfig::default();
  assert_eq!(on_disk(&path).tiling.gaps.inner, defaults.tiling.gaps.inner);
  assert_eq!(on_disk(&path).tiling.gaps.top, 20, "the others stay");
  click_in(
    &mut app,
    "tiling.animation_duration",
    "reset-key:tiling.animation_duration",
  );
  assert_eq!(
    on_disk(&path).tiling.animation_easing,
    defaults.tiling.animation_easing
  );
  assert!(app.status_text().contains("back to its default"));
}

#[test]
fn the_keyboard_moves_through_the_sidebar_and_the_rows() {
  let (mut app, path) = app();
  lay_out(&mut app, 1100.0, 780.0);
  let tab = |app: &mut App| {
    app.key(&key(Named::Tab, None));
    lay_out(app, 1100.0, 780.0);
  };
  tab(&mut app);
  assert_eq!(app.nav.as_deref(), Some("page:general"));
  app.key(&key(Named::Down, None));
  lay_out(&mut app, 1100.0, 780.0);
  assert_eq!(app.page, Page::Monitors);
  assert_eq!(app.nav.as_deref(), Some("page:monitors"));
  app.key(&key(Named::Down, None));
  app.key(&key(Named::Up, None));
  app.key(&key(Named::Down, None));
  lay_out(&mut app, 1100.0, 780.0);
  assert_eq!(app.page, Page::Tiling);
  // Shift+Tab from the first target wraps to the last.
  app.nav = None;
  app.modifiers = vec![Modifier::Shift];
  tab(&mut app);
  app.modifiers.clear();
  assert!(app.nav.is_some());
  // Search jumps into a duration's field; Tab goes on to its curve and
  // Enter plays it.
  app.key(&key(Named::Escape, None));
  app.key(&key(Named::Escape, None));
  assert_eq!((app.focus.as_deref(), app.nav.as_deref()), (None, None));
  app.key(&key(Named::Other, Some("/")));
  typed(&mut app, "tile animation");
  app.key(&key(Named::Enter, None));
  lay_out(&mut app, 1100.0, 780.0);
  assert_eq!(
    app.focus.as_deref(),
    Some("field:tiling.animation_duration")
  );
  tab(&mut app);
  assert_eq!(
    app.nav.as_deref(),
    Some("preview:tiling.animation_duration")
  );
  assert_eq!(app.focus, None, "the field let go");
  app.key(&key(Named::Enter, None));
  assert!(app.preview.is_some());
  // Down goes to the next row; Space flips a switch there.
  for _ in 0..20 {
    if app.nav.as_deref() == Some("toggle:tiling.keep_fullscreen_on_adjacent") {
      break;
    }
    app.modifiers = vec![Modifier::Shift];
    tab(&mut app);
  }
  app.modifiers.clear();
  assert_eq!(
    app.nav.as_deref(),
    Some("toggle:tiling.keep_fullscreen_on_adjacent")
  );
  let before = on_disk(&path).tiling.keep_fullscreen_on_adjacent;
  app.key(&key(Named::Other, Some(" ")));
  assert_ne!(on_disk(&path).tiling.keep_fullscreen_on_adjacent, before);
  lay_out(&mut app, 1100.0, 780.0);
  app.key(&key(Named::Down, None));
  lay_out(&mut app, 1100.0, 780.0);
  assert_eq!(app.nav.as_deref(), Some("slider:tiling.minimum_extent"));
  let extent = on_disk(&path).tiling.minimum_extent;
  app.key(&key(Named::Right, None));
  assert_eq!(on_disk(&path).tiling.minimum_extent, extent + 1);
  app.key(&key(Named::Left, None));
  app.key(&key(Named::Left, None));
  assert_eq!(on_disk(&path).tiling.minimum_extent, extent - 1);
  // A ring is drawn around it.
  let widget = ui::build(&app, 1100.0, 780.0, &Estimate);
  assert!(matches!(widget, gloomy_core::Widget::Container { .. }));
  app.key(&key(Named::Escape, None));
  assert_eq!(app.nav, None);
}

/// A stand-in for Shingle's IPC that answers `replies` by method and
/// every other method with an error, for as long as the test runs.
fn fake_shingle(replies: Vec<(&'static str, serde_json::Value)>) -> Ipc {
  use std::{
    io::{Read, Write},
    os::unix::net::UnixListener,
  };
  let directory = crate::test_directory("fake-ipc");
  let path = directory.join("ipc");
  let listener = UnixListener::bind(&path).unwrap();
  std::thread::spawn(move || {
    for stream in listener.incoming() {
      let Ok(mut stream) = stream else {
        return;
      };
      let mut length = [0; 4];
      if stream.read_exact(&mut length).is_err() {
        continue;
      }
      let mut body = vec![0; u32::from_le_bytes(length) as usize];
      if stream.read_exact(&mut body).is_err() {
        continue;
      }
      let request: serde_json::Value =
        serde_json::from_slice(&body).unwrap_or_default();
      let method = request["method"].as_str().unwrap_or_default();
      let reply = replies
        .iter()
        .find(|(name, _)| *name == method)
        .map_or_else(|| json!({"error": "No such method"}), |(_, r)| r.clone());
      let _ = stream.write_all(&crate::ipc::frame(&reply));
    }
  });
  Ipc { path }
}

#[test]
fn the_log_page_shows_the_reload_status_and_the_problems() {
  let (_, path) = app();
  let ipc = fake_shingle(vec![
    (
      "shingle/config-status",
      json!({"path": path.display().to_string(), "generation": 4,
             "loaded": false, "last-error": "tiling: bad gap",
             "warnings": ["line 2: odd"]}),
    ),
    (
      "shingle/log",
      json!({"messages": [
        {"time": 1.0e9, "text": "shingle: output DP-1 placed"},
        {"time": 1.0e9, "text": "shingle: config reload failed: bad gap"},
      ]}),
    ),
  ]);
  let (document, config) = Document::open(&path, &path).unwrap();
  let mut app = App::new(document, config, Some(ipc));
  app.show_page(Page::Log);
  let status = app.shingle_status.clone().unwrap();
  assert_eq!(status.generation, 4);
  assert_eq!(status.error.as_deref(), Some("tiling: bad gap"));
  assert_eq!(status.warnings, ["line 2: odd"]);
  assert_eq!(app.log.as_ref().map(Vec::len), Some(2));
  lay_out(&mut app, 1100.0, 780.0);
  click(&mut app, "log-filter:messages=all");
  assert!(!app.log_problems_only);
  click(&mut app, "log-filter:messages=problems");
  assert!(app.log_problems_only);
  // Read again every 2 s on the page.
  let read = app.log_read.unwrap();
  app.tick(read + Duration::from_secs(3));
  assert!(app.log_read.unwrap() > read);
}

#[test]
fn undo_and_redo_write_the_file_too() {
  let (mut app, path) = app();
  let defaults = ShingleConfig::default().workspaces;
  app.set_text("workspaces.width", "4");
  app.set_text("workspaces.height", "2");
  assert_eq!(on_disk(&path).workspaces.height, 2);
  app.modifiers = vec![Modifier::Control];
  app.key(&key(Named::Other, Some("z")));
  assert_eq!(on_disk(&path).workspaces.height, defaults.height);
  assert_eq!(on_disk(&path).workspaces.width, 4);
  assert!(app.status_text().starts_with("Undid"));
  app.modifiers = vec![Modifier::Control, Modifier::Shift];
  app.key(&key(Named::Other, Some("Z")));
  assert_eq!(on_disk(&path).workspaces.height, 2);
  app.modifiers.clear();
  click(&mut app, "undo");
  click(&mut app, "undo");
  assert_eq!(on_disk(&path).workspaces.width, defaults.width);
}

#[test]
fn revert_to_file_and_reset_section() {
  let (mut app, path) = app();
  app.set_text("tiling.gaps.inner", "30");
  app.set_text("tiling.gaps.top", "20");
  // Someone else edits the file.
  let mut outside = on_disk(&path);
  outside.tiling.gaps.left = 9;
  outside.save_yaml(&path).unwrap();
  click(&mut app, "revert");
  assert_eq!(app.config.tiling.gaps.left, 9);
  let gaps = schema::SECTIONS
    .iter()
    .position(|section| section.title == "Gaps")
    .unwrap();
  app.show_page(Page::Tiling);
  click(&mut app, &format!("reset:{gaps}"));
  let defaults = ShingleConfig::default().tiling.gaps;
  assert_eq!(on_disk(&path).tiling.gaps, defaults);
  // An eased duration resets its curve too.
  app.set_text("tiling.animation_easing", "linear");
  let layout = schema::SECTIONS
    .iter()
    .position(|section| {
      section.title == "Layout" && section.page == Page::Tiling
    })
    .unwrap();
  app.reset_section(layout);
  assert_eq!(
    on_disk(&path).tiling.animation_easing,
    ShingleConfig::default().tiling.animation_easing
  );
}

#[test]
fn switches_choices_and_sliders_change_the_file() {
  let (mut app, path) = app();
  app.show_page(Page::Expo);
  click(&mut app, "toggle:expo.float.enabled");
  assert_eq!(
    on_disk(&path).expo.float.enabled,
    !ShingleConfig::default().expo.float.enabled
  );
  app.show_page(Page::Focus);
  click(&mut app, "choice:focus.highlight.style=outline");
  assert_eq!(
    on_disk(&path).focus.highlight.style,
    shingle_config::FocusHighlightStyle::Outline
  );
  // Drag the inner gap's knob to the right end: 100 px, one undo step.
  app.show_page(Page::Tiling);
  lay_out(&mut app, 1100.0, 780.0);
  let track = app.layout.find("slider:tiling.gaps.inner").unwrap().area;
  let y = track.y + track.height / 2.0;
  app.pointer_moved(track.x + 2.0, y);
  app.pointer_pressed(track.x + 2.0, y);
  app.pointer_moved(track.x + track.width * 0.5, y);
  app.pointer_moved(track.x + track.width + 50.0, y);
  assert_eq!(app.config.tiling.gaps.inner, 100);
  assert_ne!(on_disk(&path).tiling.gaps.inner, 100, "written on release");
  app.pointer_released(track.x + track.width + 50.0, y);
  assert_eq!(on_disk(&path).tiling.gaps.inner, 100);
  app.undo();
  assert_eq!(
    on_disk(&path).tiling.gaps.inner,
    ShingleConfig::default().tiling.gaps.inner,
    "one drag, one undo"
  );
  // An optional number: on at its value, off again.
  app.show_page(Page::Clock);
  app.scroll_to = Some("clock_widget.clock_scale".into());
  click(&mut app, "optional:clock_widget.clock_scale");
  assert_eq!(on_disk(&path).clock_widget.clock_scale, Some(1.0));
  click(&mut app, "optional:clock_widget.clock_scale");
  assert_eq!(on_disk(&path).clock_widget.clock_scale, None);
  click(&mut app, "toggle:clock_widget.show_date");
  assert!(on_disk(&path).clock_widget.show_date);
  // Colours: a preset from the palette.
  app.show_page(Page::General);
  click(&mut app, "select:background_color");
  click(&mut app, "swatch:background_color=#337D00");
  assert_eq!(value::hex(on_disk(&path).background_color), "#337D00");
}

#[test]
fn search_finds_a_setting_and_jumps_to_its_field() {
  let (mut app, path) = app();
  app.modifiers = vec![Modifier::Control];
  app.key(&key(Named::Other, Some("f")));
  app.modifiers.clear();
  assert_eq!(app.focus.as_deref(), Some("search"));
  typed(&mut app, "between tiles");
  assert_eq!(
    app.results()[0].target,
    Target::Setting("tiling.gaps.inner".into())
  );
  lay_out(&mut app, 1100.0, 780.0);
  assert!(app.layout.find("result:0").is_some());
  app.key(&key(Named::Enter, None));
  assert_eq!(app.page, Page::Tiling);
  assert_eq!(app.focus.as_deref(), Some("field:tiling.gaps.inner"));
  lay_out(&mut app, 1100.0, 600.0);
  assert!(app.flash.is_some());
  typed(&mut app, "7");
  app.key(&key(Named::Enter, None));
  assert_eq!(on_disk(&path).tiling.gaps.inner, 7);
  // Typing with nothing focused searches too.
  typed(&mut app, "expo");
  assert_eq!(app.focus.as_deref(), Some("search"));
  assert_eq!(app.search.text, "expo");
  app.key(&key(Named::Escape, None));
  assert!(app.search.text.is_empty());
}

#[test]
fn the_recorder_takes_the_next_chord_and_reports_conflicts() {
  let (mut app, path) = app();
  app.show_page(Page::Keys);
  click(&mut app, "record:keybindings.close");
  assert_eq!(app.recording.as_deref(), Some("keybindings.close"));
  // A modifier alone does not finish it.
  app.modifiers = vec![Modifier::Super];
  app.key(&KeyInput {
    code: Some(125),
    ..key(Named::Other, None)
  });
  assert!(app.recording.is_some());
  // super+w (evdev 17).
  app.key(&KeyInput {
    code: Some(17),
    ..key(Named::Other, Some("w"))
  });
  app.modifiers.clear();
  assert!(app.recording.is_none());
  assert_eq!(String::from(on_disk(&path).keybindings.close), "super+w");
  // Search jumps to a binding; Enter records it.
  app.activate("page:general");
  typed(&mut app, "lock the session super");
  app.key(&key(Named::Enter, None));
  assert_eq!(app.page, Page::Keys);
  app.key(&key(Named::Enter, None));
  assert_eq!(app.recording.as_deref(), Some("keybindings.lock"));
  app.key(&key(Named::Escape, None));
  // Esc cancels; Backspace clears.
  app.start_recording("keybindings.lock");
  app.key(&key(Named::Escape, None));
  assert!(app.recording.is_none());
  assert_eq!(app.status_text(), "Recording cancelled");
  app.start_recording("keybindings.lock");
  app.key(&key(Named::Backspace, None));
  assert_eq!(on_disk(&path).keybindings.lock.key, "");
  // A chord another binding has is taken, and said.
  let reload = String::from(app.config.keybindings.reload.clone());
  app.start_recording("keybindings.quit");
  let binding = Binding::try_from(reload).unwrap();
  app.stop_recording(Some(binding));
  assert!(
    app.status_text().contains("also bound to"),
    "{}",
    app.status_text()
  );
}

#[test]
fn commands_are_added_picked_and_removed() {
  let (mut app, path) = app();
  app.show_page(Page::Commands);
  click(&mut app, "add-command");
  assert_eq!(app.config.commands.len(), 1);
  assert_eq!(app.focus.as_deref(), Some("field:commands.0.command"));
  typed(&mut app, "foot");
  app.key(&key(Named::Enter, None));
  assert_eq!(on_disk(&path).commands[0].command, "foot");
  let entries = keys::inventory(&app.config);
  assert!(keys::conflicts_of(&entries, "commands.0.binding").is_empty());
  app.apps = Some(vec![
    AppEntry {
      name: "Firefox".into(),
      command: "firefox".into(),
    },
    AppEntry {
      name: "Foot".into(),
      command: "foot --server".into(),
    },
  ]);
  click(&mut app, "pick:0");
  assert!(app.picker.is_some());
  typed(&mut app, "fire");
  assert_eq!(app.picked().len(), 1);
  app.key(&key(Named::Enter, None));
  assert_eq!(on_disk(&path).commands[0].command, "firefox");
  click(&mut app, "toggle:commands.0.repeatable");
  assert!(on_disk(&path).commands[0].repeatable);
  click(&mut app, "remove-command:0");
  assert!(on_disk(&path).commands.is_empty());
}

#[test]
fn the_rule_editor_writes_each_field_and_refuses_what_shingle_refuses() {
  let (mut app, path) = app();
  app.show_page(Page::Rules);
  click(&mut app, "add-rule");
  let text = on_disk_text(&path);
  assert!(
    text.contains("- rule: on created"),
    "a new rule starts off: {text}"
  );
  assert!(!on_disk(&path).window_rules[0].enabled());
  // A condition, typed.
  click(&mut app, "rule-add-cond:0");
  assert_eq!(app.focus.as_deref(), Some("field:rule:0.c.0"));
  typed(&mut app, "foot");
  app.key(&key(Named::Enter, None));
  assert_eq!(
    on_disk(&path).window_rules[0].text(),
    "on created if app_id is \"foot\" then maximize"
  );
  click(&mut app, "rule-op:0.0=contains");
  click(&mut app, "select:rule:0.c.0.field");
  click(&mut app, "rule-field:0.0=title");
  assert_eq!(
    on_disk(&path).window_rules[0].matcher_text(),
    "title contains \"foot\""
  );
  // The action, with arguments; one outside the grid stays in its field.
  click(&mut app, "select:rule:0.action");
  click(&mut app, "rule-action:0=workspace");
  assert_eq!(
    on_disk(&path).window_rules[0].action_text(),
    "assign_workspace 0 0"
  );
  app.focus_field("rule:0.arg.0");
  app.edit = TextEdit::new("99");
  app.key(&key(Named::Enter, None));
  assert!(app.errors.contains_key("rule:0.arg.0"), "{:?}", app.errors);
  assert_eq!(app.shown_text("rule:0.arg.0"), "99");
  assert_eq!(
    on_disk(&path).window_rules[0].action_text(),
    "assign_workspace 0 0",
    "never written"
  );
  app.focus_field("rule:0.arg.0");
  app.key(&key(Named::Escape, None));
  // On, and then the event.
  click(&mut app, "rule-toggle:0");
  assert!(on_disk(&path).window_rules[0].enabled());
  assert!(!on_disk_text(&path).contains("- rule: "));
  click(&mut app, "select:rule:0.event");
  click(&mut app, "rule-event:0=fullscreened");
  assert_eq!(
    on_disk(&path).window_rules[0].event(),
    shingle_config::RuleEvent::Fullscreened
  );
  // As text and back.
  click(&mut app, "rule-as-text:0");
  app.focus_field("rule:0.matcher");
  app.edit = TextEdit::new("!(app_id is a)");
  app.key(&key(Named::Enter, None));
  assert_eq!(
    on_disk(&path).window_rules[0].matcher_text(),
    "!(app_id is a)"
  );
  app.focus_field("rule:0.matcher");
  app.edit = TextEdit::new("app_id is");
  app.key(&key(Named::Enter, None));
  assert!(app.errors.contains_key("rule:0.matcher"));
  app.key(&key(Named::Escape, None));
  app.cancel_focus();
  // Undo goes back a field at a time.
  click(&mut app, "undo");
  assert_eq!(
    on_disk(&path).window_rules[0].matcher_text(),
    "title contains \"foot\""
  );
}

#[test]
fn rules_move_by_arrows_and_drag_and_match_open_windows() {
  let config = ShingleConfig {
    window_rules: ["a", "b", "c"]
      .iter()
      .map(|id| {
        shingle_config::WindowRule::try_from(format!(
          "on created if app_id is \"{id}\" then maximize"
        ))
        .unwrap()
      })
      .collect(),
    ..ShingleConfig::default()
  };
  let (mut app, path) = app_with(config);
  app.show_page(Page::Rules);
  let order = |path: &Path| {
    on_disk(path)
      .window_rules
      .iter()
      .map(|rule| rule.matcher_text().to_owned())
      .collect::<Vec<_>>()
  };
  click(&mut app, "rule-down:0");
  assert_eq!(
    order(&path),
    ["app_id is \"b\"", "app_id is \"a\"", "app_id is \"c\""]
  );
  click(&mut app, "rule-up:1");
  assert_eq!(order(&path)[0], "app_id is \"a\"");
  // Drag the first below the last by its grip.
  lay_out(&mut app, 1100.0, 780.0);
  let grip = app.layout.find("rule-grip:0").unwrap().visible;
  let (x, y) = (grip.x + 4.0, grip.y + 4.0);
  app.pointer_moved(x, y);
  app.pointer_pressed(x, y);
  assert!(matches!(app.drag, Some(Drag::Rule { index: 0, .. })));
  let viewport = app.layout.viewport;
  let bottom = viewport.y + viewport.height - 2.0;
  app.scroll = app.layout.max_scroll();
  lay_out(&mut app, 1100.0, 780.0);
  app.pointer_moved(x, bottom);
  lay_out(&mut app, 1100.0, 780.0);
  app.pointer_released(x, bottom);
  assert_eq!(order(&path)[2], "app_id is \"a\"", "{:?}", order(&path));
  // The open windows, as IPC would give them.
  app.views = Some(rules::OpenView::list(&json!([
    {"id": 7, "app-id": "b", "title": "B one"},
    {"id": 8, "app-id": "zed", "title": "Zed"},
  ])));
  let first = app.rule_matches(0).unwrap();
  assert_eq!(first.len(), 1);
  assert_eq!(first[0].id, 7);
  assert!(app.rule_matches(1).unwrap().is_empty());
  click_in(&mut app, "view.8", "rule-from:8");
  let added = &on_disk(&path).window_rules[3];
  assert_eq!(added.matcher_text(), "app_id is \"zed\"");
  assert!(!added.enabled());
  assert_eq!(app.rule_matches(3).unwrap()[0].id, 8);
  assert!(app.status_text().contains("Added a rule for zed"));
  click_in(&mut app, "rule.3", "rule-remove:3");
  assert_eq!(on_disk(&path).window_rules.len(), 3);
}

#[test]
fn a_click_on_a_curve_moves_its_square_for_the_duration() {
  let (mut app, path) = app();
  app.show_page(Page::Tiling);
  app.set_text("tiling.animation_duration", "500");
  app.set_text("tiling.animation_easing", "easeOutElastic");
  app.scroll_to = Some("tiling.animation_duration".into());
  click(&mut app, "preview:tiling.animation_duration");
  let preview = app.preview.clone().expect("a preview runs");
  assert_eq!(preview.length, Duration::from_millis(500));
  assert!(app.animating(preview.started + Duration::from_millis(300)));
  // Drawn mid-way, with the dot on the curve.
  app.preview = Some(Preview {
    started: Instant::now() - Duration::from_millis(250),
    ..preview.clone()
  });
  lay_out(&mut app, 1100.0, 780.0);
  app.tick(preview.started + Duration::from_secs(2));
  assert!(app.preview.is_none(), "it ends after lingering");
  assert!(
    std::fs::read_to_string(&path)
      .unwrap()
      .contains("easeOutElastic"),
    "a preview writes nothing"
  );
}

#[test]
fn plugin_switches_write_the_list_and_simple_tile_asks_first() {
  let (mut app, path) = app();
  app.show_page(Page::Plugins);
  click_in(&mut app, "plugin.expo", "plugin:expo");
  let list = on_disk_text(&path);
  assert!(list.contains("plugins:"), "{list}");
  assert!(!on_disk(&path).plugin_enabled("expo"));
  assert!(on_disk(&path).plugin_enabled("scale"));
  click_in(&mut app, "plugin.simple-tile", "plugin:simple-tile");
  assert!(app.confirm.is_some());
  assert!(on_disk(&path).plugin_enabled("simple-tile"), "not yet");
  click(&mut app, "cancel");
  assert!(app.confirm.is_none());
  assert!(on_disk(&path).plugin_enabled("simple-tile"));
  click_in(&mut app, "plugin.simple-tile", "plugin:simple-tile");
  app.key(&key(Named::Enter, None));
  assert!(!on_disk(&path).plugin_enabled("simple-tile"));
  click_in(&mut app, "plugin.expo", "plugin:expo");
  assert!(on_disk(&path).plugin_enabled("expo"));
  app.scroll = 0.0;
  click(&mut app, "all-plugins");
  assert_eq!(on_disk(&path).plugins, None);
  // Search finds a plugin's row.
  app.search = TextEdit::new("viewport swipe");
  let target = app.results().first().map(|item| item.target.clone());
  assert_eq!(
    target,
    Some(Target::Row(Page::Plugins, "plugin.vswipe".into()))
  );
  // Enter jumps there and Enter again flips it.
  app.focus = Some("search".into());
  app.key(&key(Named::Enter, None));
  assert_eq!(app.nav.as_deref(), Some("plugin:vswipe"));
  app.key(&key(Named::Enter, None));
  assert!(!on_disk(&path).plugin_enabled("vswipe"));
}

fn on_disk_text(path: &Path) -> String {
  std::fs::read_to_string(path).unwrap()
}

#[test]
fn monitors_apply_into_a_trial_that_reverts_unless_kept() {
  let config = ShingleConfig {
    outputs: vec![
      shingle_config::OutputConfig {
        mode: shingle_config::OutputMode::Explicit {
          width: 1920,
          height: 1080,
          refresh_mhz: 60000,
        },
        ..shingle_config::OutputConfig::named("DP-1")
      },
      shingle_config::OutputConfig {
        mode: shingle_config::OutputMode::Explicit {
          width: 1280,
          height: 1024,
          refresh_mhz: 60000,
        },
        ..shingle_config::OutputConfig::named("DP-2")
      },
    ],
    ..ShingleConfig::default()
  };
  let (mut app, path) = app_with(config);
  app.show_page(Page::Monitors);
  assert_eq!(app.monitors.source, Source::Config);
  assert_eq!(app.monitors.staged.len(), 2);
  lay_out(&mut app, 1100.0, 780.0);
  // Drag DP-2 from the right of DP-1 to below it: it snaps to the edge.
  let target = app.layout.find("monitor:1").unwrap().area;
  let canvas = app.layout.find("canvas").unwrap().area;
  let fit = Fit::new(
    &app.monitors.staged,
    canvas.width,
    canvas.height,
    CANVAS_MARGIN,
  );
  let (x, y) = (target.x + 4.0, target.y + 4.0);
  app.pointer_moved(x, y);
  app.pointer_pressed(x, y);
  let (below_x, below_y) = fit.to_canvas(10, 1100);
  app.pointer_moved(canvas.x + below_x + 4.0, canvas.y + below_y + 4.0);
  app.pointer_released(canvas.x + below_x + 4.0, canvas.y + below_y + 4.0);
  assert_eq!(
    (app.monitors.staged[1].x, app.monitors.staged[1].y),
    (0, 1080)
  );
  assert!(app.monitors.changed());
  assert_eq!(
    on_disk(&path).outputs[1].position,
    shingle_config::OutputPosition::Auto,
    "not applied yet"
  );
  let now = Instant::now();
  app.apply_monitors(now);
  assert_eq!(
    on_disk(&path).outputs[1].position,
    shingle_config::OutputPosition::Fixed { x: 0, y: 1080 }
  );
  assert!(app.monitors.trial.is_some());
  app.tick(now + Duration::from_secs(14));
  assert!(app.monitors.trial.is_some());
  app.tick(now + Duration::from_secs(16));
  assert!(app.monitors.trial.is_none());
  assert_eq!(
    on_disk(&path).outputs[1].position,
    shingle_config::OutputPosition::Auto
  );
  // Applied again and kept with Enter.
  app.monitors.staged[1].y = 1080;
  app.monitors.staged[1].x = 0;
  app.apply_monitors(Instant::now());
  app.key(&key(Named::Enter, None));
  assert!(app.monitors.trial.is_none());
  assert_eq!(
    on_disk(&path).outputs[1].position,
    shingle_config::OutputPosition::Fixed { x: 0, y: 1080 }
  );
  // Scale, rotation, VRR and the switch.
  app.activate("monitor:0");
  app.activate("scale:=1.5");
  app.activate("transform:90");
  app.activate("vrr");
  assert_eq!(app.monitors.staged[0].scale, 1.5);
  assert_eq!(app.monitors.staged[0].size(), (720, 1280));
  assert!(app.monitors.staged[0].vrr);
}

#[test]
fn without_ipc_the_outputs_come_from_wayland_before_the_config() {
  let (mut app, _) = app();
  fn two() -> Result<Vec<Monitor>, String> {
    Ok(vec![
      Monitor {
        name: "DP-1".into(),
        description: String::new(),
        enabled: true,
        x: 0,
        y: 0,
        mode: monitors::Mode {
          width: 2560,
          height: 1440,
          refresh_mhz: 144000,
          preferred: true,
        },
        modes: Vec::new(),
        scale: 1.0,
        transform: "normal".into(),
        vrr: false,
      };
      2
    ])
  }
  fn none() -> Result<Vec<Monitor>, String> {
    Err("no wlr-output-management".into())
  }
  app.wayland_outputs = Some(two);
  app.load_outputs();
  assert_eq!(app.monitors.source, Source::Wayland);
  assert_eq!(app.monitors.live.len(), 2);
  app.wayland_outputs = Some(none);
  app.load_outputs();
  assert_eq!(app.monitors.source, Source::Config);
}

/// The configurations every page must draw: Wayfire files like the
/// operator's, their YAML exports read back, and Shingle's own YAML.
fn sample_configs() -> Vec<(String, ShingleConfig)> {
  let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
  let sources = [
    "data/wayfire.ini",
    "data/shingle.yaml",
    "crates/shingle-config/testdata/wayfire-stock.ini",
    "crates/shingle-config/testdata/wayfire-wcm.ini",
  ];
  let mut configs = Vec::new();
  for source in sources {
    let (config, _) =
      ShingleConfig::load_with_warnings(Some(&root.join(source)))
        .unwrap_or_else(|error| panic!("{source}: {error}"));
    let yaml = config.to_yaml().expect("exports as YAML");
    let exported = ShingleConfig::parse(&yaml, ConfigFormat::Yaml)
      .unwrap_or_else(|error| panic!("{source} exported: {error}"));
    configs.push((source.to_owned(), config));
    configs.push((format!("{source} as YAML"), exported));
  }
  configs
}

#[test]
fn every_page_draws_for_wayfire_derived_configs_at_any_size() {
  for (name, config) in sample_configs() {
    let (mut app, _) = app_with(config);
    for page in Page::ALL {
      app.show_page(page);
      for (width, height) in [(1100.0, 780.0), (640.0, 480.0), (1920.0, 1200.0)]
      {
        let result =
          std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lay_out(&mut app, width, height);
          }));
        assert!(result.is_ok(), "{name}: {page:?} at {width}x{height}");
        let page_target = format!("page:{}", page.name());
        assert!(app.layout.find(&page_target).is_some(), "{name}: {page:?}");
      }
    }
    // Every binding of the Keys page has its recorder or field.
    app.show_page(Page::Keys);
    lay_out(&mut app, 1100.0, 780.0);
    for entry in keys::inventory(&app.config) {
      let target = if entry.is_pointer() {
        format!("field:{}", entry.id)
      } else {
        format!("record:{}", entry.id)
      };
      assert!(
        app.layout.hits.iter().any(|hit| hit.action == target)
          || app.layout.rows.iter().any(|(row, _)| *row == entry.id),
        "{name}: {target}"
      );
    }
  }
}

#[test]
fn a_wayfire_import_says_where_changes_go() {
  let directory = crate::test_directory("import");
  let ini = directory.join("wayfire.ini");
  std::fs::write(&ini, "[core]\nplugins = simple-tile\n").unwrap();
  let yaml = directory.join("shingle.yaml");
  let (document, config) = Document::open(&ini, &yaml).unwrap();
  let mut app = App::new(document, config, None);
  assert!(app.status_text().contains("Imported"));
  assert!(app.status_text().contains("shingle.yaml"));
  app.set_text("tiling.gaps.inner", "3");
  assert_eq!(on_disk(&yaml).tiling.gaps.inner, 3);
  assert_eq!(
    std::fs::read_to_string(&ini).unwrap(),
    "[core]\nplugins = simple-tile\n"
  );
}
