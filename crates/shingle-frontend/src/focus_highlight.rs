//! The focus highlight, a Shingle extra (docs/design/wayfire-gaps.md,
//! focus across outputs as built, and the pop as built).
//!
//! By default (`pop`) nothing marks the focused window at rest. When focus
//! moves by keyboard, the newly focused window pops a little towards the
//! viewer through the same perspective [`Projection`] Expo's float uses,
//! swings in from a small tilt on the side it was entered from, and a soft
//! glow of feathered rings shows around its edge; each follows its own
//! smooth bump, zero with zero slope at the start and the end, so the
//! window leaves and returns to flat without a jump.
//!
//! The `outline` style draws four solid tiles right above the window's
//! surface, so whatever is stacked above the window, a fullscreen window or a
//! panel, covers it as it covers the window, and it never reaches past
//! the window onto a neighbour or another output. It is placed where the
//! scene draws the window, so it follows animations, Scale and the
//! workspace walls. At rest it adds nothing to redraw: only a pulse asks
//! for frames, until it has eased back to rest.

use std::time::{Duration, Instant};

use shingle_config::{FocusHighlightConfig, FocusHighlightStyle};
use shingle_core::{Direction, WindowId};
use shingle_render::{Projection, RenderRect, RenderTile, srgb_fill};

use crate::expo_float::{self, Pose};

/// The glow's opacity next to the window's edge at the height of the pop,
/// before the colour's own alpha.
pub(crate) const GLOW_ALPHA: f64 = 0.4;
/// Where in the pop each part peaks, as a fraction of its length: the
/// tilt first, so that the window seems to swing in, then the glow, then
/// the growth.
const TILT_PEAK: f64 = 0.12;
const GLOW_PEAK: f64 = 0.2;
const SCALE_PEAK: f64 = 0.3;

/// A pulse or pop of `window`, which began at `started`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Pulse {
  /// The window focused by keyboard.
  pub(crate) window: WindowId,
  /// When focus moved to it.
  pub(crate) started: Instant,
  /// The direction of the binding that moved the focus, if it had one:
  /// the window swings in from the side opposite it.
  pub(crate) direction: Option<Direction>,
}

/// How long a pulse of `config` lasts: the pop's `duration`, or the
/// outline's `pulse_ms`.
fn duration(config: &FocusHighlightConfig) -> Duration {
  Duration::from_millis(match config.style {
    FocusHighlightStyle::Pop => config.duration,
    FocusHighlightStyle::Outline => config.pulse_ms,
  })
}

/// Smoothstep, 0 at 0 and 1 at 1 with zero slope at both.
fn smoothstep(t: f64) -> f64 {
  let t = t.clamp(0.0, 1.0);
  t * t * (3.0 - 2.0 * t)
}

/// A bump over `t` in 0 to 1 that rises to 1 at `peak` and falls back,
/// each half a smoothstep, so it starts and ends at 0 with zero slope.
fn bump(t: f64, peak: f64) -> f64 {
  if t <= 0.0 || t >= 1.0 {
    0.0
  } else if t < peak {
    smoothstep(t / peak)
  } else {
    1.0 - smoothstep((t - peak) / (1.0 - peak))
  }
}

/// The state of a window's pop at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Pop {
  /// How much larger the window is drawn, as a fraction of its size.
  pub(crate) scale: f64,
  /// Its tilt about the horizontal and the vertical axis, in radians, as
  /// [`Pose`] has them.
  pub(crate) tilt_x: f64,
  /// See `tilt_x`.
  pub(crate) tilt_y: f64,
  /// The glow's strength, 0 to 1.
  pub(crate) glow: f64,
}

