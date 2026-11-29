//! Prettier drags, a Shingle extra (docs/design/wayfire-gaps.md,
//! prettier tile dragging as built).
//!
//! While a window is dragged with the move binding it is lifted: it
//! shrinks a little about the pointer, casts a soft shadow and tilts
//! faintly with the drag's speed, springing flat again when the pointer
//! stops. The drop target is a rounded outline that glides between
//! candidates, and the tiles that would move slide towards where the drop
//! would put them. A drop flies the window from the pointer into its tile
//! and a cancel flies it back, scale and tilt settling as it lands.
//!
//! Everything moves on springs that are solved exactly for any frame
//! interval ([`Spring::step`]), so the motion is the same at every refresh
//! rate, and each says when it has come to rest, after which no frame is
//! asked for. Only the drawing changes: the drop is still decided by the
//! pointer, and input still goes where the windows really are.

use std::{collections::HashMap, time::Instant};

use shingle_config::DragEffectsConfig;
use shingle_core::WindowId;
use shingle_render::{GpuTexture, Projection, RenderRect, RenderTile};

use crate::expo_float::{self, Pose};

/// How long the lift takes to ease in when a drag starts, in
/// milliseconds.
pub(crate) const LIFT_MS: u64 = 150;
/// `omega * settle time` of a critically damped spring that has
/// `SETTLE_SHARE` of its distance left at its settle time:
/// `(1 + w) e^-w = 0.01`.
const SETTLE_OMEGA_TIME: f64 = 6.638;
/// The point that trails the pointer and gives the tilt its speed: its
/// spring's angular frequency, in radians a second.
const LAG_OMEGA: f64 = 20.0;
/// How far, in logical pixels, the trailing point has to fall behind the
/// pointer for the tilt to reach three quarters of its largest.
const TILT_REACH: f64 = 120.0;
/// The tilt's own spring: a little underdamped, so that the window sways
/// once before it rests.
const TILT_OMEGA: f64 = 22.0;
const TILT_ZETA: f64 = 0.55;
/// Opacity of the shadow right under the lifted window's edge.
pub(crate) const SHADOW_ALPHA: f64 = 0.38;
/// How far down the shadow falls, as a share of its reach.
const SHADOW_DROP: f64 = 0.3;
/// The longest step a spring takes in one frame, in seconds, so that a
/// frame after a rest starts the motion gently.
const MAX_STEP: f64 = 0.05;
/// Distances in logical pixels, and speeds in pixels a second, under
/// which a rectangle's spring is at rest.
const REST_DISTANCE: f64 = 0.4;
const REST_SPEED: f64 = 6.0;
/// The same for the lift's and the outline's 0 to 1 springs and the
/// tilt, in radians.
const REST_SHARE: f64 = 0.002;
/// The drop target's outline: its corner radius and how far it is inset
/// from the rectangle the drop would fill, in logical pixels, and the
/// share of the base colour's alpha its fill keeps.
pub(crate) const OUTLINE_RADIUS: u32 = 12;
pub(crate) const OUTLINE_INSET: i32 = 6;
pub(crate) const FILL_SHARE: f64 = 0.4;

/// One value on a damped spring: where it is and how fast it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spring {
  /// The value.
  pub(crate) value: f64,
  /// Its speed, in units a second.
  pub(crate) velocity: f64,
}

impl Spring {
  /// A spring at rest at `value`.
  pub(crate) fn at(value: f64) -> Self {
    Self {
      value,
      velocity: 0.0,
    }
  }

  /// Moves the value towards `target` for `dt` seconds on a spring of
  /// angular frequency `omega` and damping ratio `zeta`, critically
  /// damped from 1 up. The closed form, so that any `dt` gives the same
  /// path; `omega` `None` jumps to the target.
  pub(crate) fn step(
    &mut self,
    target: f64,
    omega: Option<f64>,
    zeta: f64,
    dt: f64,
  ) {
    let Some(omega) = omega.filter(|omega| omega.is_finite() && *omega > 0.0)
    else {
      *self = Self::at(target);
      return;
    };
    if dt <= 0.0 {
      return;
    }
    let x = self.value - target;
    let v = self.velocity;
    let (x, v) = if zeta >= 1.0 {
      let decay = (-omega * dt).exp();
      let b = v + omega * x;
      ((x + b * dt) * decay, (v - omega * b * dt) * decay)
    } else {
      let a = zeta * omega;
      let damped = omega * (1.0 - zeta * zeta).sqrt();
      let decay = (-a * dt).exp();
      let (sin, cos) = (damped * dt).sin_cos();
      (
        decay * (x * cos + (v + a * x) / damped * sin),
        decay * (v * cos - (a * v + omega * omega * x) / damped * sin),
      )
    };
    self.value = target + x;
    self.velocity = v;
  }

  /// Whether the value is within `distance` of `target` and slower than
  /// `speed`.
  pub(crate) fn rests_at(
    &self,
    target: f64,
    distance: f64,
    speed: f64,
  ) -> bool {
    (self.value - target).abs() <= distance && self.velocity.abs() <= speed
  }
}

/// The angular frequency of a critically damped spring that settles in
/// `ms` milliseconds, `None` (a jump) for 0.
pub(crate) fn omega_for(ms: u64) -> Option<f64> {
  (ms > 0).then(|| SETTLE_OMEGA_TIME / (ms as f64 / 1000.0))
}

