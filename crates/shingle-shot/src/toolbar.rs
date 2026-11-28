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

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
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
    assert_eq!(bar.buttons.len(), 7 + 6 + 1 + 2 + 2);
    assert_eq!(bar.separators.len(), 4);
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
