//! The window-rule editor's model: a rule as fields (event, conditions,
//! action and whether it is on), the rule text those fields make, and
//! the open windows a rule matches (docs/design/wcm.md, "Window
//! rules").
//!
//! A rule is kept as Shingle keeps it, its text; the editor takes it
//! apart with [`shingle_config::WindowRule`]'s parser and writes it back
//! whole after every change, so Shingle's parser and validation judge
//! each edit. A matcher that is not a plain list of comparisons
//! ([`shingle_config::ViewMatcher::simple`]) is edited as text.

use serde_json::Value;
use shingle_config::{
  Condition, MatchField, RuleAction, RuleEvent, SimpleMatcher, ViewProperties,
  WindowRule, quote_value,
};

/// What a rule does, without its arguments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionKind {
  /// `maximize`.
  Maximize,
  /// `unmaximize`.
  Unmaximize,
  /// `minimize`.
  Minimize,
  /// `unminimize`.
  Unminimize,
  /// `snap SLOT`.
  Snap,
  /// `set alpha A`.
  Alpha,
  /// `set sticky`.
  Sticky,
  /// `set always_on_top`.
  AlwaysOnTop,
  /// `set always_on_bottom`.
  AlwaysOnBottom,
  /// `assign_workspace X Y`.
  Workspace,
  /// `move X Y`.
  Move,
  /// `resize W H`.
  Resize,
  /// `set geometry X Y W H`.
  Geometry,
  /// `set geometry_ppt X Y W H`.
  GeometryPercent,
  /// `set geometry WxH+X+Y`, X11's form.
  GeometryX11,
  /// `start_on_output NAME`.
  Output,
}

impl ActionKind {
  /// Every kind, in the order the editor lists them.
  pub const ALL: [Self; 16] = [
    Self::Maximize,
    Self::Unmaximize,
    Self::Minimize,
    Self::Unminimize,
    Self::Snap,
    Self::Alpha,
    Self::Sticky,
    Self::AlwaysOnTop,
    Self::AlwaysOnBottom,
    Self::Workspace,
    Self::Output,
    Self::Move,
    Self::Resize,
    Self::Geometry,
    Self::GeometryPercent,
    Self::GeometryX11,
  ];

  /// The words that start the action.
  pub fn words(self) -> &'static str {
    match self {
      Self::Maximize => "maximize",
      Self::Unmaximize => "unmaximize",
      Self::Minimize => "minimize",
      Self::Unminimize => "unminimize",
      Self::Snap => "snap",
      Self::Alpha => "set alpha",
      Self::Sticky => "set sticky",
      Self::AlwaysOnTop => "set always_on_top",
      Self::AlwaysOnBottom => "set always_on_bottom",
      Self::Workspace => "assign_workspace",
      Self::Move => "move",
      Self::Resize => "resize",
      Self::Geometry => "set geometry",
      Self::GeometryPercent => "set geometry_ppt",
      Self::GeometryX11 => "set geometry",
      Self::Output => "start_on_output",
    }
  }

  /// A short name for the target ids.
  pub fn name(self) -> &'static str {
    match self {
      Self::Maximize => "maximize",
      Self::Unmaximize => "unmaximize",
      Self::Minimize => "minimize",
      Self::Unminimize => "unminimize",
      Self::Snap => "snap",
      Self::Alpha => "alpha",
      Self::Sticky => "sticky",
      Self::AlwaysOnTop => "on-top",
      Self::AlwaysOnBottom => "on-bottom",
      Self::Workspace => "workspace",
      Self::Move => "move",
      Self::Resize => "resize",
      Self::Geometry => "geometry",
      Self::GeometryPercent => "geometry-percent",
      Self::GeometryX11 => "geometry-x11",
      Self::Output => "output",
    }
  }

  /// The kind named `name`.
  pub fn named(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|kind| kind.name() == name)
  }

  /// What the editor calls it.
  pub fn label(self) -> &'static str {
    match self {
      Self::Maximize => "Maximize",
      Self::Unmaximize => "Unmaximize",
      Self::Minimize => "Minimize",
      Self::Unminimize => "Unminimize",
      Self::Snap => "Snap to",
      Self::Alpha => "Set the opacity",
      Self::Sticky => "Show on every workspace",
      Self::AlwaysOnTop => "Keep above others",
      Self::AlwaysOnBottom => "Keep below others",
      Self::Workspace => "Put on workspace",
      Self::Move => "Move to",
      Self::Resize => "Resize to",
      Self::Geometry => "Place at",
      Self::GeometryPercent => "Place at, in %",
      Self::GeometryX11 => "Place as X11 geometry",
      Self::Output => "Start on output",
    }
  }

  /// The names of its arguments.
  pub fn arguments(self) -> &'static [&'static str] {
    match self {
      Self::Snap => &["Where"],
      Self::Alpha => &["Opacity"],
      Self::Workspace => &["Column", "Row"],
      Self::Move => &["X", "Y"],
      Self::Resize => &["Width", "Height"],
      Self::Geometry | Self::GeometryPercent => &["X", "Y", "Width", "Height"],
      Self::GeometryX11 => &["WxH+X+Y"],
      Self::Output => &["Output"],
      _ => &[],
    }
  }

  /// The arguments it starts with when chosen; `output` names an output
  /// for [`ActionKind::Output`].
  pub fn defaults(self, output: &str) -> Vec<String> {
    let words: &[&str] = match self {
      Self::Snap => &["left"],
      Self::Alpha => &["0.9"],
      Self::Workspace | Self::Move => &["0", "0"],
      Self::Resize => &["800", "600"],
      Self::Geometry => &["0", "0", "800", "600"],
      Self::GeometryPercent => &["0", "0", "50", "100"],
      Self::GeometryX11 => &["800x600"],
      Self::Output => return vec![output.to_owned()],
      _ => &[],
    };
    words.iter().map(|word| (*word).to_owned()).collect()
  }
}

