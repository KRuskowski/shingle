//! Annotations, their bounds and hit tests, and the document that holds
//! them with undo and redo.

use crate::geometry::{Point, Rect};

/// A colour as 8-bit straight R, G, B and alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colour {
  /// Red.
  pub r: u8,
  /// Green.
  pub g: u8,
  /// Blue.
  pub b: u8,
  /// Alpha.
  pub a: u8,
}

impl Colour {
  /// White.
  pub const WHITE: Self = Self::rgba(255, 255, 255, 255);
  /// Black.
  pub const BLACK: Self = Self::rgba(0, 0, 0, 255);

  /// The colour of these components.
  pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
    Self { r, g, b, a }
  }

  /// A config colour, `[r, g, b, a]` in 0–1.
  pub fn from_unit(colour: [f64; 4]) -> Self {
    let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Self::rgba(
      byte(colour[0]),
      byte(colour[1]),
      byte(colour[2]),
      byte(colour[3]),
    )
  }

  /// This colour at `alpha` times its own.
  pub fn with_alpha(self, alpha: f32) -> Self {
    let a = (f32::from(self.a) * alpha.clamp(0.0, 1.0)).round() as u8;
    Self { a, ..self }
  }

  /// Its relative luminance, 0–1, for choosing a contrasting pill.
  pub fn luminance(self) -> f32 {
    (0.2126 * f32::from(self.r)
      + 0.7152 * f32::from(self.g)
      + 0.0722 * f32::from(self.b))
      / 255.0
  }

  /// As `#rrggbb`.
  pub fn hex(self) -> String {
    format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
  }
}

/// What an annotation draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
  /// A freehand stroke through its points.
  Pen(Vec<Point>),
  /// A wide translucent stroke through its points.
  Highlighter(Vec<Point>),
  /// A rectangle's outline between two corners.
  Box(Point, Point),
  /// An arrow from the first point to its head at the second.
  Arrow(Point, Point),
  /// A label: its text, its top left corner and its font size in pixels.
  Text {
    /// The typed text.
    text: String,
    /// The pill's top left corner.
    at: Point,
    /// The font size in pixels.
    size: f32,
  },
  /// A box of pixelated capture between two corners.
  Pixelate(Point, Point),
}

impl Shape {
  /// The name the trace uses.
  pub fn kind(&self) -> &'static str {
    match self {
      Self::Pen(_) => "pen",
      Self::Highlighter(_) => "highlighter",
      Self::Box(..) => "box",
      Self::Arrow(..) => "arrow",
      Self::Text { .. } => "text",
      Self::Pixelate(..) => "pixelate",
    }
  }
}

/// One annotation: a shape in a colour and stroke width.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
  /// What it draws.
  pub shape: Shape,
  /// Its colour.
  pub colour: Colour,
  /// Its stroke width in physical pixels.
  pub width: f32,
}

/// The highlighter's width for a stroke width.
pub fn highlighter_width(width: f32) -> f32 {
  (width * 4.0).max(12.0)
}

/// The length of an arrow's head for a stroke width.
pub fn arrow_head(width: f32) -> f32 {
  (width * 4.0).max(12.0)
}

/// The padding of a text label's pill around its text, for a font size.
pub fn text_padding(size: f32) -> (f32, f32) {
  ((size * 0.45).round(), (size * 0.25).round())
}

/// Measures text: its advance width for a string at a font size.
pub trait Measure {
  /// The width of `text` at `size` pixels.
  fn width(&self, text: &str, size: f32) -> f32;
  /// The height of a line at `size` pixels.
  fn line_height(&self, size: f32) -> f32;
}

impl Annotation {
  /// The pixels it can touch, its stroke included.
  pub fn bounds(&self, measure: &dyn Measure) -> Rect {
    let around = |points: &[Point], pad: f32| {
      let mut left = f32::MAX;
      let mut top = f32::MAX;
      let mut right = f32::MIN;
      let mut bottom = f32::MIN;
      for point in points {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
      }
      if points.is_empty() {
        return Rect::default();
      }
      Rect::around(left - pad, top - pad, right + pad, bottom + pad)
    };
    match &self.shape {
      Shape::Pen(points) => around(points, self.width / 2.0 + 2.0),
      Shape::Highlighter(points) => {
        around(points, highlighter_width(self.width) / 2.0 + 2.0)
      }
      Shape::Box(a, b) => around(&[*a, *b], self.width / 2.0 + 2.0),
      Shape::Arrow(a, b) => {
        around(&[*a, *b], arrow_head(self.width) + self.width + 2.0)
      }
      Shape::Pixelate(a, b) => around(&[*a, *b], 1.0),
      Shape::Text { .. } => {
        let (x, y, width, height) = self.text_box(measure);
        Rect::around(x - 1.0, y - 1.0, x + width + 1.0, y + height + 1.0)
      }
    }
  }