/// A rectangle in logical pixels of the layout, with fractions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Area {
  /// Left edge.
  pub(crate) x: f64,
  /// Top edge.
  pub(crate) y: f64,
  /// Width.
  pub(crate) width: f64,
  /// Height.
  pub(crate) height: f64,
}

impl Area {
  /// `rect`'s area.
  pub(crate) fn of(rect: RenderRect) -> Self {
    Self {
      x: f64::from(rect.x),
      y: f64::from(rect.y),
      width: f64::from(rect.width),
      height: f64::from(rect.height),
    }
  }

  /// The pixel rectangle nearest the area, its edges rounded.
  pub(crate) fn rect(self) -> RenderRect {
    let left = self.x.round();
    let top = self.y.round();
    let right = (self.x + self.width).round();
    let bottom = (self.y + self.height).round();
    RenderRect {
      x: left as i32,
      y: top as i32,
      width: (right - left).max(0.0) as u32,
      height: (bottom - top).max(0.0) as u32,
    }
  }

  /// The area moved by (`dx`, `dy`).
  pub(crate) fn moved(self, dx: f64, dy: f64) -> Self {
    Self {
      x: self.x + dx,
      y: self.y + dy,
      ..self
    }
  }

  /// The area scaled by `scale` about the point (`x`, `y`).
  pub(crate) fn scaled_about(self, scale: f64, x: f64, y: f64) -> Self {
    Self {
      x: x + (self.x - x) * scale,
      y: y + (self.y - y) * scale,
      width: self.width * scale,
      height: self.height * scale,
    }
  }

  /// The area grown by `by` on every side; shrunk for a negative `by`.
  pub(crate) fn grown(self, by: f64) -> Self {
    Self {
      x: self.x - by,
      y: self.y - by,
      width: (self.width + 2.0 * by).max(0.0),
      height: (self.height + 2.0 * by).max(0.0),
    }
  }
}

/// A rectangle on four critically damped springs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RectSpring {
  edges: [Spring; 4],
}

impl RectSpring {
  /// At rest at `area`.
  pub(crate) fn at(area: Area) -> Self {
    Self {
      edges: [area.x, area.y, area.width, area.height].map(Spring::at),
    }
  }

  /// Where it is.
  pub(crate) fn area(&self) -> Area {
    let [x, y, width, height] = self.edges.map(|spring| spring.value);
    Area {
      x,
      y,
      width: width.max(0.0),
      height: height.max(0.0),
    }
  }

  /// Moves towards `target` for `dt` seconds.
  pub(crate) fn step(&mut self, target: Area, omega: Option<f64>, dt: f64) {
    let goals = [target.x, target.y, target.width, target.height];
    for (spring, goal) in self.edges.iter_mut().zip(goals) {
      spring.step(goal, omega, 1.0, dt);
    }
  }

  /// Whether it has come to rest at `target`.
  pub(crate) fn rests_at(&self, target: Area) -> bool {
    let goals = [target.x, target.y, target.width, target.height];
    self
      .edges
      .iter()
      .zip(goals)
      .all(|(spring, goal)| spring.rests_at(goal, REST_DISTANCE, REST_SPEED))
  }
}

/// What the lifted window does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
  /// It is held: it follows the pointer, lifted.
  Held,
  /// It was let go and flies to its place, on this spring.
  Flying(RectSpring),
}

/// The window being dragged, or flying to its place after the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lift {
  /// The window.
  pub(crate) window: WindowId,
  /// Where the pointer was when the drag started.
  grab: (f64, f64),
  /// Whether the window is tiled, so that the drawing moves it with the
  /// pointer from where it was grabbed; the compositor moves a floating
  /// one itself.
  tiled: bool,
  phase: Phase,
  /// How lifted it is, 0 flat to 1 lifted.
  lift: Spring,
  /// The point that trails the pointer.
  lag: [Spring; 2],
  /// The tilt about the horizontal and the vertical axis, in radians.
  tilt: [Spring; 2],
}

/// How the lifted window is drawn at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LiftedLook {
  /// Where its visible geometry is drawn.
  pub(crate) area: Area,
  /// Its tilt, as [`Pose`] has it, depth 0.
  pub(crate) tilt_x: f64,
  /// See `tilt_x`.
  pub(crate) tilt_y: f64,
  /// The shadow's opacity, 0 to [`SHADOW_ALPHA`].
  pub(crate) shadow: f64,
}

impl Lift {
  /// A drag of `window` that starts with the pointer at `pointer`.
  pub(crate) fn new(
    window: WindowId,
    pointer: (f64, f64),
    tiled: bool,
  ) -> Self {
    Self {
      window,
      grab: pointer,
      tiled,
      phase: Phase::Held,
      lift: Spring::at(0.0),
      lag: [Spring::at(pointer.0), Spring::at(pointer.1)],
      tilt: [Spring::at(0.0); 2],
    }
  }

  /// Whether the window is still held.
  pub(crate) fn held(&self) -> bool {
    self.phase == Phase::Held
  }

  /// Lets the window go: from `drawn`, where it is drawn now, it flies to
  /// its place, its lift and tilt going back to flat.
  pub(crate) fn release(&mut self, drawn: Area) {
    if self.held() {
      self.phase = Phase::Flying(RectSpring::at(drawn));
    }
  }

