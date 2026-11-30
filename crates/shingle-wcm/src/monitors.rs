//! The Monitors page's model: the outputs as Shingle drives them, the
//! layout the user drags them into, snapping, gaps and overlaps, and
//! the `outputs` entries that layout becomes (docs/design/wcm.md,
//! "Monitors").

use std::time::{Duration, Instant};

use serde_json::Value;
use shingle_config::{OutputConfig, OutputMode, OutputPosition, ShingleConfig};

/// How long an applied layout waits for "Keep" before it is reverted,
/// as GNOME's display settings do.
pub const TRIAL: Duration = Duration::from_secs(15);

/// A display mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
  /// Width in physical pixels.
  pub width: u32,
  /// Height in physical pixels.
  pub height: u32,
  /// Refresh rate in millihertz; 0 when unknown.
  pub refresh_mhz: u32,
  /// Whether the display prefers it.
  pub preferred: bool,
}

impl Mode {
  /// `2560 × 1440 · 59.95 Hz`.
  pub fn label(&self) -> String {
    let size = format!("{} × {}", self.width, self.height);
    if self.refresh_mhz == 0 {
      return size;
    }
    let hertz = f64::from(self.refresh_mhz) / 1000.0;
    format!(
      "{size} · {} Hz",
      crate::value::format_number((hertz * 100.0).round() / 100.0)
    )
  }

  /// Whether `self` and `other` are the same size and rate.
  pub fn same(&self, other: &Self) -> bool {
    (self.width, self.height, self.refresh_mhz)
      == (other.width, other.height, other.refresh_mhz)
  }
}

/// A rectangle of the layout in logical pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
  /// Left edge.
  pub x: i32,
  /// Top edge.
  pub y: i32,
  /// Width.
  pub width: i32,
  /// Height.
  pub height: i32,
}

impl Rect {
  /// The right edge, exclusive.
  pub fn right(&self) -> i32 {
    self.x + self.width
  }

  /// The bottom edge, exclusive.
  pub fn bottom(&self) -> i32 {
    self.y + self.height
  }

  /// Whether the two share any area.
  pub fn overlaps(&self, other: &Self) -> bool {
    self.x < other.right()
      && other.x < self.right()
      && self.y < other.bottom()
      && other.y < self.bottom()
  }

  /// Whether the two share an edge of some length, or overlap: the
  /// pointer can cross between them.
  pub fn touches(&self, other: &Self) -> bool {
    let spans = |a0: i32, a1: i32, b0: i32, b1: i32| a0 < b1 && b0 < a1;
    let side = (self.right() == other.x || other.right() == self.x)
      && spans(self.y, self.bottom(), other.y, other.bottom());
    let stacked = (self.bottom() == other.y || other.bottom() == self.y)
      && spans(self.x, self.right(), other.x, other.right());
    side || stacked || self.overlaps(other)
  }
}

/// One output as the page shows and edits it.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
  /// The connector name, such as `DP-1`.
  pub name: String,
  /// Make and model.
  pub description: String,
  /// Whether it is on.
  pub enabled: bool,
  /// Left edge in the layout.
  pub x: i32,
  /// Top edge in the layout.
  pub y: i32,
  /// The mode it runs, physical.
  pub mode: Mode,
  /// The modes the display offers; empty in nested and headless.
  pub modes: Vec<Mode>,
  /// The scale.
  pub scale: f64,
  /// Wayfire's transform name: `normal`, `90`, `180`, `270`,
  /// `flipped`, `90_flipped`...
  pub transform: String,
  /// Variable refresh rate.
  pub vrr: bool,
}

/// Whether `transform` turns the output a quarter.
pub fn quarter_turn(transform: &str) -> bool {
  let digits = transform
    .chars()
    .filter(char::is_ascii_digit)
    .collect::<String>();
  matches!(digits.as_str(), "90" | "270")
}

impl Monitor {
  /// The logical size in the layout: the mode over the scale, turned.
  pub fn size(&self) -> (i32, i32) {
    let scale = if self.scale.is_finite() && self.scale > 0.0 {
      self.scale
    } else {
      1.0
    };
    let width = (f64::from(self.mode.width) / scale).round() as i32;
    let height = (f64::from(self.mode.height) / scale).round() as i32;
    if quarter_turn(&self.transform) {
      (height.max(1), width.max(1))
    } else {
      (width.max(1), height.max(1))
    }
  }

