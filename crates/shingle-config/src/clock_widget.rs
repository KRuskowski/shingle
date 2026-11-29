//! The desktop clock and calendar widget, `shingle-clock`
//! (docs/design/clock-widget.md). Shingle starts it at session start
//! when `enabled` is set and restarts it after a crash; the widget reads
//! the rest of the section. Wayfire has no such widget, so a Wayfire
//! import reads Shingle's own `[shingle-clock]` section, which Wayfire
//! itself ignores, and leaves the widget off without it.

use std::path::PathBuf;

use serde::Deserialize;

use crate::ConfigError;

/// Where the widget sits on its output (`clock_widget.anchor`): the
/// edges of the layer surface that are anchored, `center` for none.
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ClockAnchor {
  /// In the middle of the output; margins do not apply.
  #[default]
  Center,
  /// Centred at the top edge.
  Top,
  /// Centred at the bottom edge.
  Bottom,
  /// Centred at the left edge.
  Left,
  /// Centred at the right edge.
  Right,
  /// In the top left corner.
  TopLeft,
  /// In the top right corner.
  TopRight,
  /// In the bottom left corner.
  BottomLeft,
  /// In the bottom right corner.
  BottomRight,
}

impl ClockAnchor {
  /// Every anchor, in the order the config documents them.
  pub const ALL: [Self; 9] = [
    Self::Center,
    Self::Top,
    Self::Bottom,
    Self::Left,
    Self::Right,
    Self::TopLeft,
    Self::TopRight,
    Self::BottomLeft,
    Self::BottomRight,
  ];

  /// The name the config uses, such as `top-left`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Center => "center",
      Self::Top => "top",
      Self::Bottom => "bottom",
      Self::Left => "left",
      Self::Right => "right",
      Self::TopLeft => "top-left",
      Self::TopRight => "top-right",
      Self::BottomLeft => "bottom-left",
      Self::BottomRight => "bottom-right",
    }
  }

  /// The anchored edges: top, bottom, left and right.
  pub fn edges(self) -> [bool; 4] {
    match self {
      Self::Center => [false, false, false, false],
      Self::Top => [true, false, false, false],
      Self::Bottom => [false, true, false, false],
      Self::Left => [false, false, true, false],
      Self::Right => [false, false, false, true],
      Self::TopLeft => [true, false, true, false],
      Self::TopRight => [true, false, false, true],
      Self::BottomLeft => [false, true, true, false],
      Self::BottomRight => [false, true, false, true],
    }
  }
}

impl std::str::FromStr for ClockAnchor {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    let text = text.trim().to_lowercase().replace('_', "-");
    Self::ALL
      .into_iter()
      .find(|anchor| anchor.as_str() == text)
      .ok_or_else(|| {
        ConfigError::Invalid(format!(
          "clock_widget.anchor must be one of {}, not {text:?}",
          Self::ALL.map(Self::as_str).join(", ")
        ))
      })
  }
}

/// The first day of the calendar's weeks (`clock_widget.week_start`).
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
  /// Monday, as ISO 8601 and most of Europe.
  #[default]
  Monday,
  /// Tuesday.
  Tuesday,
  /// Wednesday.
  Wednesday,
  /// Thursday.
  Thursday,
  /// Friday.
  Friday,
  /// Saturday, as much of the Middle East.
  Saturday,
  /// Sunday, as the Americas.
  Sunday,
}

impl WeekStart {
  /// Every day, Monday first.
  pub const ALL: [Self; 7] = [
    Self::Monday,
    Self::Tuesday,
    Self::Wednesday,
    Self::Thursday,
    Self::Friday,
    Self::Saturday,
    Self::Sunday,
  ];

  /// The name the config uses, such as `monday`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Monday => "monday",
      Self::Tuesday => "tuesday",
      Self::Wednesday => "wednesday",
      Self::Thursday => "thursday",
      Self::Friday => "friday",
      Self::Saturday => "saturday",
      Self::Sunday => "sunday",
    }
  }

  /// The ISO 8601 day number: 1 for Monday to 7 for Sunday.
  pub fn iso_number(self) -> u32 {
    self as u32 + 1
  }
}

impl std::str::FromStr for WeekStart {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    let text = text.trim().to_lowercase();
    Self::ALL
      .into_iter()
      .find(|day| day.as_str() == text || day.as_str()[..3] == text)
      .ok_or_else(|| {
        ConfigError::Invalid(format!(
          "clock_widget.week_start must be a day such as monday, not \
           {text:?}"
        ))
      })
  }
}