  /// The tilt the trailing point asks for while held: up to `tilt`
  /// degrees, more the further it lags, the leading edge turned away.
  fn tilt_goal(&self, pointer: (f64, f64), tilt: f64) -> [f64; 2] {
    if !self.held() {
      return [0.0; 2];
    }
    let largest = tilt.to_radians();
    let dx = pointer.0 - self.lag[0].value;
    let dy = pointer.1 - self.lag[1].value;
    [
      largest * (dy / TILT_REACH).tanh(),
      largest * (dx / TILT_REACH).tanh(),
    ]
  }

  /// Advances the springs by `dt` seconds with the pointer at `pointer`
  /// and the window's place `home`, its visible geometry, which a flight
  /// lands on.
  pub(crate) fn step(
    &mut self,
    config: &DragEffectsConfig,
    pointer: (f64, f64),
    home: Area,
    dt: f64,
  ) {
    let spring = omega_for(config.spring);
    let (lift_goal, lift_omega) = if self.held() {
      (1.0, omega_for(LIFT_MS))
    } else {
      (0.0, spring)
    };
    self.lift.step(lift_goal, lift_omega, 1.0, dt);
    for (lag, goal) in self.lag.iter_mut().zip([pointer.0, pointer.1]) {
      lag.step(goal, Some(LAG_OMEGA), 1.0, dt);
    }
    let goal = self.tilt_goal(pointer, config.tilt);
    for (tilt, goal) in self.tilt.iter_mut().zip(goal) {
      tilt.step(goal, Some(TILT_OMEGA), TILT_ZETA, dt);
    }
    if let Phase::Flying(flight) = &mut self.phase {
      flight.step(home, spring, dt);
    }
  }

  /// How it is drawn, with the pointer at `pointer` and its visible
  /// geometry at `home`.
  pub(crate) fn look(
    &self,
    config: &DragEffectsConfig,
    pointer: (f64, f64),
    home: Area,
  ) -> LiftedLook {
    let lift = self.lift.value.clamp(0.0, 1.0);
    let area = match self.phase {
      Phase::Held => {
        let moved = if self.tiled {
          home.moved(pointer.0 - self.grab.0, pointer.1 - self.grab.1)
        } else {
          home
        };
        let scale = 1.0 - (1.0 - config.lift_scale) * lift;
        moved.scaled_about(scale, pointer.0, pointer.1)
      }
      Phase::Flying(flight) => flight.area(),
    };
    LiftedLook {
      area,
      tilt_x: self.tilt[0].value,
      tilt_y: self.tilt[1].value,
      shadow: SHADOW_ALPHA * lift,
    }
  }

  /// Whether nothing moves any more: held, fully lifted, the pointer
  /// still and the tilt flat; or landed at `home`.
  pub(crate) fn rests(&self, pointer: (f64, f64), home: Area) -> bool {
    let flat = self
      .tilt
      .iter()
      .all(|tilt| tilt.rests_at(0.0, REST_SHARE, REST_SHARE * 10.0));
    let caught = self
      .lag
      .iter()
      .zip([pointer.0, pointer.1])
      .all(|(lag, goal)| lag.rests_at(goal, REST_DISTANCE, REST_SPEED));
    match self.phase {
      Phase::Held => {
        flat && caught && self.lift.rests_at(1.0, REST_SHARE, REST_SHARE * 10.0)
      }
      Phase::Flying(flight) => {
        flat
          && flight.rests_at(home)
          && self.lift.rests_at(0.0, REST_SHARE, REST_SHARE * 10.0)
      }
    }
  }
}

/// The drop target's outline, which glides from one candidate to the
/// next and fades in and out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Glide {
  rect: Option<RectSpring>,
  alpha: Spring,
  goal: Option<Area>,
}

impl Glide {
  /// Advances towards `goal`, the rectangle the drop would fill, or fades
  /// out without one, for `dt` seconds.
  pub(crate) fn step(
    &mut self,
    goal: Option<Area>,
    omega: Option<f64>,
    dt: f64,
  ) {
    self.goal = goal;
    match (goal, &mut self.rect) {
      (Some(goal), Some(rect)) => rect.step(goal, omega, dt),
      // A first target shows where it is, fading in.
      (Some(goal), None) => self.rect = Some(RectSpring::at(goal)),
      (None, _) => {}
    }
    let target = if goal.is_some() { 1.0 } else { 0.0 };
    self.alpha.step(target, omega, 1.0, dt);
    if goal.is_none() && self.alpha.rests_at(0.0, REST_SHARE, REST_SHARE * 10.0)
    {
      *self = Self::default();
    }
  }

  /// Where the outline is drawn and its opacity, 0 to 1; `None` when
  /// nothing shows.
  pub(crate) fn shown(&self) -> Option<(Area, f64)> {
    let alpha = self.alpha.value.clamp(0.0, 1.0);
    self
      .rect
      .filter(|_| alpha > 0.0)
      .map(|rect| (rect.area(), alpha))
  }

  /// Whether it has come to rest, at its goal or gone.
  pub(crate) fn rests(&self) -> bool {
    match (self.goal, self.rect) {
      (Some(goal), Some(rect)) => {
        rect.rests_at(goal)
          && self.alpha.rests_at(1.0, REST_SHARE, REST_SHARE * 10.0)
      }
      (None, None) => true,
      _ => false,
    }
  }
}

