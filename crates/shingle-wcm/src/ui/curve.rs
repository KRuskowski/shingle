//! Easing curves drawn small beside their duration, and the square that
//! moves along them when clicked (docs/design/wcm.md, "Editors").
//!
//! Gloomy draws boxes and text but no lines, so a curve is one thin box
//! a column, spanning from the curve's height there to the next
//! column's: steep parts stay joined.

use std::time::{Duration, Instant};

use gloomy_core::{BoxStyle, Widget};
use shingle_config::Easing;

use super::{Ctx, kit::Boxed};
use crate::theme;

/// The plot's size.
pub const PLOT: (f32, f32) = (76.0, 40.0);
/// The side of the moving square.
const SQUARE: f32 = 12.0;
/// How long the square stays at the end before it goes back.
pub const LINGER: Duration = Duration::from_millis(600);

/// A preview running: the duration `key` animates the square since
/// `started`.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
  /// The duration's key.
  pub key: String,
  /// When the click started it.
  pub started: Instant,
  /// Its length.
  pub length: Duration,
}

impl Preview {
  /// Linear progress at `now`, 0 to 1.
  pub fn progress(&self, now: Instant) -> f64 {
    if self.length.is_zero() {
      return 1.0;
    }
    let elapsed = now.saturating_duration_since(self.started);
    (elapsed.as_secs_f64() / self.length.as_secs_f64()).clamp(0.0, 1.0)
  }

  /// Whether it still shows at `now`.
  pub fn running(&self, now: Instant) -> bool {
    now.saturating_duration_since(self.started) < self.length + LINGER
  }
}

/// The curve `easing` names, or circle, wf-config's default.
pub fn parse(easing: &str) -> Easing {
  Easing::try_from(easing.to_owned()).unwrap_or_default()
}

/// The range of the eased values over 0 to 1, with 0 and 1 included:
/// elastic and Bézier curves overshoot.
pub fn range(easing: Easing) -> (f64, f64) {
  (0..=64)
    .map(|step| easing.apply(f64::from(step) / 64.0))
    .filter(|value| value.is_finite())
    .fold((0.0, 1.0), |(low, high), value| {
      (low.min(value), high.max(value))
    })
}

/// The column spans of `easing` plotted `width` by `height`: for each
/// column its top and bottom, in pixels from the top.
pub fn spans(easing: Easing, width: f32, height: f32) -> Vec<(f32, f32)> {
  let (low, high) = range(easing);
  let columns = width.max(2.0) as usize;
  let y = |column: usize| {
    let x = column as f64 / (columns - 1) as f64;
    let value = easing.apply(x);
    let value = if value.is_finite() { value } else { 0.0 };
    let fraction = (value - low) / (high - low).max(f64::EPSILON);
    height - 1.0 - fraction as f32 * (height - 2.0)
  };
  (0..columns)
    .map(|column| {
      let here = y(column);
      let next = y((column + 1).min(columns - 1));
      (here.min(next), here.max(next))
    })
    .collect()
}

/// The plot of `easing`, with a dot at progress `at` while a preview
/// runs.
pub fn plot(easing: Easing, at: Option<f64>) -> Widget {
  let (width, height) = PLOT;
  let (low, high) = range(easing);
  let level = |value: f64| {
    let fraction = (value - low) / (high - low).max(f64::EPSILON);
    height - 1.0 - fraction as f32 * (height - 2.0)
  };
  let mut free = Boxed::free().width(width).height(height);
  // Where the animation starts and ends.
  for value in [0.0, 1.0] {
    free = free.child(
      Boxed::row()
        .at(0.0, level(value).round(), width, 1.0)
        .style(BoxStyle::fill(theme::white(0.1)))
        .build(),
    );
  }
  for (column, (top, bottom)) in
    spans(easing, width, height).into_iter().enumerate()
  {
    let line = (bottom - top).max(1.5);
    free = free.child(
      Boxed::row()
        .at(column as f32, top, 1.5, line)
        .style(BoxStyle::fill(theme::white(0.85)))
        .build(),
    );
  }
  if let Some(at) = at {
    let x = at as f32 * (width - 1.0);
    let y = level(easing.apply(at));
    free = free.child(
      Boxed::row()
        .at(x - 3.0, y - 3.0, 6.0, 6.0)
        .style(BoxStyle::fill(theme::text()).with_radius(3.0))
        .build(),
    );
  }
  free.build()
}

