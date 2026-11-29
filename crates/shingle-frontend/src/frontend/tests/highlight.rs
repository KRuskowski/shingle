//! The focus highlight through the frontend: the outline's tiles around
//! the focused window, its pulse after a keyboard focus change, and no
//! frames asked for once it is at rest (crates/shingle-frontend/src/
//! focus_highlight.rs).

use std::time::Duration;

use super::*;
use crate::focus_highlight::outline;

const KEY_H: u32 = 35;

/// No animations to wait for, and the outline style on, faint at rest.
fn highlighted() -> Fixture {
  let mut fixture = popping();
  fixture.frontend.focus_highlight.style =
    shingle_config::FocusHighlightStyle::Outline;
  fixture.frontend.focus_highlight.rest_alpha = 0.25;
  fixture
}

/// No animations to wait for, and the default pop on.
fn popping() -> Fixture {
  let mut config = ShingleConfig::default();
  config.animate.open_animation = "none".into();
  config.tiling.animation_duration = 0;
  let mut fixture = Fixture::new(config);
  fixture.frontend.focus_highlight.enabled = true;
  fixture
}

/// Whether any tile of the last frame is drawn through a projection.
fn projected(target: &RecordingTarget) -> bool {
  target
    .looks
    .last()
    .expect("a frame")
    .iter()
    .any(|(_, projection)| projection.is_some())
}

/// The untextured tiles of the last frame that lie outside `rect` and
/// touch it, as the glow's innermost ring does.
fn glow_around(target: &RecordingTarget, rect: RenderRect) -> usize {
  let ring = outline(
    RenderRect {
      x: rect.x - 1,
      y: rect.y - 1,
      width: rect.width + 2,
      height: rect.height + 2,
    },
    1,
  );
  target
    .frames
    .last()
    .expect("a frame")
    .iter()
    .filter(|(tile, textured)| !textured && ring.contains(tile))
    .count()
}

#[test]
fn the_pop_shows_only_for_a_moment_after_a_key() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = popping();
  fixture.window("first");
  fixture.window("second");
  render_until_idle(&mut fixture, &mut target);
  let (_, second_rect) = fixture.focused_geometry();
  // At rest nothing marks the focused window.
  assert!(!projected(&target));
  assert_eq!(glow_around(&target, second_rect), 0);
  let rest = target.frames.last().unwrap().len();
  fixture.tap(KEY_H, &[KEY_LEFTMETA]);
  let (_, first_rect) = fixture.focused_geometry();
  fixture.process();
  std::thread::sleep(Duration::from_millis(120));
  let redraws = fixture.host.redraws;
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  assert!(projected(&target), "the window is drawn popped and tilted");
  assert_eq!(glow_around(&target, first_rect), 4, "the glow's inner ring");
  // The glow is below the window's surface.
  let frame = target.frames.last().unwrap();
  let ring = frame
    .iter()
    .position(|(tile, textured)| !textured && tile.x == first_rect.x - 1)
    .unwrap();
  let surface = frame
    .iter()
    .position(|(tile, textured)| *textured && *tile == first_rect)
    .unwrap();
  assert!(ring < surface);
  assert!(fixture.host.redraws > redraws, "the pop asks for frames");
  std::thread::sleep(Duration::from_millis(600));
  fixture.process();
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  assert!(!projected(&target));
  assert_eq!(glow_around(&target, first_rect), 0);
  assert_eq!(target.frames.last().unwrap().len(), rest);
  let redraws = fixture.host.redraws;
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  assert_eq!(fixture.host.redraws, redraws, "no frames at rest");
}

#[test]
fn a_click_does_not_pop() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = popping();
  fixture.window("first");
  let (first, _) = fixture.focused_geometry();
  fixture.window("second");
  render_until_idle(&mut fixture, &mut target);
  let rect = fixture
    .frontend
    .compositor()
    .core()
    .window_layout(first)
    .unwrap()
    .geometry;
  fixture.move_pointer(f64::from(rect.x + 20), f64::from(rect.y + 20));
  for pressed in [true, false] {
    fixture.input(
      fixture.pointer,
      InputEvent::PointerButton {
        code: 0x110,
        pressed,
      },
    );
  }
  assert_eq!(fixture.focused_geometry().0, first);
  render_until_idle(&mut fixture, &mut target);
  assert!(!projected(&target));
}

impl Fixture {
  /// The focused window and its geometry.
  fn focused_geometry(&self) -> (TileWindowId, RenderRect) {
    let compositor = self.frontend.compositor();
    let window = compositor.focused_window().expect("a focused window");
    let rect = compositor.core().window_layout(window).unwrap().geometry;
    (
      window,
      RenderRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
      },
    )
  }
}