/// The springs of a drag: the lifted window, the drop target and the
/// tiles making room.
#[derive(Debug, Default)]
pub(crate) struct DragEffects {
  /// The window being dragged or flying home.
  pub(crate) lift: Option<Lift>,
  /// The drop target's outline.
  pub(crate) glide: Glide,
  /// The tiles drawn away from their place, towards where the drop would
  /// put them or back home after it.
  pub(crate) room: HashMap<WindowId, RectSpring>,
  /// When the springs were last advanced.
  last: Option<Instant>,
}

/// What the springs move towards on one frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Goals {
  /// The pointer.
  pub(crate) pointer: (f64, f64),
  /// The lifted window's visible geometry, where it lands.
  pub(crate) home: Option<Area>,
  /// The rectangle the drop would fill.
  pub(crate) target: Option<Area>,
  /// Each window that may make room: where it is and where the drop
  /// would put it.
  pub(crate) room: HashMap<WindowId, (Area, Area)>,
}

impl DragEffects {
  /// Whether anything is drawn differently from the layout.
  pub(crate) fn active(&self) -> bool {
    self.lift.is_some() || self.glide.shown().is_some() || !self.room.is_empty()
  }

  /// Advances every spring to `now` towards `goals`; returns whether
  /// anything still moves, so that another frame is needed. A lift that
  /// landed, a gone outline and tiles back home are forgotten.
  pub(crate) fn advance(
    &mut self,
    config: &DragEffectsConfig,
    now: Instant,
    goals: &Goals,
  ) -> bool {
    let dt = self.last.map_or(0.0, |last| {
      now
        .saturating_duration_since(last)
        .as_secs_f64()
        .min(MAX_STEP)
    });
    self.last = Some(now);
    let spring = omega_for(config.spring);
    let mut moving = false;
    if let Some(lift) = &mut self.lift {
      match goals.home {
        Some(home) => {
          lift.step(config, goals.pointer, home, dt);
          if lift.rests(goals.pointer, home) {
            if !lift.held() {
              self.lift = None;
            }
          } else {
            moving = true;
          }
        }
        None => self.lift = None,
      }
    }
    self.glide.step(goals.target, spring, dt);
    moving |= !self.glide.rests();
    self
      .room
      .retain(|window, _| goals.room.contains_key(window));
    for (window, (place, goal)) in &goals.room {
      match self.room.get_mut(window) {
        Some(rect) => {
          rect.step(*goal, spring, dt);
          if !rect.rests_at(*goal) {
            moving = true;
          } else if goal == place {
            self.room.remove(window);
          }
        }
        None if goal != place => {
          let mut rect = RectSpring::at(*place);
          rect.step(*goal, spring, dt);
          self.room.insert(*window, rect);
          moving = true;
        }
        None => {}
      }
    }
    // At rest the next frame, after a pause, starts from there.
    if !moving {
      self.last = None;
    }
    moving
  }
}

/// The perspective transform that tilts a window drawn at `area` as
/// `look` says, about its centre; `None` when flat.
pub(crate) fn tilt_projection(
  area: RenderRect,
  look: &LiftedLook,
) -> Option<Projection> {
  expo_float::projection(
    area,
    Pose {
      tilt_x: look.tilt_x,
      tilt_y: look.tilt_y,
      depth: 0.0,
    },
  )
}

/// Where the shadow of a window drawn at `area` is drawn, for a shadow
/// reaching `reach` pixels past its edge: grown by the reach and fallen a
/// little.
pub(crate) fn shadow_area(area: Area, reach: u32) -> Area {
  let reach = f64::from(reach);
  area.grown(reach).moved(0.0, reach * SHADOW_DROP)
}

/// The outline's rectangle for a drop that fills `rect`: inset, so that it
/// reads as a card in the space.
pub(crate) fn outline_area(rect: RenderRect) -> Area {
  let inset = f64::from(OUTLINE_INSET)
    .min(f64::from(rect.width) / 4.0)
    .min(f64::from(rect.height) / 4.0);
  Area::of(rect).grown(-inset)
}

/// sRGB encoding of a linear value 0 to 1.
fn linear_to_srgb(value: f64) -> f64 {
  let value = value.clamp(0.0, 1.0);
  if value <= 0.003_130_8 {
    value * 12.92
  } else {
    1.055 * value.powf(1.0 / 2.4) - 0.055
  }
}

/// RGBA bytes of a white coverage mask, premultiplied, for an sRGB
/// texture: each texel samples as `coverage` in every channel, so that a
/// tile's premultiplied colour multiplies it.
fn mask_bytes(coverage: &[f64]) -> Vec<u8> {
  coverage
    .iter()
    .flat_map(|&value| {
      let value = value.clamp(0.0, 1.0);
      let encoded = (linear_to_srgb(value) * 255.0).round() as u8;
      let alpha = (value * 255.0).round() as u8;
      [encoded, encoded, encoded, alpha]
    })
    .collect()
}