  /// Its rectangle in the layout.
  pub fn rect(&self) -> Rect {
    let (width, height) = self.size();
    Rect {
      x: self.x,
      y: self.y,
      width,
      height,
    }
  }
}

/// Where the outputs came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
  /// `shingle/list-outputs`, with modes.
  Shingle,
  /// Wayfire's `window-rules/list-outputs`: names and geometry only.
  Wayfire,
  /// wlr-output-management, without IPC: outputs and modes.
  Wayland,
  /// The config's `outputs` entries, when no compositor answers.
  Config,
}

fn mode_of(value: &Value) -> Mode {
  let number =
    |name: &str| value.get(name).and_then(Value::as_u64).unwrap_or(0) as u32;
  Mode {
    width: number("width"),
    height: number("height"),
    refresh_mhz: number("refresh"),
    preferred: value
      .get("preferred")
      .and_then(Value::as_bool)
      .unwrap_or(false),
  }
}

fn geometry(value: &Value) -> Rect {
  let number = |name: &str| {
    value
      .get("geometry")
      .and_then(|geometry| geometry.get(name))
      .and_then(Value::as_i64)
      .unwrap_or(0) as i32
  };
  Rect {
    x: number("x"),
    y: number("y"),
    width: number("width"),
    height: number("height"),
  }
}

/// The outputs of a `shingle/list-outputs` reply.
pub fn from_shingle(reply: &Value) -> Vec<Monitor> {
  let text = |output: &Value, name: &str| {
    output
      .get(name)
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_owned()
  };
  reply
    .get("outputs")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .map(|output| {
      let rect = geometry(output);
      Monitor {
        name: text(output, "name"),
        description: text(output, "description"),
        enabled: output
          .get("enabled")
          .and_then(Value::as_bool)
          .unwrap_or(true),
        x: rect.x,
        y: rect.y,
        mode: output.get("current-mode").map(mode_of).unwrap_or(Mode {
          width: 1280,
          height: 720,
          refresh_mhz: 0,
          preferred: false,
        }),
        modes: output
          .get("modes")
          .and_then(Value::as_array)
          .into_iter()
          .flatten()
          .map(mode_of)
          .collect(),
        scale: output.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
        transform: output
          .get("transform")
          .and_then(Value::as_str)
          .unwrap_or("normal")
          .to_owned(),
        vrr: output.get("vrr").and_then(Value::as_bool).unwrap_or(false),
      }
    })
    .collect()
}

/// The outputs of Wayfire's `window-rules/list-outputs` reply, at
/// scale 1, since it gives no more.
pub fn from_wayfire(reply: &Value) -> Vec<Monitor> {
  reply
    .as_array()
    .into_iter()
    .flatten()
    .map(|output| {
      let rect = geometry(output);
      Monitor {
        name: output
          .get("name")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_owned(),
        description: String::new(),
        enabled: true,
        x: rect.x,
        y: rect.y,
        mode: Mode {
          width: rect.width.max(1) as u32,
          height: rect.height.max(1) as u32,
          refresh_mhz: 0,
          preferred: false,
        },
        modes: Vec::new(),
        scale: 1.0,
        transform: "normal".into(),
        vrr: false,
      }
    })
    .collect()
}

