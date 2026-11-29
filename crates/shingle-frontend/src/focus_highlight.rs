//! The focus highlight, a Shingle extra: a slim outline just inside the
//! focused window's edge, faint at rest and briefly brighter when focus
//! moves by keyboard (docs/design/wayfire-gaps.md, focus across outputs as
//! built).
//!
//! The outline is four solid tiles drawn right above the window's surface,
//! so whatever is stacked above the window, a fullscreen window or a
//! panel, covers it as it covers the window, and it never reaches past
//! the window onto a neighbour or another output. It is placed where the
//! scene draws the window, so it follows animations, Scale and the
//! workspace walls. At rest it adds nothing to redraw: only a pulse asks
//! for frames, until it has eased back to rest.

use std::time::{Duration, Instant};

use shingle_config::FocusHighlightConfig;
use shingle_core::WindowId;
use shingle_render::{RenderRect, RenderTile, srgb_fill};

/// A pulse of the outline of `window`, which began at `started`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Pulse {
  /// The window focused by keyboard.
  pub(crate) window: WindowId,
  /// When focus moved to it.
  pub(crate) started: Instant,
}

/// How long a pulse of `config` lasts.
fn duration(config: &FocusHighlightConfig) -> Duration {
  Duration::from_millis(config.pulse_ms)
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
  let t = (elapsed.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0);
  let eased = t * t * (3.0 - 2.0 * t);
  config.pulse_alpha + (rest - config.pulse_alpha) * eased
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
    let config = FocusHighlightConfig::default();
    let now = Instant::now();
    assert_eq!(alpha(&config, None, WindowId(1), now), 0.25);
    assert!(!pulsing(&config, None, now));
  }

  #[test]
  fn a_pulse_starts_bright_and_eases_back_to_rest() {
    let config = FocusHighlightConfig::default();
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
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
    let config = FocusHighlightConfig::default();
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
    };
    assert_eq!(alpha(&config, Some(&pulse), WindowId(2), started), 0.25);
  }

  #[test]
  fn a_zero_length_pulse_stays_at_rest() {
    let config = FocusHighlightConfig {
      pulse_ms: 0,
      ..FocusHighlightConfig::default()
    };
    let started = Instant::now();
    let pulse = Pulse {
      window: WindowId(1),
      started,
    };
    assert_eq!(alpha(&config, Some(&pulse), WindowId(1), started), 0.25);
    assert!(!pulsing(&config, Some(&pulse), started));
  }

  #[test]
  fn the_tiles_are_premultiplied_white_faded_with_the_window() {
    let config = FocusHighlightConfig::default();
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
