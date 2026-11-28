//! Expo's float: while the overview is open each workspace cell tilts by
//! a degree or two about its x and y axes and moves a few pixels in
//! depth, each on its own slow phase, drawn through the perspective tile
//! path the switcher uses ([`shingle_render::Projection`]). A Shingle
//! extra: Wayfire's expo draws its wall flat.
//!
//! The motion rides on the zooms: its amplitude rises from 0 to full
//! while Expo zooms out and falls back to 0 while it zooms in, so the
//! first and last frames of the zooms are the flat layout. Input is
//! mapped back through the transform of the cell under the pointer
//! ([`unproject`]), so a press lands where it is drawn.

use std::time::Instant;

use shingle_config::ExpoFloatConfig;
use shingle_render::{Projection, RenderRect, RenderTile, TileEffect};

use crate::{
  animate::Timing,
  switcher_view::{Matrix, diagonal, multiply, translation},
};

/// The largest tilt about either axis at intensity 1, in degrees.
pub const MAX_TILT_DEGREES: f64 = 1.5;
/// The largest move towards or away from the eye at intensity 1, in
/// logical pixels.
pub const MAX_DEPTH: f64 = 8.0;
/// The periods of the tilt about x, the tilt about y and the depth for
/// the first cell, in seconds. Other cells' periods are up to 30 % longer,
/// so no two cells move in step.
pub const PERIODS: [f64; 3] = [11.0, 13.0, 17.0];

/// The golden ratio's fractional part, which spreads the cells' phases.
const GOLDEN: f64 = 0.618_033_988_749_895;

/// One cell's offset from flat at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
  /// Rotation about the cell's horizontal axis, in radians; positive
  /// turns its top edge towards the eye.
  pub tilt_x: f64,
  /// Rotation about the cell's vertical axis, in radians; positive turns
  /// its right edge away from the eye.
  pub tilt_y: f64,
  /// Distance towards the eye, in logical pixels.
  pub depth: f64,
}

impl Pose {
  /// Whether the pose is flat, which draws the cell as it is.
  pub fn is_flat(&self) -> bool {
    self.tilt_x == 0.0 && self.tilt_y == 0.0 && self.depth == 0.0
  }
}

/// The pose of cell `index` `elapsed` seconds after Expo opened, with
/// the amplitudes scaled by `amount`: a sine per axis whose phase and
/// period depend on the cell.
pub fn pose(index: usize, elapsed: f64, amount: f64) -> Pose {
  if amount == 0.0 {
    return Pose::default();
  }
  let wave = |axis: usize| {
    // Quasi-random per cell and axis, the same on every frame.
    let spread = (index as f64 * GOLDEN * (axis as f64 + 1.0)
      + axis as f64 * 0.37)
      .fract();
    let period = PERIODS[axis] * (1.0 + 0.3 * spread);
    let phase = std::f64::consts::TAU * (index as f64 * GOLDEN + spread);
    (std::f64::consts::TAU * elapsed / period + phase).sin()
  };
  let tilt = MAX_TILT_DEGREES.to_radians() * amount;
  Pose {
    tilt_x: tilt * wave(0),
    tilt_y: tilt * wave(1),
    depth: MAX_DEPTH * amount * wave(2),
  }
}