/// The named `outputs` entries of the config, or its default output
/// when there are none, with automatic positions laid out left to right
/// after the fixed ones.
pub fn from_config(config: &ShingleConfig) -> Vec<Monitor> {
  let mut entries = config.outputs.clone();
  if entries.is_empty() {
    let mut output = config.output.clone();
    // The name of the nested and headless output, shingle::OUTPUT_NAME.
    output.name = Some("HEADLESS-1".into());
    entries.push(output);
  }
  let mut monitors = entries
    .iter()
    .map(|entry| {
      let (width, height) = match entry.mode {
        OutputMode::Explicit { width, height, .. } => (width, height),
        _ => (
          (f64::from(entry.width) * entry.scale).round() as u32,
          (f64::from(entry.height) * entry.scale).round() as u32,
        ),
      };
      let refresh_mhz = match entry.mode {
        OutputMode::Explicit { refresh_mhz, .. } => refresh_mhz,
        _ => 0,
      };
      let (x, y) = match entry.position {
        OutputPosition::Fixed { x, y } => (x, y),
        OutputPosition::Auto => (i32::MIN, 0),
      };
      Monitor {
        name: entry.name.clone().unwrap_or_default(),
        description: String::new(),
        enabled: entry.mode != OutputMode::Off,
        x,
        y,
        mode: Mode {
          width,
          height,
          refresh_mhz,
          preferred: false,
        },
        modes: Vec::new(),
        scale: entry.scale,
        transform: entry.transform.clone(),
        vrr: entry.vrr,
      }
    })
    .collect::<Vec<_>>();
  let mut next = monitors
    .iter()
    .filter(|monitor| monitor.x != i32::MIN)
    .map(|monitor| monitor.rect().right())
    .max()
    .unwrap_or(0);
  for monitor in &mut monitors {
    if monitor.x == i32::MIN {
      monitor.x = next;
      next += monitor.size().0;
    }
  }
  monitors
}

/// Where the monitor at `index` lands when dragged to (`x`, `y`): each
/// axis snaps to the nearest edge of another enabled monitor within
/// `threshold`, beside it or aligned with it.
pub fn snap(
  monitors: &[Monitor],
  index: usize,
  x: i32,
  y: i32,
  threshold: i32,
) -> (i32, i32) {
  let (width, height) = monitors[index].size();
  let mut best_x = (threshold + 1, x);
  let mut best_y = (threshold + 1, y);
  for (other_index, other) in monitors.iter().enumerate() {
    if other_index == index || !other.enabled {
      continue;
    }
    let rect = other.rect();
    for candidate in
      [rect.x - width, rect.right(), rect.x, rect.right() - width]
    {
      let distance = (candidate - x).abs();
      if distance < best_x.0 {
        best_x = (distance, candidate);
      }
    }
    for candidate in [
      rect.y - height,
      rect.bottom(),
      rect.y,
      rect.bottom() - height,
    ] {
      let distance = (candidate - y).abs();
      if distance < best_y.0 {
        best_y = (distance, candidate);
      }
    }
  }
  (best_x.1, best_y.1)
}

/// What is wrong with a layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Problem {
  /// Two outputs share area.
  Overlap(String, String),
  /// These outputs touch none of the others, so the pointer cannot
  /// cross to them.
  Gap(Vec<String>),
}

impl Problem {
  /// The warning shown under the layout.
  pub fn message(&self) -> String {
    match self {
      Self::Overlap(a, b) => format!("{a} and {b} overlap."),
      Self::Gap(names) => format!(
        "{} {} not touch the others; the pointer cannot cross a gap.",
        names.join(", "),
        if names.len() == 1 { "does" } else { "do" }
      ),
    }
  }
}

/// The overlaps and gaps of the enabled monitors. A gap is reported for
/// every group of outputs that is not connected to the first output's
/// group.
pub fn problems(monitors: &[Monitor]) -> Vec<Problem> {
  let enabled = monitors
    .iter()
    .filter(|monitor| monitor.enabled)
    .collect::<Vec<_>>();
  let mut problems = Vec::new();
  for (index, first) in enabled.iter().enumerate() {
    for second in &enabled[index + 1..] {
      if first.rect().overlaps(&second.rect()) {
        problems
          .push(Problem::Overlap(first.name.clone(), second.name.clone()));
      }
    }
  }
  if enabled.len() > 1 {
    let mut reached = vec![false; enabled.len()];
    reached[0] = true;
    let mut queue = vec![0];
    while let Some(current) = queue.pop() {
      for next in 0..enabled.len() {
        if !reached[next]
          && enabled[current].rect().touches(&enabled[next].rect())
        {
          reached[next] = true;
          queue.push(next);
        }
      }
    }
    let apart = enabled
      .iter()
      .zip(&reached)
      .filter(|(_, reached)| !**reached)
      .map(|(monitor, _)| monitor.name.clone())
      .collect::<Vec<_>>();
    if !apart.is_empty() {
      problems.push(Problem::Gap(apart));
    }
  }
  problems
}