/// `window`'s pop at `now`, while `pulse` is its own, the style is `pop`
/// and the pop has not ended.
pub(crate) fn pop(
  config: &FocusHighlightConfig,
  pulse: Option<&Pulse>,
  window: WindowId,
  now: Instant,
) -> Option<Pop> {
  if config.style != FocusHighlightStyle::Pop {
    return None;
  }
  let pulse = pulse.filter(|pulse| pulse.window == window)?;
  let length = duration(config);
  let elapsed = now.saturating_duration_since(pulse.started);
  if length.is_zero() || elapsed >= length {
    return None;
  }
  let t = elapsed.as_secs_f64() / length.as_secs_f64();
  let swing = config.pop_tilt.to_radians() * bump(t, TILT_PEAK);
  // The edge the focus came in through starts turned away from the eye.
  let (tilt_x, tilt_y) = match pulse.direction {
    Some(Direction::Right) => (0.0, -swing),
    Some(Direction::Left) => (0.0, swing),
    Some(Direction::Up) => (swing, 0.0),
    Some(Direction::Down) => (-swing, 0.0),
    None => (0.0, 0.0),
  };
  Some(Pop {
    scale: config.pop_scale * bump(t, SCALE_PEAK),
    tilt_x,
    tilt_y,
    glow: bump(t, GLOW_PEAK),
  })
}

/// The transform that draws a window at `rect` in `pop`, about its
/// centre: Expo float's perspective with the window moved towards the eye
/// until it is `1 + scale` times its size, and tilted. `None` when flat.
pub(crate) fn projection(rect: RenderRect, pop: Pop) -> Option<Projection> {
  // Expo float's eye distance, its depth units half the larger side.
  let eye = 1.0 / (std::f64::consts::FRAC_PI_4 / 2.0).tan();
  let half = f64::from(rect.width.max(rect.height)) / 2.0;
  let depth = half * eye * (1.0 - 1.0 / (1.0 + pop.scale));
  expo_float::projection(
    rect,
    Pose {
      tilt_x: pop.tilt_x,
      tilt_y: pop.tilt_y,
      depth,
    },
  )
}

/// The glow around `rect`: `config.glow` rings one pixel wide just
/// outside it, each fainter than the one inside by a quadratic falloff,
/// at `strength` of [`GLOW_ALPHA`] times the colour's alpha and `fade`,
/// the window tile's own alpha. Drawn below the window.
pub(crate) fn glow_tiles(
  config: &FocusHighlightConfig,
  rect: RenderRect,
  strength: f64,
  fade: f32,
) -> Vec<RenderTile<'static>> {
  let rings = config.glow;
  let peak = config.color[3]
    * GLOW_ALPHA
    * strength.clamp(0.0, 1.0)
    * f64::from(fade.clamp(0.0, 1.0));
  if rings == 0 || peak <= 0.0 {
    return Vec::new();
  }
  (0..rings)
    .flat_map(|ring| {
      let falloff = 1.0 - f64::from(ring) / f64::from(rings);
      let mut color = config.color;
      color[3] = peak * falloff * falloff;
      let fill = srgb_fill(color);
      let grow = ring + 1;
      let grown = RenderRect {
        x: rect.x.saturating_sub(grow as i32),
        y: rect.y.saturating_sub(grow as i32),
        width: rect.width + 2 * grow,
        height: rect.height + 2 * grow,
      };
      outline(grown, 1)
        .into_iter()
        .map(move |strip| RenderTile::solid(strip, fill))
    })
    .collect()
}

/// Whether `pulse` still changes the outline at `now`, so that another
/// frame is needed.
pub(crate) fn pulsing(
  config: &FocusHighlightConfig,
  pulse: Option<&Pulse>,
  now: Instant,
) -> bool {
  pulse.is_some_and(|pulse| {
    now.saturating_duration_since(pulse.started) < duration(config)
  })
}

/// The opacity of `window`'s outline at `now`: `pulse_alpha` when its
/// pulse begins, easing back to `rest_alpha` with zero slope at both ends
/// (smoothstep), and `rest_alpha` without a pulse of its own.
pub(crate) fn alpha(
  config: &FocusHighlightConfig,
  pulse: Option<&Pulse>,
  window: WindowId,
  now: Instant,
) -> f64 {
  let rest = config.rest_alpha;
  let Some(pulse) = pulse.filter(|pulse| pulse.window == window) else {
    return rest;
  };
  let length = duration(config);
  if length.is_zero() {
    return rest;
  }
  let elapsed = now.saturating_duration_since(pulse.started);
  let t = elapsed.as_secs_f64() / length.as_secs_f64();
  config.pulse_alpha + (rest - config.pulse_alpha) * smoothstep(t)
}