/// The transform that draws `cell` in `pose`, about the cell's centre,
/// for [`shingle_render::Projection`]: the switcher's 45° perspective
/// with the eye where a point at depth 0 keeps its size
/// (`switcher_view::projection`), the depth scaled so that the
/// cell's larger side spans 2, then the move in depth and the two tilts.
/// `None` for a flat pose or an empty cell, which are drawn as they are.
pub fn projection(cell: RenderRect, pose: Pose) -> Option<Projection> {
  if pose.is_flat() || cell.width == 0 || cell.height == 0 {
    return None;
  }
  let (width, height) = (f64::from(cell.width), f64::from(cell.height));
  let fov = std::f64::consts::FRAC_PI_4;
  let eye = 1.0 / (fov / 2.0).tan();
  let depth_scale = diagonal([1.0, 1.0, 2.0 / width.max(height), 1.0]);
  let view = translation([0.0, 0.0, -eye]);
  // glm::perspective(fov, 1, 0.1, 100); its depth rows do not matter.
  let (near, far) = (0.1, 100.0);
  let perspective = [
    [eye, 0.0, 0.0, 0.0],
    [0.0, eye, 0.0, 0.0],
    [0.0, 0.0, -(far + near) / (far - near), -1.0],
    [0.0, 0.0, -2.0 * far * near / (far - near), 0.0],
  ];
  let (sin_x, cos_x) = pose.tilt_x.sin_cos();
  // glm::rotate about the x axis.
  let rotate_x: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, cos_x, sin_x, 0.0],
    [0.0, -sin_x, cos_x, 0.0],
    [0.0, 0.0, 0.0, 1.0],
  ];
  let (sin_y, cos_y) = pose.tilt_y.sin_cos();
  // glm::rotate about the y axis.
  let rotate_y: Matrix = [
    [cos_y, 0.0, -sin_y, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [sin_y, 0.0, cos_y, 0.0],
    [0.0, 0.0, 0.0, 1.0],
  ];
  let lift = translation([0.0, 0.0, pose.depth]);
  let total = [view, depth_scale, lift, rotate_x, rotate_y]
    .iter()
    .fold(perspective, |product, next| multiply(&product, next));
  Some(Projection {
    origin: [
      (f64::from(cell.x) + width / 2.0) as f32,
      (f64::from(cell.y) + height / 2.0) as f32,
    ],
    matrix: total.map(|column| column.map(|value| value as f32)),
  })
}

/// The point of the flat plane that `projection` draws at (`x`, `y`),
/// the inverse of [`Projection::apply`] for points at depth 0. `None`
/// when no point of the plane is drawn there.
pub fn unproject(
  projection: &Projection,
  x: f64,
  y: f64,
) -> Option<(f64, f64)> {
  let m = projection.matrix.map(|column| column.map(f64::from));
  let origin = projection.origin.map(f64::from);
  // Relative to the origin with y up, as the projection takes points.
  let (u, v) = (x - origin[0], origin[1] - y);
  // Drawn at (u, v) when X - u W = 0 and Y - v W = 0, linear in the
  // plane's point (a, b): X = m00 a + m10 b + m30, and so on.
  let (a1, b1, c1) = (
    m[0][0] - u * m[0][3],
    m[1][0] - u * m[1][3],
    u * m[3][3] - m[3][0],
  );
  let (a2, b2, c2) = (
    m[0][1] - v * m[0][3],
    m[1][1] - v * m[1][3],
    v * m[3][3] - m[3][1],
  );
  let determinant = a1 * b2 - a2 * b1;
  if !determinant.is_finite() || determinant.abs() < 1e-12 {
    return None;
  }
  let a = (c1 * b2 - c2 * b1) / determinant;
  let b = (a1 * c2 - a2 * c1) / determinant;
  let w = m[0][3] * a + m[1][3] * b + m[3][3];
  (w > 1e-4).then_some((origin[0] + a, origin[1] - b))
}

/// The float's amplitude over time: from `from` to `to` along a zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Envelope {
  from: f32,
  to: f32,
  started: Instant,
}

impl Envelope {
  fn at(&self, now: Instant, timing: Timing) -> f32 {
    self.from + (self.to - self.from) * timing.progress(self.started, now)
  }
}

/// The float of one Expo, from its zoom out to the end of its zoom in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Float {
  amount: f32,
  opened: Instant,
  envelope: Envelope,
}

impl Float {
  /// The float of an Expo opened at `now` with `config`, rising with the
  /// zoom out that starts then.
  pub fn new(config: &ExpoFloatConfig, now: Instant) -> Self {
    Self {
      amount: config.amount(),
      opened: now,
      envelope: Envelope {
        from: 0.0,
        to: 1.0,
        started: now,
      },
    }
  }