/// What is drawn behind the widget (`clock_widget.panel`).
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ClockPanel {
  /// Nothing: the text stands on the wallpaper.
  #[default]
  None,
  /// A faint dark rounded panel with a hairline edge.
  Frosted,
}

impl ClockPanel {
  /// The name the config uses: `none` or `frosted`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::None => "none",
      Self::Frosted => "frosted",
    }
  }
}

impl std::str::FromStr for ClockPanel {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    match text.trim() {
      "none" => Ok(Self::None),
      "frosted" => Ok(Self::Frosted),
      other => Err(ConfigError::Invalid(format!(
        "clock_widget.panel must be none or frosted, not {other:?}"
      ))),
    }
  }
}

/// How the widget shows (`clock_widget.mode`).
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ClockMode {
  /// On the bottom layer, under the windows, clicks passing through.
  #[default]
  Desktop,
  /// An ordinary window (`xdg_toplevel`, app_id `shingle-clock`) that
  /// tiles like any other.
  Window,
}

impl ClockMode {
  /// The name the config uses: `desktop` or `window`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Desktop => "desktop",
      Self::Window => "window",
    }
  }
}

impl std::str::FromStr for ClockMode {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    match text.trim().to_lowercase().as_str() {
      "desktop" => Ok(Self::Desktop),
      "window" => Ok(Self::Window),
      other => Err(ConfigError::Invalid(format!(
        "clock_widget.mode must be desktop or window, not {other:?}"
      ))),
    }
  }
}

/// The widget's distance from the anchored edges, in logical pixels.
#[derive(
  Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize,
)]
#[serde(default, deny_unknown_fields)]
pub struct ClockMargins {
  /// From the top edge.
  pub top: i32,
  /// From the right edge.
  pub right: i32,
  /// From the bottom edge.
  pub bottom: i32,
  /// From the left edge.
  pub left: i32,
}

/// The `clock_widget` section.
#[derive(Clone, Debug, Deserialize, PartialEq, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClockWidgetConfig {
  /// Whether Shingle starts `shingle-clock` at session start and
  /// restarts it when it crashes; default false. The widget itself runs
  /// whenever it is started, so under Wayfire an `[autostart]` line
  /// starts it.
  pub enabled: bool,
  /// Whether it sits on the desktop under the windows or is a window
  /// of its own; default `desktop`. `shingle-clock --window` overrides
  /// it.
  pub mode: ClockMode,
  /// The output's name, such as `DP-1`; empty (the default) for the
  /// first output. Without that output the widget waits on the first.
  pub output: String,
  /// Where it sits; default `center`.
  pub anchor: ClockAnchor,
  /// The distance from the anchored edges.
  pub margins: ClockMargins,
  /// The height of the calendar in logical pixels, which the clock's
  /// digits match unless `clock_scale` is set; 24–1000; default 120.
  /// A window scales the whole to its size.
  pub size: f64,
  /// The digits' height as a fraction of the calendar's, 0.1–2; unset
  /// (the default) for 1 on the desktop, the same height, and 0.4 in a
  /// window, where the calendar is the main part.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub clock_scale: Option<f64>,
  /// The font family, found with fontdb; default `Fira Mono`, falling
  /// back to any monospace font.
  pub font: String,
  /// The weight of the digits, 100–900; default 700 (bold). The date
  /// and the calendar use the regular face.
  pub weight: u16,
  /// The colour of the text, `[r, g, b, a]` in 0–1; default white.
  pub color: [f64; 4],
  /// A 12-hour clock with am/pm; default false (24 hours).
  #[serde(alias = "12h")]
  pub twelve_hour: bool,
  /// Whether the seconds are shown; the widget then wakes every second
  /// instead of every minute. Default false.
  pub seconds: bool,
  /// Whether the date is shown above the digits; default false.
  pub show_date: bool,
  /// The date above the digits, in strftime's notation; default
  /// `%Y-%m-%d`, as tclock. Empty hides it too.
  pub date_format: String,
  /// The first day of the calendar's weeks; default `monday`.
  pub week_start: WeekStart,
  /// Whether ISO week numbers are shown left of the weeks; default
  /// false.
  pub week_numbers: bool,
  /// The iCalendar file whose events mark days with a dot; default
  /// unset, `$XDG_DATA_HOME/shingle/calendar.ics`.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub calendar_file: Option<PathBuf>,
  /// What is drawn behind the widget; default `none`.
  pub panel: ClockPanel,
  /// How often the calendar subscriptions of
  /// `$XDG_CONFIG_HOME/shingle/calendars.yaml` are fetched again, in
  /// minutes, 1–1440; default 15. The URLs themselves never appear in
  /// this config, which WCM shows and IPC reports.
  pub refresh_minutes: u32,
  /// The window mode's background, `[r, g, b, a]` in 0–1; default
  /// `#111111`, opaque.
  pub background: [f64; 4],
  /// The window mode's space around the clock and calendar on each
  /// side, as a fraction of the window's smaller side, 0–0.4; default
  /// 0.12. The desktop mode uses `margins`.
  pub padding: f64,
  /// The colour of the clock's digits (and of the date above them),
  /// `[r, g, b, a]` in 0–1; unset (`null`, the default) for `color`,
  /// which the calendar keeps.
  pub clock_color: Option<[f64; 4]>,
}