/// The four strips of an outline `width` pixels wide just inside `rect`:
/// top and bottom the full width, left and right between them. A
/// rectangle too small for two strips is filled whole.
pub(crate) fn outline(rect: RenderRect, width: u32) -> Vec<RenderRect> {
  if rect.width == 0 || rect.height == 0 || width == 0 {
    return Vec::new();
  }
  if rect.width <= 2 * width || rect.height <= 2 * width {
    return vec![rect];
  }
  let side_height = rect.height - 2 * width;
  let inner_y = rect.y.saturating_add(width as i32);
  vec![
    RenderRect {
      height: width,
      ..rect
    },
    RenderRect {
      y: rect.y.saturating_add((rect.height - width) as i32),
      height: width,
      ..rect
    },
    RenderRect {
      y: inner_y,
      width,
      height: side_height,
      ..rect
    },
    RenderRect {
      x: rect.x.saturating_add((rect.width - width) as i32),
      y: inner_y,
      width,
      height: side_height,
    },
  ]
}

/// The tiles of an outline around `rect` at opacity `alpha`, which
/// multiplies the colour's own; `fade` is the window tile's own alpha, so
/// the outline fades as the window does. Nothing at zero opacity.
pub(crate) fn tiles(
  config: &FocusHighlightConfig,
  rect: RenderRect,
  alpha: f64,
  fade: f32,
) -> Vec<RenderTile<'static>> {
  let mut color = config.color;
  color[3] *= alpha * f64::from(fade.clamp(0.0, 1.0));
  if color[3] <= 0.0 {
    return Vec::new();
  }
  let fill = srgb_fill(color);
  outline(rect, config.width)
    .into_iter()
    .map(|strip| RenderTile::solid(strip, fill))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rect(x: i32, y: i32, width: u32, height: u32) -> RenderRect {
    RenderRect {
      x,
      y,
      width,
      height,
    }
  }

  /// The outline style with a faint outline at rest.
  fn outline_config() -> FocusHighlightConfig {
    FocusHighlightConfig {
      style: FocusHighlightStyle::Outline,
      rest_alpha: 0.25,
      ..FocusHighlightConfig::default()
    }
  }

  fn pulse(direction: Option<Direction>, started: Instant) -> Pulse {
    Pulse {
      window: WindowId(1),
      started,
      direction,
    }
  }

  fn at(config: &FocusHighlightConfig, pulse: &Pulse, ms: u64) -> Option<Pop> {
    pop(
      config,
      Some(pulse),
      WindowId(1),
      pulse.started + Duration::from_millis(ms),
    )
  }

  #[test]
  fn the_bump_starts_and_ends_flat_and_peaks_where_asked() {
    assert_eq!(bump(0.0, 0.3), 0.0);
    assert_eq!(bump(1.0, 0.3), 0.0);
    assert_eq!(bump(0.3, 0.3), 1.0);
    assert!(bump(0.01, 0.3) < 0.01, "slow at the start");
    assert!(bump(0.99, 0.3) < 0.001, "slow at the end");
    assert!(bump(0.2, 0.3) < bump(0.29, 0.3));
    assert!(bump(0.5, 0.3) > bump(0.8, 0.3));
  }

  #[test]
  fn nothing_pops_at_rest_after_the_pop_or_in_the_outline_style() {
    let config = FocusHighlightConfig::default();
    let now = Instant::now();
    assert_eq!(pop(&config, None, WindowId(1), now), None);
    let started = pulse(Some(Direction::Right), now);
    assert!(at(&config, &started, 100).is_some());
    assert_eq!(at(&config, &started, 520), None);
    assert_eq!(pop(&config, Some(&started), WindowId(2), now), None);
    assert_eq!(at(&outline_config(), &started, 100), None);
    // Nothing at rest in either style by default.
    assert_eq!(config.rest_alpha, 0.0);
    let outline = FocusHighlightConfig {
      style: FocusHighlightStyle::Outline,
      ..config
    };
    assert!(
      tiles(&outline, rect(0, 0, 100, 100), outline.rest_alpha, 1.0).is_empty()
    );
  }

  #[test]
  fn the_pop_grows_tilts_and_glows_then_settles_flat() {
    let config = FocusHighlightConfig::default();
    let started = pulse(Some(Direction::Right), Instant::now());
    let first = at(&config, &started, 0).unwrap();
    assert_eq!(first, Pop::default(), "no jump at the start");
    // The tilt peaks first, then the glow, then the growth.
    let tilt = at(&config, &started, 62).unwrap();
    assert!(
      (tilt.tilt_y + 1.5_f64.to_radians()).abs() < 1e-3,
      "{tilt:?}"
    );
    assert_eq!(tilt.tilt_x, 0.0);
    let grown = at(&config, &started, 156).unwrap();
    assert!((grown.scale - 0.015).abs() < 1e-4, "{grown:?}");
    assert!(grown.glow > 0.5);
    let late = at(&config, &started, 515).unwrap();
    assert!(late.scale < 1e-4 && late.glow < 1e-3 && late.tilt_y.abs() < 1e-4);
  }

  #[test]
  fn the_window_swings_in_from_the_side_it_was_entered_from() {
    let config = FocusHighlightConfig::default();
    let now = Instant::now();
    let tilt = |direction| {
      let pop = at(&config, &pulse(direction, now), 62).unwrap();
      let sign = |value: f64| {
        if value == 0.0 { 0.0 } else { value.signum() }
      };
      (sign(pop.tilt_x), sign(pop.tilt_y))
    };
    // Entered through the left edge, which starts turned away.
    assert_eq!(tilt(Some(Direction::Right)), (0.0, -1.0));
    assert_eq!(tilt(Some(Direction::Left)), (0.0, 1.0));
    assert_eq!(tilt(Some(Direction::Up)), (1.0, 0.0));
    assert_eq!(tilt(Some(Direction::Down)), (-1.0, 0.0));
    let flat = at(&config, &pulse(None, now), 62).unwrap();
    assert_eq!((flat.tilt_x, flat.tilt_y), (0.0, 0.0));
  }

  #[test]
  fn the_projection_scales_about_the_centre_by_the_pop() {
    let window = rect(100, 200, 400, 300);
    assert!(projection(window, Pop::default()).is_none());
    let pop = Pop {
      scale: 0.015,
      ..Pop::default()
    };
    let projection = projection(window, pop).unwrap();
    let (left, _) = projection.apply(100.0, 350.0).unwrap();
    let (right, _) = projection.apply(500.0, 350.0).unwrap();
    let (top, _) = projection.apply(300.0, 200.0).unwrap();
    let (bottom, _) = projection.apply(300.0, 500.0).unwrap();
    assert!(((right[0] - left[0]) / 400.0 - 1.015).abs() < 1e-3);
    assert!(((bottom[1] - top[1]) / 300.0 - 1.015).abs() < 1e-3);
    assert!(((right[0] + left[0]) / 2.0 - 300.0).abs() < 1e-2);
  }

  #[test]
  fn the_glow_is_feathered_rings_outside_the_window() {
    let config = FocusHighlightConfig::default();
    let window = rect(100, 100, 200, 100);
    let glow = glow_tiles(&config, window, 1.0, 1.0);
    assert_eq!(glow.len(), 6 * 4);
    // The innermost ring touches the window from outside; the outermost
    // is 6 pixels out and the faintest.
    assert_eq!(glow[0].geometry, rect(99, 99, 202, 1));
    assert_eq!(glow[20].geometry, rect(94, 94, 212, 1));
    assert!((glow[0].color[3] - 0.4).abs() < 1e-6);
    assert!(glow[20].color[3] < glow[4].color[3]);
    assert!(glow[20].color[3] > 0.0);
    assert!(glow_tiles(&config, window, 0.0, 1.0).is_empty());
    let none = FocusHighlightConfig { glow: 0, ..config };
    assert!(glow_tiles(&none, window, 1.0, 1.0).is_empty());
  }

  fn area(rects: &[RenderRect]) -> u32 {
    rects.iter().map(|rect| rect.width * rect.height).sum()
  }

  #[test]
  fn the_outline_lies_just_inside_the_rectangle_without_overlap() {
    let strips = outline(rect(10, 20, 100, 50), 2);
    assert_eq!(
      strips,
      vec![
        rect(10, 20, 100, 2),
        rect(10, 68, 100, 2),
        rect(10, 22, 2, 46),
        rect(108, 22, 2, 46),
      ]
    );
    // The ring's area: the rectangle less its inside.
    assert_eq!(area(&strips), 100 * 50 - 96 * 46);
  }

  #[test]
  fn a_tiny_rectangle_is_filled_and_an_empty_one_draws_nothing() {
    assert_eq!(outline(rect(0, 0, 4, 30), 2), vec![rect(0, 0, 4, 30)]);
    assert!(outline(rect(0, 0, 0, 30), 2).is_empty());
    assert!(outline(rect(0, 0, 30, 30), 0).is_empty());
  }

  #[test]
  fn at_rest_the_outline_has_its_rest_opacity() {
    let config = outline_config();
    let now = Instant::now();
    assert_eq!(alpha(&config, None, WindowId(1), now), 0.25);
    assert!(!pulsing(&config, None, now));
  }

  #[test]
  fn a_pulse_starts_bright_and_eases_back_to_rest() {
    let config = outline_config();
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
      direction: None,
    };
    let at = |ms: u64| {
      alpha(
        &config,
        Some(&pulse),
        WindowId(1),
        started + Duration::from_millis(ms),
      )
    };
    assert!((at(0) - 0.7).abs() < 1e-9);
    assert!((at(200) - 0.475).abs() < 1e-9, "halfway is the middle");
    assert!(at(100) > at(200) && at(200) > at(300));
    // Slow at both ends.
    assert!(at(0) - at(20) < at(190) - at(210));
    assert!(at(380) - at(400) < at(190) - at(210));
    assert_eq!(at(400), 0.25);
    assert_eq!(at(1000), 0.25);
    assert!(pulsing(
      &config,
      Some(&pulse),
      started + Duration::from_millis(399)
    ));
    assert!(!pulsing(
      &config,
      Some(&pulse),
      started + Duration::from_millis(400)
    ));
  }

  #[test]
  fn another_window_keeps_its_rest_opacity_during_a_pulse() {
    let config = outline_config();
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
      direction: None,
    };
    assert_eq!(alpha(&config, Some(&pulse), WindowId(2), started), 0.25);
  }

  #[test]
  fn a_zero_length_pulse_stays_at_rest() {
    let config = FocusHighlightConfig {
      pulse_ms: 0,
      ..outline_config()
    };
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
      direction: None,
    };
    assert_eq!(alpha(&config, Some(&pulse), WindowId(1), started), 0.25);
    assert!(!pulsing(&config, Some(&pulse), started));
  }

  #[test]
  fn the_tiles_are_premultiplied_white_faded_with_the_window() {
    let config = outline_config();
    let drawn = tiles(&config, rect(0, 0, 100, 100), 0.5, 1.0);
    assert_eq!(drawn.len(), 4);
    for tile in &drawn {
      assert!(tile.texture.is_none());
      assert_eq!(tile.color, [0.5, 0.5, 0.5, 0.5]);
    }
    let faded = tiles(&config, rect(0, 0, 100, 100), 0.5, 0.5);
    assert_eq!(faded[0].color, [0.25, 0.25, 0.25, 0.25]);
    assert!(tiles(&config, rect(0, 0, 100, 100), 0.0, 1.0).is_empty());
    assert!(tiles(&config, rect(0, 0, 100, 100), 0.5, 0.0).is_empty());
  }
}