  /// No float: the cells are drawn flat.
  pub fn off(now: Instant) -> Self {
    Self::new(
      &ExpoFloatConfig {
        enabled: false,
        intensity: 0.0,
      },
      now,
    )
  }

  /// Whether the cells move at all, and Expo needs a frame on every
  /// refresh while it is open.
  pub fn moving(&self) -> bool {
    self.amount > 0.0
  }

  /// Settles the cells flat along the zoom in that starts at `now`, from
  /// wherever the amplitude is then.
  pub fn settle(&mut self, now: Instant, timing: Timing) {
    self.envelope = Envelope {
      from: self.envelope.at(now, timing),
      to: 0.0,
      started: now,
    };
  }

  /// The pose of cell `index` at `now`, along the zoom of `timing`.
  pub fn pose(&self, index: usize, now: Instant, timing: Timing) -> Pose {
    let amount = self.amount * self.envelope.at(now, timing);
    let elapsed = now.saturating_duration_since(self.opened).as_secs_f64();
    pose(index, elapsed, f64::from(amount))
  }

  /// The transform of each of `cells` at `now`, `None` for a flat one.
  pub fn projections(
    &self,
    cells: &[RenderRect],
    now: Instant,
    timing: Timing,
  ) -> Vec<Option<Projection>> {
    cells
      .iter()
      .enumerate()
      .map(|(index, cell)| projection(*cell, self.pose(index, now, timing)))
      .collect()
  }
}