impl Default for ClockWidgetConfig {
  fn default() -> Self {
    Self {
      enabled: false,
      mode: ClockMode::Desktop,
      output: String::new(),
      anchor: ClockAnchor::Center,
      margins: ClockMargins::default(),
      size: 120.0,
      clock_scale: None,
      font: "Fira Mono".into(),
      weight: 700,
      color: [1.0, 1.0, 1.0, 1.0],
      twelve_hour: false,
      seconds: false,
      show_date: false,
      date_format: "%Y-%m-%d".into(),
      week_start: WeekStart::Monday,
      week_numbers: false,
      calendar_file: None,
      panel: ClockPanel::None,
      refresh_minutes: 15,
      background: [17.0 / 255.0, 17.0 / 255.0, 17.0 / 255.0, 1.0],
      padding: 0.12,
      clock_color: None,
    }
  }
}

/// The largest margin accepted, in logical pixels.
const MAX_MARGIN: i32 = 10_000;
/// The largest window padding accepted: 0.4 of the smaller side on
/// each side leaves a fifth for the clock and calendar.
const MAX_PADDING: f64 = 0.4;
/// The longest refresh interval accepted: a day.
const MAX_REFRESH_MINUTES: u32 = 1440;

impl ClockWidgetConfig {
  /// Checks the size, weight, margins and colour.
  pub fn validate(&self) -> Result<(), ConfigError> {
    let invalid = |message: &str| Err(ConfigError::Invalid(message.into()));
    if !self.size.is_finite() || !(24.0..=1000.0).contains(&self.size) {
      return invalid("clock_widget.size must be between 24 and 1000");
    }
    if self
      .clock_scale
      .is_some_and(|scale| !scale.is_finite() || !(0.1..=2.0).contains(&scale))
    {
      return invalid("clock_widget.clock_scale must be between 0.1 and 2");
    }
    if !(100..=900).contains(&self.weight) {
      return invalid("clock_widget.weight must be between 100 and 900");
    }
    let margins = self.margins;
    if [margins.top, margins.right, margins.bottom, margins.left]
      .iter()
      .any(|margin| margin.abs() > MAX_MARGIN)
    {
      return invalid("clock_widget.margins must be within 10000 pixels");
    }
    if self.color.iter().any(|component| {
      !component.is_finite() || !(0.0..=1.0).contains(component)
    }) {
      return invalid("clock_widget.color components must be between 0 and 1");
    }
    if self.background.iter().any(|component| {
      !component.is_finite() || !(0.0..=1.0).contains(component)
    }) {
      return invalid(
        "clock_widget.background components must be between 0 and 1",
      );
    }
    if !self.padding.is_finite() || !(0.0..=MAX_PADDING).contains(&self.padding)
    {
      return invalid("clock_widget.padding must be between 0 and 0.4");
    }
    if self.clock_color.is_some_and(|colour| {
      colour.iter().any(|component| {
        !component.is_finite() || !(0.0..=1.0).contains(component)
      })
    }) {
      return invalid(
        "clock_widget.clock_color components must be between 0 and 1",
      );
    }
    if self.font.trim().is_empty() {
      return invalid("clock_widget.font must name a family");
    }
    if !(1..=MAX_REFRESH_MINUTES).contains(&self.refresh_minutes) {
      return invalid(
        "clock_widget.refresh_minutes must be between 1 and 1440",
      );
    }
    Ok(())
  }

