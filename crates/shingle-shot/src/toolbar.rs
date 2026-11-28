//! The toolbar's buttons and where it sits beside the region.

use shingle_config::ScreenshotTool;

use crate::geometry::{Point, Rect, Scale};

/// A button's side in logical pixels.
pub const BUTTON: f64 = 30.0;
/// The space between buttons.
pub const GAP: f64 = 2.0;
/// The space around the buttons inside the bar.
pub const PADDING: f64 = 6.0;
/// The width of a separator between groups.
pub const SEPARATOR: f64 = 11.0;
/// The space between the region and the bar, and the bar and the
/// output's edge.
pub const MARGIN: f64 = 10.0;

/// What a click chooses while choosing: the capture mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
  /// A dragged rectangle.
  #[default]
  Region,
  /// The window under the pointer.
  Window,
  /// The output under the pointer.
  Screen,
}

impl Mode {
  /// Every mode, in the bars' order.
  pub const ALL: [Self; 3] = [Self::Region, Self::Window, Self::Screen];

  /// The name the trace and the labels use.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Region => "region",
      Self::Window => "window",
      Self::Screen => "screen",
    }
  }

  /// The button's label.
  pub fn label(self) -> &'static str {
    match self {
      Self::Region => "Region",
      Self::Window => "Window",
      Self::Screen => "Screen",
    }
  }
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
  /// Switches the capture mode.
  Mode(Mode),
  /// Picks a tool.
  Tool(ScreenshotTool),
  /// Picks the colour preset of this index.
  Colour(usize),
  /// Steps the stroke width through thin, medium and thick.
  Width,
  /// Undoes the last change.
  Undo,
  /// Redoes it.
  Redo,
  /// Copies and closes.
  Copy,
  /// Saves and closes.
  Save,
}

/// The toolbar as laid out on an output, in its physical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Toolbar {
  /// The bar.
  pub rect: Rect,
  /// Each button's square.
  pub buttons: Vec<(Rect, Button)>,
  /// Where the separators' thin lines go, as their x.
  pub separators: Vec<i32>,
}

/// The groups of buttons, separated, for `colours` presets.
fn groups(colours: usize) -> Vec<Vec<Button>> {
  vec![
    Mode::ALL.iter().copied().map(Button::Mode).collect(),
    ScreenshotTool::ALL
      .iter()
      .copied()
      .map(Button::Tool)
      .collect(),
    (0..colours).map(Button::Colour).collect(),
    vec![Button::Width],
    vec![Button::Undo, Button::Redo],
    vec![Button::Copy, Button::Save],
  ]
}

/// The bar's logical width for `colours` presets.
pub fn logical_width(colours: usize) -> f64 {
  let groups = groups(colours);
  let buttons = groups.iter().map(Vec::len).sum::<usize>() as f64;
  let gaps = groups
    .iter()
    .map(|group| group.len().saturating_sub(1))
    .sum::<usize>() as f64;
  2.0 * PADDING
    + buttons * BUTTON
    + gaps * GAP
    + (groups.len() - 1) as f64 * SEPARATOR
}

/// The bar's logical height.
pub fn logical_height() -> f64 {
  BUTTON + 2.0 * PADDING
}

/// Where the bar's top left corner goes, in logical pixels, on an output
/// of `output` logical size for the logical `region`: centred below it,
/// else above it, else inside its bottom; always on the output.
pub fn place(
  region: (f64, f64, f64, f64),
  size: (f64, f64),
  output: (f64, f64),
) -> (f64, f64) {
  let (x, y, width, height) = region;
  let left = (x + width / 2.0 - size.0 / 2.0)
    .min(output.0 - size.0 - MARGIN)
    .max(MARGIN.min(output.0 - size.0).max(0.0));
  let below = y + height + MARGIN;
  let above = y - MARGIN - size.1;
  let top = if below + size.1 + MARGIN <= output.1 {
    below
  } else if above >= MARGIN {
    above
  } else {
    (y + height - MARGIN - size.1)
      .max(0.0)
      .min(output.1 - size.1)
  };
  (left.max(0.0), top.max(0.0))
}

/// The width of a mode button, icon and label, in logical pixels.
pub const MODE_BUTTON: f64 = 86.0;
/// The mode bar's distance from the output's top edge.
pub const MODE_TOP: f64 = 16.0;

/// The bar of the three modes shown while choosing, at the top centre of
/// an output, in its physical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ModeBar {
  /// The bar.
  pub rect: Rect,
  /// Each mode's button.
  pub buttons: Vec<(Rect, Mode)>,
}

impl ModeBar {
  /// The bar on an output of `output` physical size at `scale`.
  pub fn layout(output: (u32, u32), scale: Scale) -> Self {
    let count = Mode::ALL.len() as f64;
    let width = 2.0 * PADDING + count * MODE_BUTTON + (count - 1.0) * GAP;
    let height = logical_height();
    let output_width = f64::from(output.0) / scale.x;
    let left = ((output_width - width) / 2.0).max(0.0);
    let rect = scale.rect(left, MODE_TOP, width, height);
    let buttons = Mode::ALL
      .iter()
      .enumerate()
      .map(|(index, mode)| {
        let x = left + PADDING + index as f64 * (MODE_BUTTON + GAP);
        (
          scale.rect(x, MODE_TOP + PADDING, MODE_BUTTON, BUTTON),
          *mode,
        )
      })
      .collect();
    Self { rect, buttons }
  }