/// The alphas of the untextured tiles of the last frame at `strips`, in
/// order, or `None` for a strip not drawn.
fn strip_alphas(
  target: &RecordingTarget,
  strips: &[RenderRect],
) -> Vec<Option<f32>> {
  let frame = target.frames.last().expect("a frame");
  let alphas = target.alphas.last().expect("a frame");
  strips
    .iter()
    .map(|strip| {
      frame
        .iter()
        .zip(alphas)
        .find(|((rect, textured), _)| rect == strip && !textured)
        .map(|(_, alpha)| *alpha)
    })
    .collect()
}

#[test]
fn the_focused_window_has_a_faint_outline_at_rest() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = highlighted();
  fixture.window("first");
  render_until_idle(&mut fixture, &mut target);
  let (_, geometry) = fixture.focused_geometry();
  let strips = outline(geometry, 2);
  assert_eq!(strips.len(), 4);
  assert_eq!(strip_alphas(&target, &strips), vec![Some(0.25); 4]);
  // Just above the window's surface, the last tile but the cursor's.
  let frame = target.frames.last().unwrap();
  let surface = frame.iter().position(|(_, textured)| *textured).unwrap();
  let first = frame.iter().position(|tile| tile.0 == strips[0]).unwrap();
  assert!(first > surface);
  // White at a quarter over the window's pixels: brighter than inside.
  let edge = fixture.pixel(&mut target, geometry.x + 50, geometry.y);
  let inside = fixture.pixel(&mut target, geometry.x + 50, geometry.y + 10);
  assert!(edge.0 > inside.0, "{edge:?} over {inside:?}");
}

#[test]
fn a_keyboard_focus_change_pulses_then_rests_without_frames() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = highlighted();
  fixture.window("first");
  fixture.window("second");
  render_until_idle(&mut fixture, &mut target);
  let (second, second_rect) = fixture.focused_geometry();
  fixture.tap(KEY_H, &[KEY_LEFTMETA]);
  let (first, first_rect) = fixture.focused_geometry();
  assert_ne!(first, second, "super+h focuses the tile on the left");
  fixture.process();
  let redraws = fixture.host.redraws;
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  let pulse = strip_alphas(&target, &outline(first_rect, 2));
  assert!(
    pulse
      .iter()
      .all(|alpha| alpha.is_some_and(|alpha| alpha > 0.6)),
    "{pulse:?}"
  );
  assert!(
    strip_alphas(&target, &outline(second_rect, 2))
      .iter()
      .all(Option::is_none),
    "only the focused window is outlined"
  );
  assert!(fixture.host.redraws > redraws, "the pulse asks for frames");
  std::thread::sleep(Duration::from_millis(450));
  fixture.process();
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  assert_eq!(
    strip_alphas(&target, &outline(first_rect, 2)),
    vec![Some(0.25); 4]
  );
  // At rest a frame asks for no other.
  let redraws = fixture.host.redraws;
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), &mut target)
    .unwrap();
  assert_eq!(fixture.host.redraws, redraws);
}

#[test]
fn a_click_moves_the_outline_without_a_pulse() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = highlighted();
  fixture.window("first");
  let (first, _) = fixture.focused_geometry();
  fixture.window("second");
  render_until_idle(&mut fixture, &mut target);
  assert_ne!(fixture.focused_geometry().0, first);
  let rect = fixture
    .frontend
    .compositor()
    .core()
    .window_layout(first)
    .unwrap()
    .geometry;
  fixture.move_pointer(f64::from(rect.x + 20), f64::from(rect.y + 20));
  fixture.input(
    fixture.pointer,
    InputEvent::PointerButton {
      code: 0x110,
      pressed: true,
    },
  );
  fixture.input(
    fixture.pointer,
    InputEvent::PointerButton {
      code: 0x110,
      pressed: false,
    },
  );
  assert_eq!(fixture.focused_geometry().0, first);
  render_until_idle(&mut fixture, &mut target);
  let (_, geometry) = fixture.focused_geometry();
  assert_eq!(
    strip_alphas(&target, &outline(geometry, 2)),
    vec![Some(0.25); 4]
  );
}

#[test]
fn fullscreen_and_turned_off_windows_have_no_outline() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = highlighted();
  fixture.window("first");
  render_until_idle(&mut fixture, &mut target);
  let (window, geometry) = fixture.focused_geometry();
  fixture.frontend.focus_highlight.enabled = false;
  fixture.frontend.request_redraw();
  render_until_idle(&mut fixture, &mut target);
  assert!(
    strip_alphas(&target, &outline(geometry, 2))
      .iter()
      .all(Option::is_none)
  );
  fixture.frontend.focus_highlight.enabled = true;
  fixture
    .frontend
    .compositor_mut()
    .set_fullscreen(window, true)
    .unwrap();
  fixture.process();
  render_until_idle(&mut fixture, &mut target);
  let frame = target.frames.last().unwrap();
  let full = RenderRect {
    x: 0,
    y: 0,
    width: 1000,
    height: 800,
  };
  assert!(
    !frame
      .iter()
      .any(|(rect, textured)| !textured && outline(full, 2).contains(rect)),
    "{frame:?}"
  );
}
