//! Rectangles and points in an output's physical pixels, the handles of a
//! rectangle, and the mapping from the compositor's logical coordinates.

/// A point in an output's physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
  /// From the output's left edge.
  pub x: f32,
  /// From the output's top edge.
  pub y: f32,
}

impl Point {
  /// The point (`x`, `y`).
  pub const fn new(x: f32, y: f32) -> Self {
    Self { x, y }
  }

  /// The distance to `other`.
  pub fn distance(self, other: Self) -> f32 {
    (self.x - other.x).hypot(self.y - other.y)
  }

  /// This point moved by (`dx`, `dy`).
  pub fn offset(self, dx: f32, dy: f32) -> Self {
    Self::new(self.x + dx, self.y + dy)
  }
}

/// A rectangle of whole physical pixels; empty when either side is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
  /// The left edge.
  pub x: i32,
  /// The top edge.
  pub y: i32,
  /// The width.
  pub width: i32,
  /// The height.
  pub height: i32,
}

impl Rect {
  /// The rectangle at (`x`, `y`) of `width` × `height`.
  pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
    Self {
      x,
      y,
      width,
      height,
    }
  }

  /// The pixels between two corners, either way round, the pixel under
  /// each included.
  pub fn from_corners(a: Point, b: Point) -> Self {
    let left = a.x.min(b.x).floor() as i32;
    let top = a.y.min(b.y).floor() as i32;
    let right = a.x.max(b.x).floor() as i32 + 1;
    let bottom = a.y.max(b.y).floor() as i32 + 1;
    Self::new(left, top, right - left, bottom - top)
  }

  /// The smallest rectangle of whole pixels around `left`..`right` and
  /// `top`..`bottom`.
  pub fn around(left: f32, top: f32, right: f32, bottom: f32) -> Self {
    let x = left.floor() as i32;
    let y = top.floor() as i32;
    Self::new(x, y, right.ceil() as i32 - x, bottom.ceil() as i32 - y)
  }

  /// The right edge, exclusive.
  pub const fn right(self) -> i32 {
    self.x + self.width
  }

  /// The bottom edge, exclusive.
  pub const fn bottom(self) -> i32 {
    self.y + self.height
  }

  /// Whether it covers no pixel.
  pub const fn is_empty(self) -> bool {
    self.width <= 0 || self.height <= 0
  }

  /// Whether `point` lies inside.
  pub fn contains(self, point: Point) -> bool {
    point.x >= self.x as f32
      && point.y >= self.y as f32
      && point.x < self.right() as f32
      && point.y < self.bottom() as f32
  }

  /// The pixels both cover; empty when they do not meet.
  pub fn intersect(self, other: Self) -> Self {
    let x = self.x.max(other.x);
    let y = self.y.max(other.y);
    let right = self.right().min(other.right());
    let bottom = self.bottom().min(other.bottom());
    if right <= x || bottom <= y {
      return Self::default();
    }
    Self::new(x, y, right - x, bottom - y)
  }

  /// The smallest rectangle around both; an empty one adds nothing.
  pub fn union(self, other: Self) -> Self {
    if self.is_empty() {
      return other;
    }
    if other.is_empty() {
      return self;
    }
    let x = self.x.min(other.x);
    let y = self.y.min(other.y);
    let right = self.right().max(other.right());
    let bottom = self.bottom().max(other.bottom());
    Self::new(x, y, right - x, bottom - y)
  }

  /// Grown by `by` pixels on every side.
  pub fn inflate(self, by: i32) -> Self {
    Self::new(
      self.x - by,
      self.y - by,
      self.width + 2 * by,
      self.height + 2 * by,
    )
  }

  /// Moved by (`dx`, `dy`).
  pub fn translate(self, dx: i32, dy: i32) -> Self {
    Self::new(self.x + dx, self.y + dy, self.width, self.height)
  }

  /// The centre.
  pub fn centre(self) -> Point {
    Point::new(
      self.x as f32 + self.width as f32 / 2.0,
      self.y as f32 + self.height as f32 / 2.0,
    )
  }
}

/// One of the eight handles on a rectangle's corners and edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
  /// The top left corner.
  TopLeft,
  /// The top edge.
  Top,
  /// The top right corner.
  TopRight,
  /// The right edge.
  Right,
  /// The bottom right corner.
  BottomRight,
  /// The bottom edge.
  Bottom,
  /// The bottom left corner.
  BottomLeft,
  /// The left edge.
  Left,
}

impl Handle {
  /// Every handle, corners first, as they are hit-tested.
  pub const ALL: [Self; 8] = [
    Self::TopLeft,
    Self::TopRight,
    Self::BottomRight,
    Self::BottomLeft,
    Self::Top,
    Self::Right,
    Self::Bottom,
    Self::Left,
  ];

  /// Which edges it moves, as (left, top, right, bottom).
  pub fn edges(self) -> (bool, bool, bool, bool) {
    match self {
      Self::TopLeft => (true, true, false, false),
      Self::Top => (false, true, false, false),
      Self::TopRight => (false, true, true, false),
      Self::Right => (false, false, true, false),
      Self::BottomRight => (false, false, true, true),
      Self::Bottom => (false, false, false, true),
      Self::BottomLeft => (true, false, false, true),
      Self::Left => (true, false, false, false),
    }
  }

  /// Where it sits on `rect`.
  pub fn position(self, rect: Rect) -> Point {
    let (left, top, right, bottom) = self.edges();
    let x = if left {
      rect.x as f32
    } else if right {
      rect.right() as f32
    } else {
      rect.x as f32 + rect.width as f32 / 2.0
    };
    let y = if top {
      rect.y as f32
    } else if bottom {
      rect.bottom() as f32
    } else {
      rect.y as f32 + rect.height as f32 / 2.0
    };
    Point::new(x, y)
  }