  /// A text label's pill as (x, y, width, height); zero for other shapes.
  pub fn text_box(&self, measure: &dyn Measure) -> (f32, f32, f32, f32) {
    let Shape::Text { text, at, size } = &self.shape else {
      return (0.0, 0.0, 0.0, 0.0);
    };
    let (pad_x, pad_y) = text_padding(*size);
    let width = measure.width(text, *size).max(*size * 0.3);
    let height = measure.line_height(*size);
    (at.x, at.y, width + 2.0 * pad_x, height + 2.0 * pad_y)
  }

  /// Whether `point` is on it, within `reach` pixels of its stroke; boxes
  /// are hit on their outline, pixelated boxes and labels anywhere in
  /// them.
  pub fn hit(&self, point: Point, reach: f32, measure: &dyn Measure) -> bool {
    let near_path = |points: &[Point], width: f32| {
      let reach = reach + width / 2.0;
      match points {
        [] => false,
        [only] => only.distance(point) <= reach,
        _ => points
          .windows(2)
          .any(|pair| segment_distance(point, pair[0], pair[1]) <= reach),
      }
    };
    match &self.shape {
      Shape::Pen(points) => near_path(points, self.width),
      Shape::Highlighter(points) => {
        near_path(points, highlighter_width(self.width))
      }
      Shape::Arrow(a, b) => near_path(&[*a, *b], self.width),
      Shape::Box(a, b) => {
        let corners = [*a, Point::new(b.x, a.y), *b, Point::new(a.x, b.y), *a];
        near_path(&corners, self.width)
      }
      Shape::Pixelate(a, b) => {
        let rect = Rect::from_corners(*a, *b).inflate(reach as i32);
        rect.contains(point)
      }
      Shape::Text { .. } => {
        let (x, y, width, height) = self.text_box(measure);
        point.x >= x - reach
          && point.y >= y - reach
          && point.x <= x + width + reach
          && point.y <= y + height + reach
      }
    }
  }

  /// Moves it by (`dx`, `dy`).
  pub fn translate(&mut self, dx: f32, dy: f32) {
    let shift = |point: &mut Point| *point = point.offset(dx, dy);
    match &mut self.shape {
      Shape::Pen(points) | Shape::Highlighter(points) => {
        points.iter_mut().for_each(shift)
      }
      Shape::Box(a, b) | Shape::Arrow(a, b) | Shape::Pixelate(a, b) => {
        shift(a);
        shift(b);
      }
      Shape::Text { at, .. } => shift(at),
    }
  }

  /// Maps it from the rectangle `from` onto `to`, as a resize by a handle
  /// of its bounds does; labels move with their corner and scale their
  /// font with the height.
  pub fn map(&mut self, from: Rect, to: Rect) {
    if from.is_empty() || to.is_empty() {
      return;
    }
    let sx = to.width as f32 / from.width as f32;
    let sy = to.height as f32 / from.height as f32;
    let map = |point: &mut Point| {
      point.x = to.x as f32 + (point.x - from.x as f32) * sx;
      point.y = to.y as f32 + (point.y - from.y as f32) * sy;
    };
    match &mut self.shape {
      Shape::Pen(points) | Shape::Highlighter(points) => {
        points.iter_mut().for_each(map)
      }
      Shape::Box(a, b) | Shape::Arrow(a, b) | Shape::Pixelate(a, b) => {
        map(a);
        map(b);
      }
      Shape::Text { at, size, .. } => {
        map(at);
        *size = (*size * sy).clamp(6.0, 400.0);
      }
    }
  }
}

/// The distance from `point` to the segment `a`–`b`.
pub fn segment_distance(point: Point, a: Point, b: Point) -> f32 {
  let (dx, dy) = (b.x - a.x, b.y - a.y);
  let length = dx * dx + dy * dy;
  if length == 0.0 {
    return point.distance(a);
  }
  let t =
    (((point.x - a.x) * dx + (point.y - a.y) * dy) / length).clamp(0.0, 1.0);
  point.distance(Point::new(a.x + t * dx, a.y + t * dy))
}