/// The grid slots `snap` takes.
pub const SLOTS: &[&str] = &[
  "left",
  "right",
  "top",
  "bottom",
  "top_left",
  "top_right",
  "bottom_left",
  "bottom_right",
  "center",
];

/// The view types `type` compares, as Wayfire names them.
pub const TYPES: &[&str] = &[
  "toplevel",
  "x-or",
  "unmanaged",
  "background",
  "panel",
  "overlay",
  "unknown",
];

/// What the editor calls event `event`: "When the window …".
pub fn event_label(event: RuleEvent) -> &'static str {
  match event {
    RuleEvent::Created => "opens",
    RuleEvent::Maximized => "is maximized",
    RuleEvent::Unmaximized => "is unmaximized",
    RuleEvent::Minimized => "is minimized",
    RuleEvent::Fullscreened => "goes fullscreen",
  }
}

/// What the editor calls field `field`.
pub fn field_label(field: MatchField) -> &'static str {
  match field {
    MatchField::AppId => "App ID",
    MatchField::Title => "Title",
    MatchField::Type => "Type",
  }
}

/// The field `name` names.
pub fn field_named(name: &str) -> Option<MatchField> {
  [MatchField::AppId, MatchField::Title, MatchField::Type]
    .into_iter()
    .find(|field| field.name() == name)
}

/// Which windows a rule is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Matcher {
  /// Comparisons, all or any of which must hold.
  Simple(SimpleMatcher),
  /// Any other matcher, as text.
  Custom(String),
}

/// A rule as the editor's fields.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleForm {
  /// When it applies.
  pub event: RuleEvent,
  /// To which windows.
  pub matcher: Matcher,
  /// What it does.
  pub action: ActionKind,
  /// The action's arguments as typed, quotes left out.
  pub arguments: Vec<String>,
  /// Whether it applies at all.
  pub enabled: bool,
}

impl RuleForm {
  /// The fields of `rule`.
  pub fn of(rule: &WindowRule) -> Self {
    let matcher = match rule.matcher().simple() {
      Some(simple) => Matcher::Simple(simple),
      None => Matcher::Custom(rule.matcher_text().to_owned()),
    };
    let (action, arguments) = action_of(rule);
    Self {
      event: rule.event(),
      matcher,
      action,
      arguments,
      enabled: rule.enabled(),
    }
  }