/// The layout moved so that the enabled outputs start at (0, 0), as
/// Shingle's layout has no negative coordinates to spare.
pub fn normalized(monitors: &[Monitor]) -> Vec<Monitor> {
  let enabled = monitors.iter().filter(|monitor| monitor.enabled);
  let min_x = enabled.clone().map(|monitor| monitor.x).min().unwrap_or(0);
  let min_y = enabled.map(|monitor| monitor.y).min().unwrap_or(0);
  monitors
    .iter()
    .map(|monitor| Monitor {
      x: monitor.x - min_x,
      y: monitor.y - min_y,
      ..monitor.clone()
    })
    .collect()
}

/// `config` with `monitors` written as Shingle reads outputs: one named
/// entry each with a fixed position, scale, transform and VRR; `mode:
/// off` for a disabled one, and the mode as a size and rate when it
/// differs from `live`'s, otherwise the entry's own mode is kept.
pub fn write(
  config: &ShingleConfig,
  monitors: &[Monitor],
  live: &[Monitor],
) -> ShingleConfig {
  let mut config = config.clone();
  for monitor in normalized(monitors) {
    let index = match config
      .outputs
      .iter()
      .position(|entry| entry.name.as_deref() == Some(monitor.name.as_str()))
    {
      Some(index) => index,
      None => {
        config
          .outputs
          .push(OutputConfig::named(monitor.name.clone()));
        config.outputs.len() - 1
      }
    };
    let entry = &mut config.outputs[index];
    let before = live.iter().find(|old| old.name == monitor.name);
    if !monitor.enabled {
      entry.mode = OutputMode::Off;
    } else if entry.mode == OutputMode::Off
      || before.is_none_or(|before| !before.mode.same(&monitor.mode))
    {
      entry.mode = OutputMode::Explicit {
        width: monitor.mode.width,
        height: monitor.mode.height,
        refresh_mhz: monitor.mode.refresh_mhz,
      };
    }
    entry.set_position(OutputPosition::Fixed {
      x: monitor.x,
      y: monitor.y,
    });
    entry.scale = monitor.scale;
    entry.transform = monitor.transform.clone();
    entry.vrr = monitor.vrr;
  }
  config
}

/// Maps the layout into a canvas: layout point times `scale` plus
/// `offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
  /// Canvas pixels per layout pixel.
  pub scale: f32,
  /// The canvas position of layout (0, 0).
  pub offset: (f32, f32),
}

impl Fit {
  /// The fit that centres every monitor in a `width` by `height` canvas
  /// with `margin` around them.
  pub fn new(
    monitors: &[Monitor],
    width: f32,
    height: f32,
    margin: f32,
  ) -> Self {
    let rects = monitors.iter().map(Monitor::rect).collect::<Vec<_>>();
    let left = rects.iter().map(|rect| rect.x).min().unwrap_or(0) as f32;
    let top = rects.iter().map(|rect| rect.y).min().unwrap_or(0) as f32;
    let right = rects.iter().map(Rect::right).max().unwrap_or(1) as f32;
    let bottom = rects.iter().map(Rect::bottom).max().unwrap_or(1) as f32;
    let span_x = (right - left).max(1.0);
    let span_y = (bottom - top).max(1.0);
    let scale = ((width - 2.0 * margin) / span_x)
      .min((height - 2.0 * margin) / span_y)
      .max(0.001);
    Self {
      scale,
      offset: (
        (width - span_x * scale) / 2.0 - left * scale,
        (height - span_y * scale) / 2.0 - top * scale,
      ),
    }
  }

  /// A layout point in the canvas.
  pub fn to_canvas(self, x: i32, y: i32) -> (f32, f32) {
    (
      x as f32 * self.scale + self.offset.0,
      y as f32 * self.scale + self.offset.1,
    )
  }

  /// A canvas point in the layout.
  pub fn to_layout(self, x: f32, y: f32) -> (i32, i32) {
    (
      ((x - self.offset.0) / self.scale).round() as i32,
      ((y - self.offset.1) / self.scale).round() as i32,
    )
  }
}