/// The annotations with undo and redo: every change is a whole new list,
/// which keeps undo exact and is cheap at the few dozen a screenshot has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
  annotations: Vec<Annotation>,
  undo: Vec<Vec<Annotation>>,
  redo: Vec<Vec<Annotation>>,
}

impl Document {
  /// The annotations, bottom first.
  pub fn annotations(&self) -> &[Annotation] {
    &self.annotations
  }

  /// Applies `change` as one undoable step; a change that leaves the list
  /// as it was records nothing.
  pub fn change(&mut self, change: impl FnOnce(&mut Vec<Annotation>)) {
    let before = self.annotations.clone();
    change(&mut self.annotations);
    if self.annotations != before {
      self.undo.push(before);
      self.redo.clear();
    }
  }

  /// Adds `annotation` on top.
  pub fn add(&mut self, annotation: Annotation) {
    self.change(|list| list.push(annotation));
  }

  /// Removes the annotation at `index`, if there is one.
  pub fn remove(&mut self, index: usize) {
    self.change(|list| {
      if index < list.len() {
        list.remove(index);
      }
    });
  }

  /// Replaces the list without recording a step, for a drag that records
  /// one step when it ends ([`Document::commit_since`]).
  pub fn set_live(&mut self, annotations: Vec<Annotation>) {
    self.annotations = annotations;
  }

  /// Records the change from `before`, the list when a drag began, to the
  /// current list as one step.
  pub fn commit_since(&mut self, before: Vec<Annotation>) {
    if self.annotations != before {
      self.undo.push(before);
      self.redo.clear();
    }
  }

  /// Steps back; returns whether there was a step.
  pub fn undo(&mut self) -> bool {
    let Some(previous) = self.undo.pop() else {
      return false;
    };
    let current = std::mem::replace(&mut self.annotations, previous);
    self.redo.push(current);
    true
  }

  /// Steps forward again; returns whether there was a step.
  pub fn redo(&mut self) -> bool {
    let Some(next) = self.redo.pop() else {
      return false;
    };
    let current = std::mem::replace(&mut self.annotations, next);
    self.undo.push(current);
    true
  }

  /// Whether there is a step to undo.
  pub fn can_undo(&self) -> bool {
    !self.undo.is_empty()
  }

  /// Whether there is a step to redo.
  pub fn can_redo(&self) -> bool {
    !self.redo.is_empty()
  }