  /// The rule's text, `on EVENT if MATCHER then ACTION`.
  pub fn text(&self) -> String {
    let matcher = match &self.matcher {
      Matcher::Simple(simple) => simple.text(),
      Matcher::Custom(text) if text.trim().is_empty() => "all".to_owned(),
      Matcher::Custom(text) => text.trim().to_owned(),
    };
    let mut action = self.action.words().to_owned();
    for argument in &self.arguments {
      action.push(' ');
      let plain = !argument.is_empty()
        && !argument
          .chars()
          .any(|c| c.is_whitespace() || "()&|!\"\\".contains(c));
      if plain {
        action.push_str(argument);
      } else {
        action.push_str(&quote_value(argument));
      }
    }
    format!("on {} if {matcher} then {action}", self.event.name())
  }

  /// The rule as YAML holds it: its text, or a mapping when it is off.
  pub fn yaml(&self) -> serde_yaml::Value {
    let text = serde_yaml::Value::String(self.text());
    if self.enabled {
      return text;
    }
    let mut map = serde_yaml::Mapping::new();
    map.insert("rule".into(), text);
    map.insert("enabled".into(), false.into());
    serde_yaml::Value::Mapping(map)
  }

  /// The form with action `kind`, its arguments reset unless the kind
  /// stays.
  pub fn with_action(mut self, kind: ActionKind, output: &str) -> Self {
    if self.action != kind {
      self.action = kind;
      self.arguments = kind.defaults(output);
    }
    self
  }
}

/// A number as a rule writes it: no needless digits.
fn number(value: f64) -> String {
  crate::value::format_number(value)
}

/// The action of `rule` and its arguments.
fn action_of(rule: &WindowRule) -> (ActionKind, Vec<String>) {
  let numbers =
    |values: &[f64]| values.iter().map(|value| number(*value)).collect();
  match &rule.action {
    RuleAction::Maximize(true) => (ActionKind::Maximize, Vec::new()),
    RuleAction::Maximize(false) => (ActionKind::Unmaximize, Vec::new()),
    RuleAction::Minimize(true) => (ActionKind::Minimize, Vec::new()),
    RuleAction::Minimize(false) => (ActionKind::Unminimize, Vec::new()),
    RuleAction::Snap(slot) => (ActionKind::Snap, vec![slot.clone()]),
    RuleAction::Alpha(alpha) => {
      // The f32 printed shortest, as it was most likely typed.
      (ActionKind::Alpha, vec![alpha.to_string()])
    }
    RuleAction::Sticky => (ActionKind::Sticky, Vec::new()),
    RuleAction::AlwaysOnTop => (ActionKind::AlwaysOnTop, Vec::new()),
    RuleAction::AlwaysOnBottom => (ActionKind::AlwaysOnBottom, Vec::new()),
    RuleAction::AssignWorkspace { x, y } => (
      ActionKind::Workspace,
      numbers(&[f64::from(*x), f64::from(*y)]),
    ),
    RuleAction::Move { x, y } => {
      (ActionKind::Move, numbers(&[f64::from(*x), f64::from(*y)]))
    }
    RuleAction::Resize { width, height } => (
      ActionKind::Resize,
      numbers(&[f64::from(*width), f64::from(*height)]),
    ),
    RuleAction::SetGeometry(rect) => (
      ActionKind::Geometry,
      numbers(&[
        f64::from(rect.x),
        f64::from(rect.y),
        f64::from(rect.width),
        f64::from(rect.height),
      ]),
    ),
    RuleAction::SetGeometryPercent {
      x,
      y,
      width,
      height,
    } => (
      ActionKind::GeometryPercent,
      numbers(&[
        f64::from(*x),
        f64::from(*y),
        f64::from(*width),
        f64::from(*height),
      ]),
    ),
    RuleAction::SetGeometryX11 { .. } => {
      let spec = rule
        .action_text()
        .strip_prefix("set geometry")
        .unwrap_or_default()
        .trim()
        .to_owned();
      (ActionKind::GeometryX11, vec![spec])
    }
    RuleAction::StartOnOutput(name) => (ActionKind::Output, vec![name.clone()]),
  }
}