/// A mask of `corner + 1 + corner` texels a side for [`nine_slice`]: the
/// coverage of a shape `coverage(x, y)` gives at each texel centre, in
/// texels from the top left.
fn square_mask(
  corner: u32,
  coverage: impl Fn(f64, f64) -> f64,
) -> (u32, Vec<u8>) {
  let side = 2 * corner + 1;
  let values = (0..side)
    .flat_map(|y| (0..side).map(move |x| (x, y)))
    .map(|(x, y)| coverage(f64::from(x) + 0.5, f64::from(y) + 0.5))
    .collect::<Vec<_>>();
  (side, mask_bytes(&values))
}

/// How far the point (`x`, `y`) is outside a square of `side` texels whose
/// corners are rounded by `radius`; negative inside.
fn rounded_distance(side: f64, radius: f64, x: f64, y: f64) -> f64 {
  let half = side / 2.0;
  let qx = (x - half).abs() - (half - radius);
  let qy = (y - half).abs() - (half - radius);
  let outside = qx.max(0.0).hypot(qy.max(0.0));
  outside + qx.max(qy).min(0.0) - radius
}

/// The mask of the outline's fill: a square rounded by `radius` texels,
/// its edge antialiased.
pub(crate) fn fill_mask(radius: u32) -> (u32, Vec<u8>) {
  let side = f64::from(2 * radius + 1);
  let radius = f64::from(radius);
  square_mask(radius as u32, |x, y| {
    (0.5 - rounded_distance(side, radius, x, y)).clamp(0.0, 1.0)
  })
}

/// The mask of the outline's border: a ring `width` texels wide just
/// inside a square rounded by `radius` texels, antialiased on both edges.
pub(crate) fn ring_mask(radius: u32, width: u32) -> (u32, Vec<u8>) {
  let side = f64::from(2 * radius + 1);
  let radius_f = f64::from(radius);
  let width = f64::from(width);
  square_mask(radius, |x, y| {
    let distance = rounded_distance(side, radius_f, x, y);
    let outer = (0.5 - distance).clamp(0.0, 1.0);
    let inner = (0.5 - (distance + width)).clamp(0.0, 1.0);
    outer - inner
  })
}

/// The mask of a shadow whose corners are `corner` texels: full in the
/// middle, falling off smoothly over the outer `corner` texels of each
/// side, rounded at the corners. Drawn over a window grown by `reach`
/// with corners of twice the reach, it is half way down at the window's
/// edge.
pub(crate) fn shadow_mask(corner: u32) -> (u32, Vec<u8>) {
  let corner = corner.max(1);
  let side = f64::from(2 * corner + 1);
  let reach = f64::from(corner);
  square_mask(corner, |x, y| {
    // Distance in from the edge of the square, rounded at the corners.
    let distance = -rounded_distance(side, reach, x, y);
    let t = (distance / reach).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
  })
}