  /// The topmost annotation at `point`, by index.
  pub fn hit(
    &self,
    point: Point,
    reach: f32,
    measure: &dyn Measure,
  ) -> Option<usize> {
    self
      .annotations
      .iter()
      .rposition(|annotation| annotation.hit(point, reach, measure))
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;

  /// Text of `size` is `size / 2` per character and `size` high.
  pub struct FixedMeasure;

  impl Measure for FixedMeasure {
    fn width(&self, text: &str, size: f32) -> f32 {
      text.chars().count() as f32 * size / 2.0
    }

    fn line_height(&self, size: f32) -> f32 {
      size
    }
  }

  fn arrow(x: f32) -> Annotation {
    Annotation {
      shape: Shape::Arrow(Point::new(x, 0.0), Point::new(x + 10.0, 0.0)),
      colour: Colour::WHITE,
      width: 2.0,
    }
  }

  #[test]
  fn undo_and_redo_step_through_changes() {
    let mut document = Document::default();
    assert!(!document.undo());
    document.add(arrow(0.0));
    document.add(arrow(10.0));
    assert_eq!(document.annotations().len(), 2);
    assert!(document.undo());
    assert_eq!(document.annotations(), [arrow(0.0)]);
    assert!(document.can_redo());
    assert!(document.redo());
    assert_eq!(document.annotations().len(), 2);
    assert!(!document.redo());
    // A new change drops what could be redone.
    document.undo();
    document.remove(0);
    assert!(document.annotations().is_empty());
    assert!(!document.can_redo());
    document.undo();
    assert_eq!(document.annotations(), [arrow(0.0)]);
    // Nothing changed, nothing recorded.
    document.remove(5);
    document.undo();
    assert!(document.annotations().is_empty());
  }

  #[test]
  fn a_drag_is_one_step() {
    let mut document = Document::default();
    document.add(arrow(0.0));
    let before = document.annotations().to_vec();
    for step in 1..5 {
      let mut moved = before.clone();
      moved[0].translate(step as f32, 0.0);
      document.set_live(moved);
    }
    document.commit_since(before.clone());
    assert_eq!(document.annotations()[0], {
      let mut moved = arrow(0.0);
      moved.translate(4.0, 0.0);
      moved
    });
    document.undo();
    assert_eq!(document.annotations(), before.as_slice());
  }

  #[test]
  fn shapes_are_hit_on_their_strokes() {
    let measure = FixedMeasure;
    let boxed = Annotation {
      shape: Shape::Box(Point::new(10.0, 10.0), Point::new(110.0, 60.0)),
      colour: Colour::WHITE,
      width: 4.0,
    };
    assert!(boxed.hit(Point::new(10.0, 30.0), 2.0, &measure));
    assert!(boxed.hit(Point::new(60.0, 61.0), 2.0, &measure));
    assert!(!boxed.hit(Point::new(60.0, 35.0), 2.0, &measure));
    let pen = Annotation {
      shape: Shape::Pen(vec![Point::new(0.0, 0.0), Point::new(100.0, 100.0)]),
      colour: Colour::WHITE,
      width: 2.0,
    };
    assert!(pen.hit(Point::new(50.0, 52.0), 2.0, &measure));
    assert!(!pen.hit(Point::new(50.0, 60.0), 2.0, &measure));
    let label = Annotation {
      shape: Shape::Text {
        text: "abcd".into(),
        at: Point::new(0.0, 0.0),
        size: 20.0,
      },
      colour: Colour::WHITE,
      width: 2.0,
    };
    // 4 × 10 of text, 9 and 5 of padding.
    assert_eq!(label.text_box(&measure), (0.0, 0.0, 58.0, 30.0));
    assert!(label.hit(Point::new(50.0, 20.0), 0.0, &measure));
    assert!(!label.hit(Point::new(70.0, 20.0), 0.0, &measure));
    let mut document = Document::default();
    document.add(boxed);
    document.add(pen);
    assert_eq!(document.hit(Point::new(10.0, 10.0), 2.0, &measure), Some(1));
    assert_eq!(
      document.hit(Point::new(110.0, 30.0), 2.0, &measure),
      Some(0)
    );
    assert_eq!(document.hit(Point::new(300.0, 30.0), 2.0, &measure), None);
  }

  #[test]
  fn bounds_hold_the_stroke() {
    let measure = FixedMeasure;
    let boxed = Annotation {
      shape: Shape::Box(Point::new(10.0, 10.0), Point::new(20.0, 30.0)),
      colour: Colour::WHITE,
      width: 4.0,
    };
    assert_eq!(boxed.bounds(&measure), Rect::new(6, 6, 18, 28));
    let head = arrow_head(2.0) + 2.0 + 2.0;
    let bounds = arrow(0.0).bounds(&measure);
    assert_eq!(bounds.x, -head as i32);
    assert_eq!(bounds.width, (10.0 + 2.0 * head) as i32);
  }

  #[test]
  fn annotations_move_and_map_between_rectangles() {
    let mut boxed = Annotation {
      shape: Shape::Box(Point::new(10.0, 10.0), Point::new(20.0, 20.0)),
      colour: Colour::WHITE,
      width: 2.0,
    };
    boxed.translate(5.0, -5.0);
    assert_eq!(
      boxed.shape,
      Shape::Box(Point::new(15.0, 5.0), Point::new(25.0, 15.0))
    );
    boxed.map(Rect::new(15, 5, 10, 10), Rect::new(0, 0, 20, 40));
    assert_eq!(
      boxed.shape,
      Shape::Box(Point::new(0.0, 0.0), Point::new(20.0, 40.0))
    );
    let mut label = Annotation {
      shape: Shape::Text {
        text: "a".into(),
        at: Point::new(0.0, 0.0),
        size: 10.0,
      },
      colour: Colour::WHITE,
      width: 2.0,
    };
    label.map(Rect::new(0, 0, 10, 10), Rect::new(5, 5, 10, 20));
    assert_eq!(
      label.shape,
      Shape::Text {
        text: "a".into(),
        at: Point::new(5.0, 5.0),
        size: 20.0
      }
    );
  }

  #[test]
  fn colours_convert() {
    assert_eq!(
      Colour::from_unit([1.0, 0.5, 0.0, 1.0]),
      Colour::rgba(255, 128, 0, 255)
    );
    assert_eq!(Colour::WHITE.with_alpha(0.5).a, 128);
    assert!(Colour::WHITE.luminance() > 0.99);
    assert_eq!(Colour::rgba(255, 0, 16, 255).hex(), "#ff0010");
  }
}