/// An open window as `window-rules/list-views` reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenView {
  /// Its view id.
  pub id: u64,
  /// Its app ID.
  pub app_id: String,
  /// Its title.
  pub title: String,
  /// Wayfire's view type.
  pub view_type: String,
  /// Fullscreen.
  pub fullscreen: bool,
  /// Focused.
  pub activated: bool,
  /// Minimized.
  pub minimized: bool,
  /// Can take the keyboard.
  pub focusable: bool,
  /// Mapped.
  pub mapped: bool,
  /// The tiled edges, Wayfire's bits: top 1, bottom 2, left 4, right 8.
  pub tiled_edges: u64,
}

impl OpenView {
  /// The views of a `window-rules/list-views` reply.
  pub fn list(reply: &Value) -> Vec<Self> {
    reply
      .as_array()
      .into_iter()
      .flatten()
      .filter_map(|view| {
        let text = |key: &str| {
          view
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
        };
        let flag = |key: &str| view.get(key).and_then(Value::as_bool);
        Some(Self {
          id: view.get("id")?.as_u64()?,
          app_id: text("app-id"),
          title: text("title"),
          view_type: match text("type") {
            kind if kind.is_empty() => "toplevel".into(),
            kind => kind,
          },
          fullscreen: flag("fullscreen").unwrap_or(false),
          activated: flag("activated").unwrap_or(false),
          minimized: flag("minimized").unwrap_or(false),
          focusable: flag("focusable").unwrap_or(true),
          mapped: flag("mapped").unwrap_or(true),
          tiled_edges: view
            .get("tiled-edges")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        })
      })
      .collect()
  }

  /// The properties a matcher tests, as far as IPC tells them. A rule
  /// runs on a window's state when its event fires; this is its state
  /// now (Decision 27).
  pub fn properties(&self) -> ViewProperties<'_> {
    let edge = |bit: u64| self.tiled_edges & bit != 0;
    ViewProperties {
      app_id: &self.app_id,
      title: &self.title,
      view_type: &self.view_type,
      fullscreen: self.fullscreen,
      activated: self.activated,
      minimized: self.minimized,
      focusable: self.focusable,
      mapped: self.mapped,
      tiled_top: edge(1),
      tiled_bottom: edge(2),
      tiled_left: edge(4),
      tiled_right: edge(8),
      maximized: false,
      floating: self.tiled_edges == 0 && !self.fullscreen,
    }
  }

  /// How the editor names it: its app ID and title.
  pub fn name(&self) -> String {
    match (self.app_id.is_empty(), self.title.is_empty()) {
      (false, false) => format!("{} — {}", self.app_id, self.title),
      (false, true) => self.app_id.clone(),
      (true, false) => self.title.clone(),
      (true, true) => format!("view {}", self.id),
    }
  }
}