  /// Reads one option of a Wayfire file's `[shingle-clock]` section:
  /// the YAML keys, with `margin_top`, `margin_right`, `margin_bottom`
  /// and `margin_left` for the margins and colours in Wayfire's
  /// notation. Returns false for an unknown option.
  pub(crate) fn wayfire_option(
    &mut self,
    key: &str,
    value: &str,
  ) -> Result<bool, ConfigError> {
    let number = |value: &str| {
      value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| {
          ConfigError::Invalid(format!("invalid number {value:?}"))
        })
    };
    let integer = |value: &str| {
      value
        .trim()
        .parse::<i32>()
        .map_err(|_| ConfigError::Invalid(format!("invalid integer {value:?}")))
    };
    let boolean = |value: &str| match value.trim().to_lowercase().as_str() {
      "true" | "yes" | "on" | "1" => Ok(true),
      "false" | "no" | "off" | "0" => Ok(false),
      _ => Err(ConfigError::Invalid(format!("invalid boolean {value:?}"))),
    };
    match key {
      "enabled" => self.enabled = boolean(value)?,
      "mode" => self.mode = value.parse()?,
      "background" => self.background = crate::parse_color(value)?,
      "padding" => self.padding = number(value)?,
      "clock_color" => {
        self.clock_color = if value.trim().is_empty() {
          None
        } else {
          Some(crate::parse_color(value)?)
        }
      }
      "output" => self.output = value.trim().to_owned(),
      "anchor" => self.anchor = value.parse()?,
      "margin_top" => self.margins.top = integer(value)?,
      "margin_right" => self.margins.right = integer(value)?,
      "margin_bottom" => self.margins.bottom = integer(value)?,
      "margin_left" => self.margins.left = integer(value)?,
      "size" => self.size = number(value)?,
      "font" => self.font = value.trim().to_owned(),
      "weight" => {
        self.weight = value.trim().parse().map_err(|_| {
          ConfigError::Invalid(format!("invalid weight {value:?}"))
        })?
      }
      "color" => self.color = crate::parse_color(value)?,
      "twelve_hour" | "12h" => self.twelve_hour = boolean(value)?,
      "seconds" => self.seconds = boolean(value)?,
      "date_format" => self.date_format = value.to_owned(),
      "show_date" => self.show_date = boolean(value)?,
      "clock_scale" => {
        self.clock_scale = if value.trim().is_empty() {
          None
        } else {
          Some(number(value)?)
        }
      }
      "week_start" => self.week_start = value.parse()?,
      "week_numbers" => self.week_numbers = boolean(value)?,
      "calendar_file" => {
        self.calendar_file =
          (!value.trim().is_empty()).then(|| value.trim().into())
      }
      "panel" => self.panel = value.parse()?,
      "refresh_minutes" => {
        self.refresh_minutes = value.trim().parse().map_err(|_| {
          ConfigError::Invalid(format!("invalid minutes {value:?}"))
        })?
      }
      _ => return Ok(false),
    }
    Ok(true)
  }
}

#[cfg(test)]
mod tests {
  use crate::{ConfigFormat, ShingleConfig};

  use super::*;

  #[test]
  fn the_section_is_optional_partial_and_off_by_default() {
    let config = ShingleConfig::parse("{}", ConfigFormat::Yaml).unwrap();
    assert_eq!(config.clock_widget, ClockWidgetConfig::default());
    assert!(!config.clock_widget.enabled);
    let config = ShingleConfig::parse(
      "clock_widget:\n  enabled: true\n  anchor: top-right\n  margins: \
       {top: 40, right: 60}\n  size: 96\n  12h: true\n  week_start: \
       sunday\n  color: [0.7, 0.9, 0.4, 1]\n  panel: frosted\n  \
       calendar_file: /tmp/x.ics\n",
      ConfigFormat::Yaml,
    )
    .unwrap();
    let clock = &config.clock_widget;
    assert!(clock.enabled);
    assert_eq!(clock.anchor, ClockAnchor::TopRight);
    assert_eq!(clock.margins.top, 40);
    assert_eq!(clock.margins.left, 0);
    assert_eq!(clock.size, 96.0);
    assert!(clock.twelve_hour);
    assert_eq!(clock.week_start, WeekStart::Sunday);
    assert_eq!(clock.panel, ClockPanel::Frosted);
    assert_eq!(clock.font, "Fira Mono");
    assert_eq!(clock.calendar_file, Some("/tmp/x.ics".into()));
    assert_eq!(clock.refresh_minutes, 15);
    assert_eq!(clock.mode, ClockMode::Desktop);
    assert!(!clock.show_date);
    assert_eq!(clock.clock_scale, None);
    assert_eq!(clock.padding, 0.12);
    assert_eq!(clock.clock_color, None);
    let config = ShingleConfig::parse(
      "clock_widget: {padding: 0, clock_color: [0, 1, 0, 1]}",
      ConfigFormat::Yaml,
    )
    .unwrap();
    assert_eq!(config.clock_widget.padding, 0.0);
    assert_eq!(config.clock_widget.clock_color, Some([0.0, 1.0, 0.0, 1.0]));
    assert_eq!(clock.background[3], 1.0);
    let config = ShingleConfig::parse(
      "clock_widget: {mode: window, background: [0.1, 0.2, 0.3, 1]}",
      ConfigFormat::Yaml,
    )
    .unwrap();
    assert_eq!(config.clock_widget.mode, ClockMode::Window);
    assert_eq!(config.clock_widget.background, [0.1, 0.2, 0.3, 1.0]);
  }