  /// The mode whose button is under `point`.
  pub fn mode_at(&self, point: Point) -> Option<Mode> {
    self
      .buttons
      .iter()
      .find(|(rect, _)| rect.contains(point))
      .map(|(_, mode)| *mode)
  }

  /// The button of `mode`.
  pub fn rect_of(&self, mode: Mode) -> Option<Rect> {
    self
      .buttons
      .iter()
      .find(|(_, found)| *found == mode)
      .map(|(rect, _)| *rect)
  }
}

impl Toolbar {
  /// The bar for `region` (physical pixels) on an output of `output`
  /// physical size at `scale`, with `colours` presets.
  pub fn layout(
    region: Rect,
    output: (u32, u32),
    scale: Scale,
    colours: usize,
  ) -> Self {
    let logical = |rect: Rect| {
      (
        f64::from(rect.x) / scale.x,
        f64::from(rect.y) / scale.y,
        f64::from(rect.width) / scale.x,
        f64::from(rect.height) / scale.y,
      )
    };
    let size = (logical_width(colours), logical_height());
    let output_logical =
      (f64::from(output.0) / scale.x, f64::from(output.1) / scale.y);
    let (left, top) = place(logical(region), size, output_logical);
    let rect = scale.rect(left, top, size.0, size.1);
    let mut buttons = Vec::new();
    let mut separators = Vec::new();
    let mut x = left + PADDING;
    let groups = groups(colours);
    let count = groups.len();
    for (index, group) in groups.into_iter().enumerate() {
      for (position, button) in group.iter().enumerate() {
        if position > 0 {
          x += GAP;
        }
        buttons.push((scale.rect(x, top + PADDING, BUTTON, BUTTON), *button));
        x += BUTTON;
      }
      if index + 1 < count {
        separators.push((((x + SEPARATOR / 2.0) * scale.x).round()) as i32);
        x += SEPARATOR;
      }
    }
    Self {
      rect,
      buttons,
      separators,
    }
  }

  /// The button under `point`.
  pub fn button_at(&self, point: Point) -> Option<Button> {
    self
      .buttons
      .iter()
      .find(|(rect, _)| rect.contains(point))
      .map(|(_, button)| *button)
  }

  /// The square of `button`.
  pub fn rect_of(&self, button: Button) -> Option<Rect> {
    self
      .buttons
      .iter()
      .find(|(_, found)| *found == button)
      .map(|(rect, _)| *rect)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_bar_holds_every_button() {
    let scale = Scale { x: 1.0, y: 1.0 };
    let bar =
      Toolbar::layout(Rect::new(100, 100, 800, 300), (1280, 720), scale, 6);
    assert_eq!(bar.buttons.len(), 3 + 7 + 6 + 1 + 2 + 2);
    assert_eq!(bar.separators.len(), 5);
    assert_eq!(bar.buttons[0].1, Button::Mode(Mode::Region));
    assert_eq!(bar.rect.width as f64, logical_width(6));
    // Centred below the region.
    assert_eq!(bar.rect.y, 410);
    assert_eq!(bar.rect.x + bar.rect.width / 2, 500);
    let save = bar.rect_of(Button::Save).unwrap();
    assert_eq!(save.right() as f64, bar.rect.right() as f64 - PADDING);
    assert_eq!(bar.button_at(save.centre()), Some(Button::Save));
    assert_eq!(bar.button_at(Point::new(0.0, 0.0)), None);
  }

  #[test]
  fn the_mode_bar_sits_at_the_top_centre() {
    let scale = Scale { x: 1.0, y: 1.0 };
    let bar = ModeBar::layout((1280, 720), scale);
    assert_eq!(bar.rect.y, 16);
    assert_eq!(bar.rect.x * 2 + bar.rect.width, 1280);
    assert_eq!(bar.buttons.len(), 3);
    let window = bar.rect_of(Mode::Window).unwrap();
    assert_eq!(bar.mode_at(window.centre()), Some(Mode::Window));
    assert_eq!(bar.mode_at(Point::new(0.0, 0.0)), None);
    let doubled = ModeBar::layout((2560, 1440), Scale { x: 2.0, y: 2.0 });
    assert_eq!(doubled.rect.width, bar.rect.width * 2);
    assert_eq!(Mode::Screen.as_str(), "screen");
    assert_eq!(Mode::default(), Mode::Region);
  }

  #[test]
  fn the_bar_goes_above_or_inside_when_there_is_no_room_below() {
    let output = (1280.0, 720.0);
    let size = (600.0, 42.0);
    assert_eq!(place((100.0, 600.0, 400.0, 100.0), size, output).1, 548.0);
    let (_, top) = place((0.0, 0.0, 1280.0, 720.0), size, output);
    assert_eq!(top, 720.0 - 10.0 - 42.0);
    // Kept on the output at the left edge.
    assert_eq!(place((0.0, 0.0, 10.0, 10.0), size, output).0, 10.0);
    assert_eq!(place((1270.0, 0.0, 10.0, 10.0), size, output).0, 670.0);
  }

  #[test]
  fn the_bar_scales_to_physical_pixels() {
    let scale = Scale { x: 2.0, y: 2.0 };
    let bar =
      Toolbar::layout(Rect::new(200, 200, 800, 600), (2560, 1440), scale, 6);
    assert_eq!(bar.rect.height as f64, 2.0 * logical_height());
    assert_eq!(bar.buttons[0].0.width, 60);
  }
}