/// A rule for windows like `view`, turned off: matched by its app ID,
/// or by its title when it has none.
pub fn rule_for(view: &OpenView) -> RuleForm {
  let condition = if view.app_id.is_empty() {
    Condition {
      field: MatchField::Title,
      contains: false,
      value: view.title.clone(),
    }
  } else {
    Condition {
      field: MatchField::AppId,
      contains: false,
      value: view.app_id.clone(),
    }
  };
  RuleForm {
    event: RuleEvent::Created,
    matcher: Matcher::Simple(SimpleMatcher {
      any: false,
      conditions: vec![condition],
    }),
    action: ActionKind::Maximize,
    arguments: Vec::new(),
    enabled: false,
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  fn rule(text: &str) -> WindowRule {
    WindowRule::try_from(text.to_owned()).unwrap()
  }

  #[test]
  fn every_action_round_trips_through_its_fields() {
    for text in [
      "on created if app_id is \"foot\" then maximize",
      "on maximized if all then unmaximize",
      "on minimized if title contains \"x\" then unminimize",
      "on created if app_id is a then minimize",
      "on created if app_id is a then snap top_left",
      "on created if app_id is a then set alpha 0.85",
      "on created if app_id is a then set sticky",
      "on created if app_id is a then set always_on_top",
      "on created if app_id is a then set always_on_bottom",
      "on created if app_id is a then assign_workspace 2 0",
      "on created if app_id is a then move 10 -20",
      "on created if app_id is a then resize 800 600",
      "on created if app_id is a then set geometry 0 0 800 600",
      "on created if app_id is a then set geometry_ppt 10 0 50 100",
      "on created if app_id is a then set geometry 800x600-10+20",
      "on created if app_id is a then start_on_output \"Dell U2720Q\"",
      "on fullscreened if (type is panel | !focusable) then set sticky",
    ] {
      let form = RuleForm::of(&rule(text));
      let again = RuleForm::of(&rule(&form.text()));
      assert_eq!(form, again, "{text} -> {}", form.text());
      let parsed = rule(&form.text());
      assert_eq!(parsed.event(), form.event, "{text}");
    }
    let form = RuleForm::of(&rule(
      "on fullscreened if (type is panel | !focusable) then set sticky",
    ));
    assert_eq!(
      form.matcher,
      Matcher::Custom("(type is panel | !focusable)".into())
    );
    let output = RuleForm::of(&rule(
      "on created if app_id is a then start_on_output \"Dell U2720Q\"",
    ));
    assert_eq!(output.arguments, ["Dell U2720Q"]);
    assert!(output.text().ends_with("start_on_output \"Dell U2720Q\""));
  }

  #[test]
  fn conditions_make_a_matcher_and_a_rule_turned_off_a_mapping() {
    let mut form = RuleForm::of(&rule("on created if all then maximize"));
    let Matcher::Simple(simple) = &mut form.matcher else {
      panic!("all is a list");
    };
    assert!(simple.conditions.is_empty());
    simple.conditions.push(Condition {
      field: MatchField::Title,
      contains: true,
      value: "Picture in \"picture\"".into(),
    });
    simple.conditions.push(Condition {
      field: MatchField::AppId,
      contains: false,
      value: "firefox".into(),
    });
    let text = form.text();
    assert_eq!(
      text,
      "on created if title contains \"Picture in \\\"picture\\\"\" & \
       app_id is \"firefox\" then maximize"
    );
    let parsed = rule(&text);
    let view = ViewProperties {
      app_id: "firefox",
      title: "Picture in \"picture\"",
      ..ViewProperties::default()
    };
    assert!(parsed.matches_view(&view));
    assert!(form.yaml().is_string());
    form.enabled = false;
    let yaml = form.yaml();
    assert_eq!(yaml["enabled"], serde_yaml::Value::Bool(false));
    let back: WindowRule = serde_yaml::from_value(yaml).unwrap();
    assert!(!back.enabled());
    let changed = form.clone().with_action(ActionKind::Workspace, "DP-1");
    assert_eq!(changed.arguments, ["0", "0"]);
    let output = form.with_action(ActionKind::Output, "DP-1");
    assert_eq!(output.arguments, ["DP-1"]);
    for kind in ActionKind::ALL {
      assert_eq!(ActionKind::named(kind.name()), Some(kind));
      let filled = RuleForm::of(&rule("on created if all then maximize"))
        .with_action(kind, "DP-1");
      assert!(
        WindowRule::try_from(filled.text()).is_ok(),
        "{kind:?}: {}",
        filled.text()
      );
      assert_eq!(kind.arguments().len(), kind.defaults("DP-1").len());
    }
  }

  #[test]
  fn open_views_are_read_and_matched() {
    let reply = json!([
      {"id": 3, "app-id": "foot", "title": "~/dev", "type": "toplevel",
       "fullscreen": false, "activated": true, "minimized": false,
       "focusable": true, "mapped": true, "tiled-edges": 15},
      {"id": 4, "app-id": "", "title": "Picture", "type": "toplevel"},
      {"title": "no id"}
    ]);
    let views = OpenView::list(&reply);
    assert_eq!(views.len(), 2);
    assert_eq!(views[0].name(), "foot — ~/dev");
    assert!(!views[0].properties().floating);
    assert!(views[0].properties().tiled_left);
    assert!(views[1].properties().floating);
    let foot = rule("on created if app_id is \"foot\" then maximize");
    assert!(foot.matches_view(&views[0].properties()));
    assert!(!foot.matches_view(&views[1].properties()));
    let new = rule_for(&views[1]);
    assert!(!new.enabled);
    assert_eq!(
      new.text(),
      "on created if title is \"Picture\" then maximize"
    );
    let added = rule(&rule_for(&views[0]).text());
    assert!(added.matches_view(&views[0].properties()));
    assert_eq!(field_named("title"), Some(MatchField::Title));
    assert_eq!(event_label(RuleEvent::Created), "opens");
  }
}