/// Gives each flat plain tile among `tiles` the transform of the cell of
/// `cells` its centre is in, `projections` holding one per cell: the
/// cells' fills, the thumbnails cut to them and the layers drawn in them.
pub fn apply(
  tiles: &mut [RenderTile<'_>],
  cells: &[RenderRect],
  projections: &[Option<Projection>],
) {
  for tile in tiles {
    if tile.projection.is_some()
      || !matches!(tile.effect, TileEffect::None)
      || tile.geometry.width == 0
      || tile.geometry.height == 0
    {
      continue;
    }
    let geometry = tile.geometry;
    let x = f64::from(geometry.x) + f64::from(geometry.width) / 2.0;
    let y = f64::from(geometry.y) + f64::from(geometry.height) / 2.0;
    let cell = cells.iter().position(|cell| contains(*cell, x, y));
    if let Some(projection) =
      cell.and_then(|index| projections.get(index).copied().flatten())
    {
      tile.projection = Some(projection);
    }
  }
}

/// Whether (`x`, `y`) lies inside `rect`.
pub(crate) fn contains(rect: RenderRect, x: f64, y: f64) -> bool {
  x >= f64::from(rect.x)
    && y >= f64::from(rect.y)
    && x < f64::from(rect.x) + f64::from(rect.width)
    && y < f64::from(rect.y) + f64::from(rect.height)
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;

  const CELL: RenderRect = RenderRect {
    x: 100,
    y: 50,
    width: 600,
    height: 400,
  };

  fn corners(cell: RenderRect) -> [(f32, f32); 4] {
    let (left, top) = (cell.x as f32, cell.y as f32);
    let right = left + cell.width as f32;
    let bottom = top + cell.height as f32;
    [(left, top), (right, top), (right, bottom), (left, bottom)]
  }

  fn drawn(projection: &Projection, x: f32, y: f32) -> [f32; 2] {
    projection.apply(x, y).expect("in front of the eye").0
  }

  #[test]
  fn a_flat_pose_or_no_intensity_draws_the_cell_as_it_is() {
    assert!(pose(3, 12.5, 0.0).is_flat());
    assert_eq!(projection(CELL, Pose::default()), None);
    // A tiny pose keeps every corner within a hundredth of a pixel.
    let tiny = Pose {
      tilt_x: 1e-7,
      tilt_y: 0.0,
      depth: 0.0,
    };
    let projection = projection(CELL, tiny).expect("a transform");
    for (x, y) in corners(CELL) {
      let [dx, dy] = drawn(&projection, x, y);
      assert!((dx - x).abs() < 0.01 && (dy - y).abs() < 0.01);
    }
  }

  #[test]
  fn the_motion_stays_within_its_amplitudes_and_is_slow() {
    let tilt = MAX_TILT_DEGREES.to_radians();
    let mut previous = pose(2, 0.0, 1.0);
    let mut seen = Pose::default();
    // Ten minutes at 60 frames a second.
    for frame in 1..36_000 {
      let now = pose(2, f64::from(frame) / 60.0, 1.0);
      assert!(now.tilt_x.abs() <= tilt + 1e-12);
      assert!(now.tilt_y.abs() <= tilt + 1e-12);
      assert!(now.depth.abs() <= MAX_DEPTH + 1e-12);
      // Never more than a fiftieth of a degree and 0.06 pixels between
      // two frames: no jumps.
      assert!((now.tilt_x - previous.tilt_x).abs() < 0.02_f64.to_radians());
      assert!((now.tilt_y - previous.tilt_y).abs() < 0.02_f64.to_radians());
      assert!((now.depth - previous.depth).abs() < 0.06);
      seen.tilt_x = seen.tilt_x.max(now.tilt_x.abs());
      seen.depth = seen.depth.max(now.depth.abs());
      previous = now;
    }
    // It uses its range.
    assert!(seen.tilt_x > 0.95 * tilt && seen.depth > 0.95 * MAX_DEPTH);
    // Twice the intensity, twice the motion.
    let double = pose(2, 4.0, 2.0);
    let single = pose(2, 4.0, 1.0);
    assert!((double.depth - 2.0 * single.depth).abs() < 1e-9);
  }

  #[test]
  fn each_cell_has_its_own_phase() {
    let poses = (0..9)
      .map(|index| pose(index, 3.0, 1.0))
      .collect::<Vec<_>>();
    for (index, a) in poses.iter().enumerate() {
      for b in &poses[index + 1..] {
        assert!(
          (a.tilt_x - b.tilt_x).abs() > 1e-4
            || (a.tilt_y - b.tilt_y).abs() > 1e-4,
          "{poses:?}"
        );
      }
    }
  }

  #[test]
  fn tilts_and_depth_move_the_corners_by_a_few_pixels() {
    let tilt = MAX_TILT_DEGREES.to_radians();
    let projection = |pose| projection(CELL, pose).expect("a transform");
    // About y, the right edge turns away and shrinks, the left grows.
    let turned = projection(Pose {
      tilt_y: tilt,
      ..Pose::default()
    });
    let [right, top_right] = drawn(&turned, 700.0, 50.0);
    let [left, top_left] = drawn(&turned, 100.0, 50.0);
    assert!(right < 700.0 && right > 694.0, "{right}");
    assert!(top_right > 50.0 && top_right < 53.0, "{top_right}");
    assert!(left < 100.0 && left > 96.0, "{left}");
    assert!(top_left < 50.0, "{top_left}");
    // About x, the top edge comes closer and widens, the bottom narrows.
    let tipped = projection(Pose {
      tilt_x: tilt,
      ..Pose::default()
    });
    let [top_left, top] = drawn(&tipped, 100.0, 50.0);
    let [bottom_left, _] = drawn(&tipped, 100.0, 450.0);
    assert!(top_left < 100.0 && bottom_left > 100.0);
    assert!(top < 50.0 && top > 47.0, "{top}");
    // Towards the eye, the cell grows about its centre by a few pixels.
    let lifted = projection(Pose {
      depth: MAX_DEPTH,
      ..Pose::default()
    });
    let [x, y] = drawn(&lifted, 100.0, 50.0);
    assert!(x < 100.0 && x > 92.0 && y < 50.0, "{x} {y}");
    let [cx, cy] = drawn(&lifted, 400.0, 250.0);
    assert!((cx - 400.0).abs() < 1e-3 && (cy - 250.0).abs() < 1e-3);
  }

  #[test]
  fn unproject_inverts_the_projection() {
    let projection = projection(
      CELL,
      Pose {
        tilt_x: 0.03,
        tilt_y: -0.02,
        depth: 6.0,
      },
    )
    .expect("a transform");
    for (x, y) in [(100.0, 50.0), (650.0, 420.0), (400.0, 250.0)] {
      let [sx, sy] = drawn(&projection, x, y);
      let (fx, fy) = unproject(&projection, f64::from(sx), f64::from(sy))
        .expect("a point of the plane");
      assert!((fx - f64::from(x)).abs() < 0.05, "{fx} {x}");
      assert!((fy - f64::from(y)).abs() < 0.05, "{fy} {y}");
    }
  }

  #[test]
  fn the_float_rises_with_the_zoom_out_and_settles_with_the_zoom_in() {
    let opened = Instant::now();
    let timing = Timing::linear(Duration::from_millis(300));
    let float = Float::new(&ExpoFloatConfig::default(), opened);
    assert!(float.moving());
    // Flat on the zoom's first frame, full once it ends.
    assert!(float.pose(4, opened, timing).is_flat());
    let later = opened + Duration::from_secs(5);
    assert_eq!(
      float.pose(4, later, timing),
      pose(4, 5.0, 1.0),
      "the configured motion once open"
    );
    let half = float.pose(4, opened + Duration::from_millis(150), timing);
    let whole = pose(4, 0.15, 1.0);
    assert!((half.depth - whole.depth / 2.0).abs() < 1e-6);
    // Leaving half way through the motion's rise starts from there.
    let mut leaving = float;
    let left = opened + Duration::from_millis(150);
    leaving.settle(left, timing);
    let start = leaving.pose(4, left, timing);
    assert!((start.depth - half.depth).abs() < 1e-6);
    assert!(
      leaving
        .pose(4, left + Duration::from_millis(300), timing)
        .is_flat()
    );
    // Leaving after the rise goes from full to flat.
    let mut leaving = float;
    leaving.settle(later, timing);
    assert_eq!(leaving.pose(4, later, timing), pose(4, 5.0, 1.0));
    assert!(
      leaving
        .pose(4, later + Duration::from_millis(300), timing)
        .is_flat()
    );
  }

  #[test]
  fn a_float_turned_off_stays_flat() {
    let now = Instant::now();
    let timing = Timing::linear(Duration::ZERO);
    let off = Float::new(
      &ExpoFloatConfig {
        enabled: false,
        intensity: 1.0,
      },
      now,
    );
    assert!(!off.moving());
    let later = now + Duration::from_secs(3);
    assert_eq!(off.projections(&[CELL, CELL], later, timing), [None, None]);
    assert!(!Float::off(now).moving());
  }

  #[test]
  fn tiles_take_the_transform_of_the_cell_they_are_in() {
    let cells = [CELL, RenderRect { x: 710, ..CELL }];
    let projections = [
      projection(
        cells[0],
        Pose {
          depth: 2.0,
          ..Pose::default()
        },
      ),
      None,
    ];
    let mut tiles = vec![
      RenderTile::solid(cells[0], [1.0; 4]),
      RenderTile::solid(
        RenderRect {
          x: 120,
          y: 60,
          width: 20,
          height: 20,
        },
        [1.0; 4],
      ),
      RenderTile::solid(cells[1], [1.0; 4]),
      // Outside both cells: the dragged thumbnail, say.
      RenderTile::solid(
        RenderRect {
          x: 0,
          y: 0,
          width: 20,
          height: 20,
        },
        [1.0; 4],
      ),
    ];
    apply(&mut tiles, &cells, &projections);
    assert_eq!(tiles[0].projection, projections[0]);
    assert_eq!(tiles[1].projection, projections[0]);
    assert_eq!(tiles[2].projection, None);
    assert_eq!(tiles[3].projection, None);
  }
}