  #[test]
  fn out_of_range_values_are_refused() {
    for text in [
      "clock_widget: {size: 10}",
      "clock_widget: {weight: 1000}",
      "clock_widget: {color: [2, 0, 0, 1]}",
      "clock_widget: {margins: {top: 20000}}",
      "clock_widget: {font: ' '}",
      "clock_widget: {anchor: middle}",
      "clock_widget: {colour: [1, 1, 1, 1]}",
      "clock_widget: {refresh_minutes: 0}",
      "clock_widget: {mode: tile}",
      "clock_widget: {clock_scale: 0.05}",
      "clock_widget: {clock_scale: 3}",
      "clock_widget: {padding: 0.5}",
      "clock_widget: {padding: -0.1}",
      "clock_widget: {clock_color: [0, 2, 0, 1]}",
      "clock_widget: {background: [0, 0, 2, 1]}",
      "clock_widget: {refresh_minutes: 1441}",
    ] {
      assert!(
        ShingleConfig::parse(text, ConfigFormat::Yaml).is_err(),
        "{text}"
      );
    }
  }

  #[test]
  fn the_section_round_trips_through_yaml() {
    let mut config = ShingleConfig::default();
    config.clock_widget.enabled = true;
    config.clock_widget.anchor = ClockAnchor::BottomLeft;
    config.clock_widget.week_numbers = true;
    let yaml = config.to_yaml().unwrap();
    let parsed = ShingleConfig::parse(&yaml, ConfigFormat::Yaml).unwrap();
    assert_eq!(parsed.clock_widget, config.clock_widget);
  }

  #[test]
  fn names_parse_in_any_case() {
    assert_eq!(
      "Bottom_Right".parse::<ClockAnchor>().unwrap(),
      ClockAnchor::BottomRight
    );
    assert_eq!("sun".parse::<WeekStart>().unwrap(), WeekStart::Sunday);
    assert_eq!(WeekStart::Sunday.iso_number(), 7);
    assert!("someday".parse::<WeekStart>().is_err());
    assert_eq!(ClockAnchor::TopLeft.edges(), [true, false, true, false]);
  }

  #[test]
  fn a_wayfire_file_reads_the_shingle_clock_section() {
    let (config, warnings) = ShingleConfig::parse_with_warnings(
      "[shingle-clock]\nenabled = true\nanchor = top-left\nmargin_left = \
       30\ncolor = \\#B5E853FF\nseconds = true\nweek_numbers = yes\n\
       refresh_minutes = 5\nmode = window\nbackground = \\#202020\n\
       show_date = true\nclock_scale = 0.5\npadding = 0.2\n\
       clock_color = \\#B5E853\n",
      ConfigFormat::Wayfire,
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let clock = &config.clock_widget;
    assert!(clock.enabled && clock.seconds && clock.week_numbers);
    assert_eq!(clock.anchor, ClockAnchor::TopLeft);
    assert_eq!(clock.margins.left, 30);
    assert_eq!(clock.refresh_minutes, 5);
    assert_eq!(clock.mode, ClockMode::Window);
    assert!(clock.show_date);
    assert_eq!(clock.clock_scale, Some(0.5));
    assert_eq!(clock.padding, 0.2);
    let green = clock.clock_color.unwrap();
    assert!((green[0] - 181.0 / 255.0).abs() < 1e-9 && green[3] == 1.0);
    assert!((clock.background[0] - 32.0 / 255.0).abs() < 1e-9);
    assert!((clock.color[1] - 232.0 / 255.0).abs() < 1e-9);
    let (config, _) =
      ShingleConfig::parse_with_warnings("[core]\n", ConfigFormat::Wayfire)
        .unwrap();
    assert!(!config.clock_widget.enabled);
  }
}