  /// The handle of `rect` within `reach` pixels of `point`, corners
  /// first; none on a rectangle too small to tell them apart.
  pub fn at(rect: Rect, point: Point, reach: f32) -> Option<Self> {
    if rect.is_empty() {
      return None;
    }
    Self::ALL.into_iter().find(|handle| {
      let at = handle.position(rect);
      (at.x - point.x).abs() <= reach && (at.y - point.y).abs() <= reach
    })
  }

  /// `rect` with this handle dragged to `point`, its edges never crossing
  /// so that it keeps at least one pixel.
  pub fn drag(self, rect: Rect, point: Point) -> Rect {
    let (left, top, right, bottom) = self.edges();
    let mut x0 = rect.x;
    let mut y0 = rect.y;
    let mut x1 = rect.right();
    let mut y1 = rect.bottom();
    let px = point.x.round() as i32;
    let py = point.y.round() as i32;
    if left {
      x0 = px.min(x1 - 1);
    }
    if right {
      x1 = px.max(x0 + 1);
    }
    if top {
      y0 = py.min(y1 - 1);
    }
    if bottom {
      y1 = py.max(y0 + 1);
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
  }
}

/// How an output's logical coordinates map to its physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
  /// Physical pixels per logical pixel across.
  pub x: f64,
  /// Physical pixels per logical pixel down.
  pub y: f64,
}

impl Scale {
  /// The mapping from a surface of `logical` size onto a capture of
  /// `physical` size; 1 for a side of 0.
  pub fn between(logical: (u32, u32), physical: (u32, u32)) -> Self {
    let ratio = |logical: u32, physical: u32| {
      if logical == 0 || physical == 0 {
        1.0
      } else {
        f64::from(physical) / f64::from(logical)
      }
    };
    Self {
      x: ratio(logical.0, physical.0),
      y: ratio(logical.1, physical.1),
    }
  }

  /// The physical point of the logical (`x`, `y`).
  pub fn point(self, x: f64, y: f64) -> Point {
    Point::new((x * self.x) as f32, (y * self.y) as f32)
  }

  /// The physical pixels of a logical rectangle, its edges rounded.
  pub fn rect(self, x: f64, y: f64, width: f64, height: f64) -> Rect {
    let left = (x * self.x).round() as i32;
    let top = (y * self.y).round() as i32;
    let right = ((x + width) * self.x).round() as i32;
    let bottom = ((y + height) * self.y).round() as i32;
    Rect::new(left, top, right - left, bottom - top)
  }

  /// A logical length in physical pixels, at the larger factor.
  pub fn length(self, logical: f32) -> f32 {
    logical * self.x.max(self.y) as f32
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn corners_make_a_rectangle_either_way() {
    let a = Point::new(10.2, 20.7);
    let b = Point::new(4.9, 30.0);
    assert_eq!(Rect::from_corners(a, b), Rect::new(4, 20, 7, 11));
    assert_eq!(Rect::from_corners(b, a), Rect::new(4, 20, 7, 11));
    assert_eq!(Rect::from_corners(a, a), Rect::new(10, 20, 1, 1));
  }

  #[test]
  fn rectangles_meet_and_join() {
    let a = Rect::new(0, 0, 10, 10);
    let b = Rect::new(5, 5, 10, 10);
    assert_eq!(a.intersect(b), Rect::new(5, 5, 5, 5));
    assert!(a.intersect(Rect::new(20, 20, 1, 1)).is_empty());
    assert_eq!(a.union(b), Rect::new(0, 0, 15, 15));
    assert_eq!(Rect::default().union(b), b);
    assert_eq!(a.inflate(2), Rect::new(-2, -2, 14, 14));
    assert!(a.contains(Point::new(9.9, 0.0)));
    assert!(!a.contains(Point::new(10.0, 0.0)));
    assert_eq!(Rect::around(0.5, 1.5, 2.1, 3.0), Rect::new(0, 1, 3, 2));
  }

  #[test]
  fn handles_are_found_and_dragged() {
    let rect = Rect::new(100, 100, 200, 100);
    assert_eq!(
      Handle::at(rect, Point::new(102.0, 99.0), 6.0),
      Some(Handle::TopLeft)
    );
    assert_eq!(
      Handle::at(rect, Point::new(200.0, 203.0), 6.0),
      Some(Handle::Bottom)
    );
    assert_eq!(Handle::at(rect, Point::new(200.0, 150.0), 6.0), None);
    assert_eq!(
      Handle::BottomRight.drag(rect, Point::new(350.0, 260.0)),
      Rect::new(100, 100, 250, 160)
    );
    assert_eq!(
      Handle::Left.drag(rect, Point::new(50.0, 0.0)),
      Rect::new(50, 100, 250, 100)
    );
    // Edges never cross.
    assert_eq!(
      Handle::Left.drag(rect, Point::new(900.0, 0.0)),
      Rect::new(299, 100, 1, 100)
    );
  }

  #[test]
  fn logical_coordinates_scale_to_physical_pixels() {
    let scale = Scale::between((1536, 864), (1920, 1080));
    assert_eq!(scale.x, 1.25);
    assert_eq!(scale.point(100.0, 8.0), Point::new(125.0, 10.0));
    assert_eq!(
      scale.rect(10.0, 10.0, 101.0, 3.0),
      Rect::new(13, 13, 126, 3)
    );
    assert_eq!(scale.length(4.0), 5.0);
    assert_eq!(Scale::between((0, 0), (10, 10)).x, 1.0);
  }
}