/// The curve and the track its square moves along, `width` wide, a
/// target `preview:KEY`.
pub fn preview(
  ctx: &Ctx,
  key: &str,
  easing: Easing,
  length_ms: f64,
  width: f32,
) -> Widget {
  let action = format!("preview:{key}");
  let now = Instant::now();
  let running = ctx
    .app
    .preview
    .as_ref()
    .filter(|preview| preview.key == key && preview.running(now));
  let progress = running.map(|preview| preview.progress(now));
  let (plot_width, height) = PLOT;
  // Margins, the plot, a gap, the track and the play icon.
  let track_width =
    (width - plot_width - 10.0 - 14.0 - 12.0 - 14.0 - 10.0).max(SQUARE * 4.0);
  // The square may overshoot with the curve; the track leaves it room.
  let room = SQUARE;
  let travel = track_width - SQUARE - 2.0 * room;
  let eased = progress.map_or(0.0, |progress| easing.apply(progress));
  let x = room + eased.clamp(-1.0, 2.0) as f32 * travel;
  let x = x.clamp(0.0, track_width - SQUARE);
  let hovered = ctx.hovered(&action);
  let outline = if hovered || running.is_some() {
    theme::outline_hover()
  } else {
    theme::outline()
  };
  let rail_y = (height / 2.0).round();
  let track = Boxed::free()
    .width(track_width)
    .height(height)
    .child(
      Boxed::row()
        .at(room, rail_y, travel + SQUARE, 1.0)
        .style(BoxStyle::fill(theme::white(0.16)))
        .build(),
    )
    .child(
      Boxed::row()
        .at(x, rail_y - SQUARE / 2.0 + 0.5, SQUARE, SQUARE)
        .style(BoxStyle::fill(theme::white(0.9)).with_radius(2.0))
        .build(),
    )
    .build();
  let play = if length_ms <= 0.0 {
    theme::faint()
  } else if hovered {
    theme::text()
  } else {
    theme::dim()
  };
  Boxed::row()
    .hit(&action)
    .width(width)
    .height(height + 8.0)
    .style(super::kit::outlined(outline, None))
    .child(Boxed::row().width(10.0).height(1.0).build())
    .child(plot(easing, progress))
    .child(Boxed::row().width(14.0).height(1.0).build())
    .child(track)
    .child(Boxed::row().width(12.0).height(1.0).build())
    .child(super::kit::icon("play", 14, play))
    .child(Boxed::row().width(10.0).height(1.0).build())
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn curves_span_their_overshoot_and_stay_joined() {
    assert_eq!(range(Easing::Linear), (0.0, 1.0));
    let (_, high) = range(Easing::EaseOutElastic);
    assert!(high > 1.0, "elastic overshoots: {high}");
    let spans = spans(Easing::Linear, 40.0, 20.0);
    assert_eq!(spans.len(), 40);
    // Linear rises from the bottom to the top.
    assert!(spans[0].1 > 18.0 && spans[39].0 < 2.0);
    // Each column reaches the next one's height.
    for pair in spans.windows(2) {
      assert!(pair[0].0 <= pair[1].1 + 1e-3);
    }
    assert_eq!(parse("sigmoid"), Easing::Sigmoid);
    assert_eq!(parse("nonsense"), Easing::Circle);
  }

  #[test]
  fn a_preview_runs_its_length_and_lingers() {
    let started = Instant::now();
    let preview = Preview {
      key: "k".into(),
      started,
      length: Duration::from_millis(400),
    };
    assert_eq!(preview.progress(started), 0.0);
    let half = started + Duration::from_millis(200);
    assert!((preview.progress(half) - 0.5).abs() < 1e-9);
    assert_eq!(preview.progress(started + Duration::from_secs(5)), 1.0);
    assert!(preview.running(started + Duration::from_millis(900)));
    assert!(!preview.running(started + Duration::from_millis(1100)));
    let instant = Preview {
      length: Duration::ZERO,
      ..preview
    };
    assert_eq!(instant.progress(started), 1.0);
  }
}