/// An applied layout waiting for "Keep".
#[derive(Clone, Debug)]
pub struct Trial {
  /// When it reverts on its own.
  pub deadline: Instant,
  /// The config before it was applied.
  pub previous: ShingleConfig,
}

impl Trial {
  /// A trial started `now` from `previous`.
  pub fn new(previous: ShingleConfig, now: Instant) -> Self {
    Self {
      deadline: now + TRIAL,
      previous,
    }
  }

  /// Whole seconds left, rounded up; 0 once it has run out.
  pub fn seconds_left(&self, now: Instant) -> u64 {
    let left = self.deadline.saturating_duration_since(now);
    left.as_millis().div_ceil(1000) as u64
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  fn monitor(name: &str, x: i32, y: i32, width: u32, height: u32) -> Monitor {
    Monitor {
      name: name.into(),
      description: String::new(),
      enabled: true,
      x,
      y,
      mode: Mode {
        width,
        height,
        refresh_mhz: 60000,
        preferred: true,
      },
      modes: Vec::new(),
      scale: 1.0,
      transform: "normal".into(),
      vrr: false,
    }
  }

  #[test]
  fn sizes_follow_scale_and_quarter_turns() {
    let mut output = monitor("DP-1", 0, 0, 2560, 1440);
    assert_eq!(output.size(), (2560, 1440));
    output.scale = 1.25;
    assert_eq!(output.size(), (2048, 1152));
    output.transform = "90".into();
    assert_eq!(output.size(), (1152, 2048));
    output.transform = "270_flipped".into();
    assert_eq!(output.size(), (1152, 2048));
    output.transform = "flipped".into();
    assert_eq!(output.size(), (2048, 1152));
    assert_eq!(
      Mode {
        width: 2560,
        height: 1440,
        refresh_mhz: 59951,
        preferred: false
      }
      .label(),
      "2560 × 1440 · 59.95 Hz"
    );
  }

  #[test]
  fn a_drag_snaps_beside_and_aligned_with_the_others() {
    let monitors = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1900, 30, 1280, 1024),
    ];
    // Near the right edge and the top: both snap.
    assert_eq!(snap(&monitors, 1, 1900, 10, 40), (1920, 0));
    // Far from everything: unchanged.
    assert_eq!(snap(&monitors, 1, 2500, 500, 40), (2500, 500));
    // Left of DP-1, bottoms aligned.
    assert_eq!(snap(&monitors, 1, -1270, 60, 40), (-1280, 56));
    // A disabled monitor is no target.
    let mut off = monitors.clone();
    off[0].enabled = false;
    assert_eq!(snap(&off, 1, 1900, 10, 40), (1900, 10));
  }

  #[test]
  fn overlaps_and_gaps_are_reported() {
    let joined = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1920, 0, 1280, 1024),
    ];
    assert!(problems(&joined).is_empty());
    let overlapping = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1000, 0, 1280, 1024),
    ];
    assert_eq!(
      problems(&overlapping),
      [Problem::Overlap("DP-1".into(), "DP-2".into())]
    );
    let apart = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 2000, 0, 1280, 1024),
      monitor("DP-3", 3280, 0, 800, 600),
    ];
    let found = problems(&apart);
    assert_eq!(found, [Problem::Gap(vec!["DP-2".into(), "DP-3".into()])]);
    assert!(found[0].message().contains("do not touch"));
    // Corners only touching are a gap; a disabled monitor does not count.
    let corner = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1920, 1080, 1280, 1024),
    ];
    assert_eq!(problems(&corner).len(), 1);
    let mut off = corner.clone();
    off[1].enabled = false;
    assert!(problems(&off).is_empty());
  }

  #[test]
  fn the_layout_is_written_as_named_outputs_at_the_origin() {
    let live = vec![
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1920, 0, 2560, 1440),
    ];
    let mut staged = live.clone();
    staged[0].x = -1920;
    staged[1].x = 0;
    staged[1].scale = 1.5;
    staged[1].transform = "90".into();
    staged[1].vrr = true;
    staged[0].mode.refresh_mhz = 144000;
    let mut config = ShingleConfig::default();
    config.outputs.push(OutputConfig {
      mode: OutputMode::HighRr,
      ..OutputConfig::named("DP-2")
    });
    let written = write(&config, &staged, &live);
    assert_eq!(written.outputs.len(), 2);
    let entry = |name: &str| {
      written
        .outputs
        .iter()
        .find(|entry| entry.name.as_deref() == Some(name))
        .unwrap()
    };
    assert_eq!(entry("DP-1").position, OutputPosition::Fixed { x: 0, y: 0 });
    assert_eq!(
      entry("DP-2").position,
      OutputPosition::Fixed { x: 1920, y: 0 }
    );
    assert_eq!(
      entry("DP-1").mode,
      OutputMode::Explicit {
        width: 1920,
        height: 1080,
        refresh_mhz: 144000
      }
    );
    // An unchanged mode keeps the entry's own.
    assert_eq!(entry("DP-2").mode, OutputMode::HighRr);
    assert_eq!(entry("DP-2").scale, 1.5);
    assert_eq!(entry("DP-2").transform, "90");
    assert!(entry("DP-2").vrr);
    assert!(written.validate().is_ok());
    let mut off = staged.clone();
    off[0].enabled = false;
    let written = write(&config, &off, &live);
    assert_eq!(written.outputs[1].mode, OutputMode::Off);
  }

  #[test]
  fn outputs_are_read_from_shingle_wayfire_and_the_config() {
    let reply = json!({"outputs": [{
      "name": "DP-1", "description": "Dell U2720Q (DP-1)", "enabled": true,
      "geometry": {"x": 0, "y": 0, "width": 2048, "height": 1152},
      "scale": 1.25, "transform": "normal", "vrr": true,
      "current-mode": {"width": 2560, "height": 1440, "refresh": 59951},
      "modes": [{"width": 2560, "height": 1440, "refresh": 59951,
                 "preferred": true},
                {"width": 1920, "height": 1080, "refresh": 60000,
                 "preferred": false}],
    }]});
    let monitors = from_shingle(&reply);
    assert_eq!(monitors.len(), 1);
    assert_eq!(monitors[0].modes.len(), 2);
    assert!(monitors[0].modes[0].preferred && monitors[0].vrr);
    assert_eq!(monitors[0].size(), (2048, 1152));
    let wayfire = from_wayfire(&json!([{"name": "HDMI-A-1",
      "geometry": {"x": 10, "y": 0, "width": 1280, "height": 720}}]));
    assert_eq!(
      wayfire[0].rect(),
      Rect {
        x: 10,
        y: 0,
        width: 1280,
        height: 720
      }
    );
    let config = ShingleConfig {
      outputs: vec![
        OutputConfig {
          mode: OutputMode::Explicit {
            width: 1920,
            height: 1080,
            refresh_mhz: 0,
          },
          ..OutputConfig::named("A")
        },
        OutputConfig {
          position: OutputPosition::Fixed { x: 0, y: 0 },
          ..OutputConfig::named("B")
        },
      ],
      ..ShingleConfig::default()
    };
    let monitors = from_config(&config);
    // B is fixed at 0; A, automatic, goes after it.
    assert_eq!((monitors[0].x, monitors[1].x), (1280, 0));
    assert_eq!(from_config(&ShingleConfig::default()).len(), 1);
  }

  #[test]
  fn the_canvas_fit_centres_and_maps_back() {
    let monitors = [
      monitor("DP-1", 0, 0, 1920, 1080),
      monitor("DP-2", 1920, 0, 1920, 1080),
    ];
    let fit = Fit::new(&monitors, 400.0, 200.0, 20.0);
    assert!((fit.scale - 360.0 / 3840.0).abs() < 1e-6);
    let (x, y) = fit.to_canvas(0, 0);
    assert!((x - 20.0).abs() < 1e-3);
    assert!((y - (200.0 - 1080.0 * fit.scale) / 2.0).abs() < 1e-3);
    assert_eq!(fit.to_layout(x, y), (0, 0));
    let trial = Trial::new(ShingleConfig::default(), Instant::now());
    assert_eq!(
      trial.seconds_left(trial.deadline - Duration::from_millis(14200)),
      15
    );
    assert_eq!(trial.seconds_left(trial.deadline), 0);
  }
}