/// The nine tiles that draw `texture`, a mask of `corner + 1 + corner`
/// texels a side, stretched over `area` with `color`: its corners at
/// `corner_size` logical pixels, its middle row and column stretched.
/// Nothing for an area smaller than two corners.
pub(crate) fn nine_slice<'a>(
  area: Area,
  corner_size: f64,
  texture: &'a GpuTexture,
  color: [f32; 4],
) -> Vec<RenderTile<'a>> {
  if area.width < 2.0 * corner_size || area.height < 2.0 * corner_size {
    return Vec::new();
  }
  let side = texture.width().max(1) as f32;
  let corner = (side - 1.0) / 2.0;
  // The texture's split points, and the area's.
  let us = [0.0, corner / side, (corner + 1.0) / side, 1.0];
  let xs = [
    area.x,
    area.x + corner_size,
    area.x + area.width - corner_size,
    area.x + area.width,
  ];
  let ys = [
    area.y,
    area.y + corner_size,
    area.y + area.height - corner_size,
    area.y + area.height,
  ];
  let mut tiles = Vec::with_capacity(9);
  for row in 0..3 {
    for column in 0..3 {
      let rect = Area {
        x: xs[column],
        y: ys[row],
        width: xs[column + 1] - xs[column],
        height: ys[row + 1] - ys[row],
      }
      .rect();
      if rect.width == 0 || rect.height == 0 {
        continue;
      }
      let mut tile = RenderTile::textured(rect, texture);
      tile.uv = [us[column], us[row], us[column + 1], us[row + 1]];
      tile.color = color;
      tiles.push(tile);
    }
  }
  tiles
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;

  fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
    Area {
      x,
      y,
      width,
      height,
    }
  }

  /// Steps `spring` towards `target` in `steps` steps of `dt`.
  fn run(
    spring: &mut Spring,
    target: f64,
    omega: f64,
    zeta: f64,
    dt: f64,
    steps: usize,
  ) {
    for _ in 0..steps {
      spring.step(target, Some(omega), zeta, dt);
    }
  }

  #[test]
  fn the_spring_is_the_same_at_every_frame_rate() {
    let omega = omega_for(200).unwrap();
    for zeta in [1.0, TILT_ZETA] {
      let mut coarse = Spring::at(0.0);
      let mut fine = Spring::at(0.0);
      run(&mut coarse, 100.0, omega, zeta, 1.0 / 60.0, 6);
      run(&mut fine, 100.0, omega, zeta, 1.0 / 240.0, 24);
      assert!(
        (coarse.value - fine.value).abs() < 1e-9,
        "{coarse:?} {fine:?}"
      );
      assert!((coarse.velocity - fine.velocity).abs() < 1e-7);
    }
  }

  #[test]
  fn a_critically_damped_spring_settles_in_its_time_without_overshoot() {
    let omega = omega_for(200).unwrap();
    let mut spring = Spring::at(0.0);
    let mut largest: f64 = 0.0;
    for _ in 0..12 {
      spring.step(100.0, Some(omega), 1.0, 1.0 / 60.0);
      largest = largest.max(spring.value);
    }
    // 200 ms: 1 % left.
    assert!((spring.value - 99.0).abs() < 0.05, "{spring:?}");
    assert!(largest <= 100.0, "no overshoot");
    // Halfway in time it is well past halfway in distance.
    let mut half = Spring::at(0.0);
    half.step(100.0, Some(omega), 1.0, 0.1);
    assert!(half.value > 80.0, "{half:?}");
    // Its speed starts at 0 and comes back to it: no jump.
    let mut first = Spring::at(0.0);
    first.step(100.0, Some(omega), 1.0, 1e-4);
    assert!(first.value < 0.01);
  }

  #[test]
  fn an_underdamped_spring_sways_once_and_rests() {
    let mut spring = Spring::at(1.0);
    let mut lowest: f64 = 1.0;
    for _ in 0..60 {
      spring.step(0.0, Some(TILT_OMEGA), TILT_ZETA, 1.0 / 60.0);
      lowest = lowest.min(spring.value);
    }
    assert!(lowest < -0.05, "it overshoots: {lowest}");
    assert!(lowest > -0.3, "but only a little: {lowest}");
    assert!(
      spring.rests_at(0.0, REST_SHARE, REST_SHARE * 10.0),
      "{spring:?}"
    );
  }

  #[test]
  fn no_spring_time_jumps() {
    assert_eq!(omega_for(0), None);
    let mut spring = Spring::at(3.0);
    spring.step(7.0, None, 1.0, 0.0);
    assert_eq!(spring, Spring::at(7.0));
  }

  #[test]
  fn areas_round_scale_and_grow() {
    let window = area(100.0, 100.0, 200.0, 100.0);
    assert_eq!(
      window.scaled_about(0.5, 100.0, 100.0),
      area(100.0, 100.0, 100.0, 50.0)
    );
    assert_eq!(
      window.scaled_about(0.5, 300.0, 200.0),
      area(200.0, 150.0, 100.0, 50.0)
    );
    assert_eq!(window.grown(10.0), area(90.0, 90.0, 220.0, 120.0));
    assert_eq!(
      area(0.4, 0.6, 10.2, 10.0).rect(),
      RenderRect {
        x: 0,
        y: 1,
        width: 11,
        height: 10,
      }
    );
  }

  fn config() -> DragEffectsConfig {
    DragEffectsConfig::default()
  }

  /// Steps `lift` for `ms` milliseconds at 60 Hz.
  fn hold(lift: &mut Lift, pointer: (f64, f64), home: Area, ms: u64) {
    for _ in 0..ms * 60 / 1000 {
      lift.step(&config(), pointer, home, 1.0 / 60.0);
    }
  }

  #[test]
  fn a_lifted_tile_eases_in_follows_the_pointer_and_shrinks_about_it() {
    let home = area(0.0, 0.0, 400.0, 300.0);
    let grab = (100.0, 100.0);
    let mut lift = Lift::new(WindowId(1), grab, true);
    let first = lift.look(&config(), grab, home);
    assert_eq!(first.area, home, "no jump at the start");
    assert_eq!(first.shadow, 0.0);
    hold(&mut lift, grab, home, LIFT_MS);
    let lifted = lift.look(&config(), grab, home);
    // Nearly all of the way after 150 ms, scaled about the pointer.
    let scale = lifted.area.width / home.width;
    assert!((scale - 0.92).abs() < 0.002, "{lifted:?}");
    assert!((lifted.area.x - (100.0 - 100.0 * scale)).abs() < 1e-6);
    assert!(lifted.shadow > SHADOW_ALPHA * 0.98);
    // The pointer moves the tile with it, the grab point under it.
    let pointer = (300.0, 150.0);
    let moved = lift.look(&config(), pointer, home);
    let grabbed_x = (pointer.0 - moved.area.x) / moved.area.width;
    assert!((grabbed_x - 0.25).abs() < 1e-9, "{moved:?}");
  }

  #[test]
  fn a_floating_window_is_scaled_where_the_compositor_put_it() {
    let home = area(200.0, 100.0, 400.0, 300.0);
    let mut lift = Lift::new(WindowId(1), (300.0, 200.0), false);
    hold(&mut lift, (300.0, 200.0), home, 1000);
    // The compositor moved it by 50 with the pointer.
    let moved = home.moved(50.0, 0.0);
    let look = lift.look(&config(), (350.0, 200.0), moved);
    let expected = moved.scaled_about(0.92, 350.0, 200.0);
    assert!((look.area.x - expected.x).abs() < 0.5, "{look:?}");
    assert!((look.area.width - expected.width).abs() < 0.5, "{look:?}");
  }

  #[test]
  fn the_tilt_follows_the_drag_speed_and_springs_flat_when_it_stops() {
    let home = area(0.0, 0.0, 400.0, 300.0);
    let mut lift = Lift::new(WindowId(1), (100.0, 100.0), true);
    hold(&mut lift, (100.0, 100.0), home, 300);
    // 900 pixels a second to the right.
    let mut pointer = (100.0, 100.0);
    for _ in 0..30 {
      pointer.0 += 15.0;
      lift.step(&config(), pointer, home, 1.0 / 60.0);
    }
    let moving = lift.look(&config(), pointer, home);
    assert!(moving.tilt_y > 1.5_f64.to_radians(), "{moving:?}");
    assert!(moving.tilt_y <= 4.0_f64.to_radians());
    assert!(moving.tilt_x.abs() < 1e-6);
    assert!(!lift.rests(pointer, home));
    // Leftwards tilts the other way.
    let mut back = lift;
    for _ in 0..40 {
      pointer.0 -= 15.0;
      back.step(&config(), pointer, home, 1.0 / 60.0);
    }
    assert!(back.look(&config(), pointer, home).tilt_y < 0.0);
    // Stopped, it settles flat and asks for no more frames.
    hold(&mut back, pointer, home, 1500);
    let still = back.look(&config(), pointer, home);
    assert!(still.tilt_y.abs() < 1e-3, "{still:?}");
    assert!(back.rests(pointer, home));
    // Without a tilt it never tilts.
    let flat = DragEffectsConfig {
      tilt: 0.0,
      ..config()
    };
    let mut lift = Lift::new(WindowId(1), (0.0, 0.0), true);
    lift.step(&flat, (0.0, 0.0), home, 0.1);
    lift.step(&flat, (200.0, 50.0), home, 0.05);
    let look = lift.look(&flat, (200.0, 50.0), home);
    assert_eq!((look.tilt_x, look.tilt_y), (0.0, 0.0));
  }

  #[test]
  fn a_release_flies_home_and_settles_flat_in_the_spring_time() {
    let home = area(0.0, 0.0, 400.0, 300.0);
    let target = area(400.0, 0.0, 400.0, 600.0);
    let mut lift = Lift::new(WindowId(1), (100.0, 100.0), true);
    hold(&mut lift, (100.0, 100.0), home, 300);
    let pointer = (600.0, 300.0);
    hold(&mut lift, pointer, home, 100);
    let drawn = lift.look(&config(), pointer, home).area;
    lift.release(drawn);
    assert!(!lift.held());
    // No jump on release.
    assert_eq!(lift.look(&config(), pointer, target).area, drawn);
    hold(&mut lift, pointer, target, 100);
    let halfway = lift.look(&config(), pointer, target);
    assert!(halfway.area != drawn && halfway.area != target);
    hold(&mut lift, pointer, target, 150);
    let landed = lift.look(&config(), pointer, target);
    let error = (landed.area.x - target.x)
      .abs()
      .max((landed.area.height - target.height).abs());
    assert!(error < 2.0, "{landed:?}");
    assert!(landed.shadow < SHADOW_ALPHA * 0.05);
    hold(&mut lift, pointer, target, 300);
    assert!(lift.rests(pointer, target));
  }

  #[test]
  fn the_outline_appears_in_place_glides_and_fades_out() {
    let omega = omega_for(200);
    let mut glide = Glide::default();
    assert!(glide.rests() && glide.shown().is_none());
    let first = area(0.0, 0.0, 200.0, 400.0);
    glide.step(Some(first), omega, 0.0);
    let (shown, alpha) = glide.shown().unwrap_or((first, 0.0));
    assert_eq!(shown, first);
    assert!(alpha < 0.01);
    for _ in 0..30 {
      glide.step(Some(first), omega, 1.0 / 60.0);
    }
    assert!(glide.rests());
    // A new candidate: it glides, not jumps.
    let second = area(200.0, 0.0, 200.0, 400.0);
    glide.step(Some(second), omega, 1.0 / 60.0);
    let (one, _) = glide.shown().unwrap();
    glide.step(Some(second), omega, 1.0 / 60.0);
    let (two, _) = glide.shown().unwrap();
    assert!(one.x > first.x && one.x < two.x && two.x < second.x);
    assert!(two.x - one.x < 40.0, "{one:?} {two:?}");
    assert!(!glide.rests());
    for _ in 0..30 {
      glide.step(None, omega, 1.0 / 60.0);
    }
    assert!(glide.shown().is_none() && glide.rests());
  }

  #[test]
  fn tiles_make_room_and_slide_home_after_the_drag() {
    let config = config();
    let mut effects = DragEffects::default();
    let start = Instant::now();
    let place = area(400.0, 0.0, 400.0, 600.0);
    let goal = area(400.0, 300.0, 400.0, 300.0);
    let goals = |goal| Goals {
      pointer: (0.0, 0.0),
      room: HashMap::from([(WindowId(2), (place, goal))]),
      ..Goals::default()
    };
    assert!(!effects.advance(&config, start, &goals(place)));
    assert!(effects.room.is_empty(), "nothing to make room for");
    let mut now = start;
    assert!(effects.advance(&config, now, &goals(goal)));
    for _ in 0..30 {
      now += Duration::from_millis(16);
      effects.advance(&config, now, &goals(goal));
    }
    let made = effects.room[&WindowId(2)].area();
    assert!((made.y - 300.0).abs() < 1.0, "{made:?}");
    // The candidate gone, it slides back and is forgotten.
    for _ in 0..30 {
      now += Duration::from_millis(16);
      effects.advance(&config, now, &goals(place));
    }
    assert!(effects.room.is_empty());
    assert!(!effects.advance(&config, now, &goals(place)));
  }

  #[test]
  fn the_effects_rest_once_the_lift_is_held_still_and_end_after_landing() {
    let config = config();
    let mut effects = DragEffects::default();
    let home = area(0.0, 0.0, 400.0, 300.0);
    effects.lift = Some(Lift::new(WindowId(1), (10.0, 10.0), true));
    let goals = Goals {
      pointer: (10.0, 10.0),
      home: Some(home),
      ..Goals::default()
    };
    let mut now = Instant::now();
    let mut frames = 0;
    while effects.advance(&config, now, &goals) {
      now += Duration::from_millis(16);
      frames += 1;
      assert!(frames < 100, "the lift never rests");
    }
    // Held still and lifted: no more frames, and still lifted.
    assert!(frames >= 9, "{frames} frames");
    assert!(effects.lift.is_some() && effects.active());
    let drawn = effects.lift.unwrap().look(&config, (10.0, 10.0), home).area;
    effects.lift.as_mut().unwrap().release(drawn);
    frames = 0;
    while effects.advance(&config, now, &goals) {
      now += Duration::from_millis(16);
      frames += 1;
      assert!(frames < 100, "the flight never lands");
    }
    assert!(effects.lift.is_none() && !effects.active());
    // A window that went away ends its lift.
    effects.lift = Some(Lift::new(WindowId(1), (10.0, 10.0), true));
    effects.advance(&config, now, &Goals::default());
    assert!(effects.lift.is_none());
  }

  #[test]
  fn the_masks_are_rounded_antialiased_and_soft() {
    let alpha = |(side, bytes): &(u32, Vec<u8>), x: u32, y: u32| {
      bytes[((y * side + x) * 4 + 3) as usize]
    };
    let fill = fill_mask(OUTLINE_RADIUS);
    assert_eq!(fill.0, 2 * OUTLINE_RADIUS + 1);
    let middle = OUTLINE_RADIUS;
    assert_eq!(alpha(&fill, middle, middle), 255);
    assert_eq!(alpha(&fill, 0, 0), 0, "the corner is cut");
    assert_eq!(alpha(&fill, middle, 0), 255, "the edge is straight");
    let ring = ring_mask(OUTLINE_RADIUS, 3);
    assert_eq!(alpha(&ring, middle, middle), 0, "the ring is hollow");
    assert_eq!(alpha(&ring, middle, 1), 255);
    assert_eq!(alpha(&ring, middle, 4), 0);
    // Some texel on the corner's arc is partly covered.
    let partial = (0..middle).any(|x| {
      let value = alpha(&ring, x, x);
      value > 0 && value < 255
    });
    assert!(partial, "antialiased");
    let corner = 40;
    let shadow = shadow_mask(corner);
    assert_eq!(alpha(&shadow, corner, corner), 255);
    assert_eq!(alpha(&shadow, corner, 0), 0);
    let falloff = (0..=corner)
      .map(|y| alpha(&shadow, corner, y))
      .collect::<Vec<_>>();
    assert!(
      falloff.windows(2).all(|pair| pair[0] <= pair[1]),
      "{falloff:?}"
    );
    // Premultiplied: a half-covered texel samples as half white.
    let bytes = mask_bytes(&[0.5]);
    assert_eq!(bytes[3], 128);
    assert!(
      (shingle_render::color::srgb_to_linear(f64::from(bytes[0]) / 255.0)
        - 0.5)
        .abs()
        < 0.01
    );
  }

  #[test]
  fn shadow_and_outline_areas() {
    let shadow = shadow_area(area(100.0, 100.0, 200.0, 100.0), 20);
    assert_eq!(shadow, area(80.0, 86.0, 240.0, 140.0));
    let outline = outline_area(RenderRect {
      x: 0,
      y: 0,
      width: 400,
      height: 300,
    });
    assert_eq!(outline, area(6.0, 6.0, 388.0, 288.0));
    // A small target keeps most of itself.
    let small = outline_area(RenderRect {
      x: 0,
      y: 0,
      width: 16,
      height: 40,
    });
    assert_eq!(small.width, 8.0);
  }

  #[test]
  fn the_tilt_projection_is_flat_without_a_tilt() {
    let rect = RenderRect {
      x: 0,
      y: 0,
      width: 400,
      height: 300,
    };
    let flat = LiftedLook {
      area: Area::of(rect),
      tilt_x: 0.0,
      tilt_y: 0.0,
      shadow: 0.0,
    };
    assert!(tilt_projection(rect, &flat).is_none());
    let tilted = LiftedLook {
      tilt_y: 4.0_f64.to_radians(),
      ..flat
    };
    let projection = tilt_projection(rect, &tilted).unwrap();
    // The right edge turns away from the eye and is drawn shorter.
    let (top_left, _) = projection.apply(0.0, 0.0).unwrap();
    let (bottom_left, _) = projection.apply(0.0, 300.0).unwrap();
    let (top_right, _) = projection.apply(400.0, 0.0).unwrap();
    let (bottom_right, _) = projection.apply(400.0, 300.0).unwrap();
    assert!(bottom_right[1] - top_right[1] < bottom_left[1] - top_left[1]);
  }
}
