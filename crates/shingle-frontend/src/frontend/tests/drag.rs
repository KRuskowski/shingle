//! The drag effects through the frontend: a move drag lifts the tile
//! once it snaps off,
//! the drop target glides, the tiles that would move make room, a drop
//! flies the window into its tile, Esc flies it back, a floating window
//! keeps the lift without a target, and nothing moves at rest
//! (crates/shingle-frontend/src/drag_effects.rs).

use std::time::{Duration, Instant};

use super::*;
use crate::drag_effects::Area;

/// Advances the drag effects in 60 Hz frames for `ms` milliseconds after
/// `*now`; returns whether they still moved on the last frame.
fn run(fixture: &mut Fixture, now: &mut Instant, ms: u64) -> bool {
  for _ in 0..ms / 16 {
    *now += Duration::from_millis(16);
    fixture.frontend.advance_drag_effects(*now);
  }
  fixture.frontend.drag_effects_moving()
}

/// `window`'s visible geometry.
fn place(fixture: &Fixture, window: TileWindowId) -> RenderRect {
  let rect = fixture
    .frontend
    .compositor()
    .window_geometry(window)
    .expect("a window");
  RenderRect {
    x: rect.x,
    y: rect.y,
    width: rect.width,
    height: rect.height,
  }
}

/// Starts a super+drag of `window` from its centre, past the snap-off
/// threshold that holds a tile in place, and back to the centre.
fn grab(fixture: &mut Fixture, window: TileWindowId) {
  let (x, y) = fixture.center(window);
  fixture.move_pointer(x, y);
  fixture.key(KEY_LEFTMETA, true);
  fixture.button(BTN_LEFT, true);
  fixture.move_pointer(x + 12.0, y);
  fixture.move_pointer(x, y);
}

fn close(one: RenderRect, other: RenderRect, slack: i32) -> bool {
  (one.x - other.x).abs() <= slack
    && (one.y - other.y).abs() <= slack
    && (one.width as i32 - other.width as i32).abs() <= slack
    && (one.height as i32 - other.height as i32).abs() <= slack
}

#[test]
fn a_dragged_tile_lifts_and_the_tiles_make_room_for_its_drop() {
  let (mut fixture, [alpha, bravo, charlie]) = three_windows();
  let homes = [alpha, bravo, charlie].map(|window| place(&fixture, window));
  let mut now = Instant::now();
  grab(&mut fixture, alpha);
  fixture.frontend.advance_drag_effects(now);
  // Lifted after its 150 ms: 0.92 of its size about the pointer, with a
  // shadow, and no target over its own tile.
  assert!(run(&mut fixture, &mut now, 64), "it eases in");
  run(&mut fixture, &mut now, 200);
  let draw = fixture.frontend.drag_draws()[&alpha];
  assert!(draw.lifted);
  assert_eq!(draw.from, homes[0]);
  let scale = f64::from(draw.to.width) / f64::from(homes[0].width);
  assert!((scale - 0.92).abs() < 0.01, "{draw:?}");
  assert!(draw.shadow.is_some());
  assert!(fixture.frontend.drag_effects.glide.shown().is_none());
  // Over charlie's right half: alpha would go right of it, bravo and
  // charlie each one tile left.
  let (x, y) = fixture.center(charlie);
  fixture.move_pointer(x + 100.0, y);
  assert_eq!(
    fixture.frontend.drop_candidate,
    Some((charlie, shingle::Direction::Right))
  );
  run(&mut fixture, &mut now, 1000);
  let draws = fixture.frontend.drag_draws();
  // The lifted tile follows the pointer, which is where it was grabbed.
  let lifted = draws[&alpha].to;
  let grabbed_x = (x + 100.0 - f64::from(lifted.x)) / f64::from(lifted.width);
  assert!((grabbed_x - 0.5).abs() < 0.02, "{lifted:?}");
  assert!(close(draws[&bravo].to, homes[0], 2), "{:?}", draws[&bravo]);
  assert!(
    close(draws[&charlie].to, homes[1], 2),
    "{:?}",
    draws[&charlie]
  );
  // The outline rests on charlie's right half, inset.
  let (outline, alpha_shown) = fixture
    .frontend
    .drag_effects
    .glide
    .shown()
    .expect("an outline");
  let preview = fixture.frontend.drop_preview.expect("a drop preview");
  let inset = f64::from(crate::drag_effects::OUTLINE_INSET);
  assert!(
    close(outline.grown(inset).rect(), preview, 1),
    "{outline:?} {preview:?}"
  );
  assert!(alpha_shown > 0.99);
  // The real layout is untouched until the drop.
  assert_eq!(fixture.tiles(), [alpha, bravo, charlie]);
  assert!(!run(&mut fixture, &mut now, 32), "at rest while still");

  // Dropped, it flies from the pointer to its new tile.
  let before = fixture.frontend.drag_draws()[&alpha].to;
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert_eq!(fixture.tiles(), [bravo, charlie, alpha]);
  let new_home = place(&fixture, alpha);
  let after = fixture.frontend.drag_draws()[&alpha];
  assert!(close(after.to, before, 1), "no jump: {after:?} {before:?}");
  // The tiles that made room are already where the drop put them.
  let bravo_now = fixture.frontend.drag_draws().get(&bravo).map(|d| d.to);
  assert!(bravo_now.is_none_or(|to| close(to, place(&fixture, bravo), 2)));
  run(&mut fixture, &mut now, 96);
  let flying = fixture.frontend.drag_draws()[&alpha].to;
  let (low, high) = (before.x.min(new_home.x), before.x.max(new_home.x));
  assert!(flying.x > low && flying.x < high, "{flying:?} {before:?}");
  assert!(flying.width > before.width, "it grows back: {flying:?}");
  assert!(!run(&mut fixture, &mut now, 400), "landed");
  assert!(!fixture.frontend.drag_effects.active());
  assert!(fixture.frontend.drag_draws().is_empty());
}

#[test]
fn esc_flies_the_dragged_tile_back_and_its_release_does_nothing() {
  let (mut fixture, [alpha, bravo, charlie]) = three_windows();
  let home = place(&fixture, alpha);
  let mut now = Instant::now();
  grab(&mut fixture, alpha);
  fixture.frontend.advance_drag_effects(now);
  let (x, y) = fixture.center(charlie);
  fixture.move_pointer(x + 100.0, y);
  run(&mut fixture, &mut now, 300);
  let before = fixture.frontend.drag_draws()[&alpha].to;
  fixture.key(KEY_ESC, true);
  fixture.key(KEY_ESC, false);
  assert!(fixture.frontend.drag.is_none());
  assert!(fixture.frontend.drop_preview.is_none());
  // The button's release drops nothing.
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert_eq!(fixture.tiles(), [alpha, bravo, charlie]);
  assert!(!fixture.frontend.drag_cancelled);
  let after = fixture.frontend.drag_draws()[&alpha].to;
  assert!(close(after, before, 1));
  run(&mut fixture, &mut now, 600);
  assert!(!fixture.frontend.drag_effects.active(), "back home");
  assert_eq!(place(&fixture, alpha), home);
}

#[test]
fn a_drop_on_nothing_flies_the_tile_back_to_its_place() {
  let (mut fixture, [alpha, bravo, charlie]) = three_windows();
  let home = place(&fixture, alpha);
  let mut now = Instant::now();
  grab(&mut fixture, alpha);
  fixture.frontend.advance_drag_effects(now);
  // Over its own tile there is no target.
  let (x, y) = fixture.center(alpha);
  fixture.move_pointer(x + 30.0, y + 40.0);
  run(&mut fixture, &mut now, 300);
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert_eq!(fixture.tiles(), [alpha, bravo, charlie]);
  assert!(fixture.frontend.drag_draws()[&alpha].to != home);
  run(&mut fixture, &mut now, 600);
  assert!(fixture.frontend.drag_draws().is_empty());
}

#[test]
fn a_dragged_floating_window_lifts_without_a_drop_target() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.window("alpha");
  fixture.window("bravo");
  let [alpha, _] = fixture.tiles()[..] else {
    panic!("two windows");
  };
  let reply = fixture.ipc(&format!(
    concat!(
      r#"{{"method":"window-rules/configure-view","data":{{"id":{},"#,
      r#""geometry":{{"x":100,"y":100,"width":300,"height":200}}}}}}"#
    ),
    alpha.0
  ));
  assert_eq!(reply, r#"{"result":"ok"}"#);
  fixture
    .frontend
    .compositor_mut()
    .raise_window(alpha)
    .expect("alpha is raised");
  fixture.process();
  let mut now = Instant::now();
  fixture.move_pointer(250.0, 200.0);
  fixture.key(KEY_LEFTMETA, true);
  fixture.button(BTN_LEFT, true);
  fixture.frontend.advance_drag_effects(now);
  fixture.move_pointer(400.0, 300.0);
  run(&mut fixture, &mut now, 300);
  let draw = fixture.frontend.drag_draws()[&alpha];
  // The compositor moved it with the pointer; it is drawn smaller about
  // the pointer, over a shadow, and nothing shows a target.
  assert_eq!(
    draw.from,
    RenderRect {
      x: 250,
      y: 200,
      width: 300,
      height: 200,
    }
  );
  assert!(draw.shadow.is_some() && draw.to.width < 300);
  assert!(fixture.frontend.drop_candidate.is_none());
  assert!(fixture.frontend.drag_effects.glide.shown().is_none());
  assert!(fixture.frontend.drag_effects.room.is_empty());
  // Esc puts it back where the drag started.
  fixture.key(KEY_ESC, true);
  fixture.key(KEY_ESC, false);
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert_eq!(place(&fixture, alpha).x, 100);
  run(&mut fixture, &mut now, 600);
  assert!(!fixture.frontend.drag_effects.active());
}

#[test]
fn the_effects_ask_for_frames_only_while_something_moves() {
  let (mut fixture, [alpha, _, charlie]) = three_windows();
  let mut now = Instant::now();
  grab(&mut fixture, alpha);
  fixture.frontend.advance_drag_effects(now);
  assert!(run(&mut fixture, &mut now, 32));
  assert!(!run(&mut fixture, &mut now, 600), "held still, lifted");
  fixture.host.redraws = 0;
  let (x, y) = fixture.center(charlie);
  fixture.move_pointer(x, y);
  assert!(fixture.host.redraws > 0 || fixture.frontend.redraw_all);
  assert!(
    run(&mut fixture, &mut now, 32),
    "the motion moves the springs"
  );
  assert!(!run(&mut fixture, &mut now, 1500), "and they rest again");
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert!(run(&mut fixture, &mut now, 32), "the flight");
  assert!(!run(&mut fixture, &mut now, 1500));
}

#[test]
fn without_the_effects_a_drag_is_flat_and_esc_goes_to_the_client() {
  let mut config = ShingleConfig::default();
  config.grid.effects.enabled = false;
  let mut fixture = Fixture::new(config);
  for app_id in ["alpha", "bravo", "charlie"] {
    fixture.window(app_id);
  }
  let [alpha, bravo, charlie] = fixture.tiles()[..] else {
    panic!("three tiles");
  };
  let mut now = Instant::now();
  grab(&mut fixture, alpha);
  let (x, y) = fixture.center(charlie);
  fixture.move_pointer(x + 100.0, y);
  run(&mut fixture, &mut now, 300);
  assert!(fixture.frontend.drag_draws().is_empty());
  assert!(fixture.frontend.drop_room.is_none());
  fixture.key(KEY_ESC, true);
  fixture.key(KEY_ESC, false);
  assert!(fixture.frontend.drag.is_some(), "Esc does not cancel");
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
  assert_eq!(fixture.tiles(), [bravo, charlie, alpha]);
}

#[test]
fn the_glide_and_the_room_are_drawn_through_the_scene() {
  let Some(mut target) = recording_target() else {
    return;
  };
  // No animations of their own, which would move the surfaces.
  let mut config = ShingleConfig::default();
  config.animate.open_animation = "none".into();
  config.tiling.animation_duration = 0;
  let mut fixture = Fixture::new(config);
  for app_id in ["alpha", "bravo", "charlie"] {
    fixture.window(app_id);
  }
  let [alpha, bravo, charlie] = fixture.tiles()[..] else {
    panic!("three tiles");
  };
  grab(&mut fixture, alpha);
  let (x, y) = fixture.center(charlie);
  fixture.move_pointer(x + 100.0, y);
  let output = primary();
  for _ in 0..3 {
    fixture
      .frontend
      .render(&mut fixture.host, &output, &mut target)
      .expect("a frame");
    std::thread::sleep(Duration::from_millis(20));
  }
  let draws = fixture.frontend.drag_draws();
  let frame = target.frames.last().unwrap();
  // Each window's surface is drawn where its spring puts its geometry.
  let drawn = |window: TileWindowId| {
    let draw = draws[&window];
    let content =
      fixture.frontend.compositor().window_surfaces(window)[0].geometry;
    let content = RenderRect {
      x: content.x,
      y: content.y,
      width: content.width,
      height: content.height,
    };
    let rect = super::super::frames::map_rect(content, draw.from, draw.to);
    frame
      .iter()
      .position(|tile| *tile == (rect, true))
      .unwrap_or_else(|| panic!("{window:?} at {rect:?}: {frame:?}"))
  };
  // The lifted window is drawn after the others and over the outline.
  let lifted = drawn(alpha);
  assert!(lifted > drawn(bravo));
  assert!(lifted > drawn(charlie));
  let (outline, _) = fixture
    .frontend
    .drag_effects
    .glide
    .shown()
    .expect("an outline");
  let corner = Area {
    width: f64::from(crate::drag_effects::OUTLINE_RADIUS),
    height: f64::from(crate::drag_effects::OUTLINE_RADIUS),
    ..outline
  }
  .rect();
  let outline_at = frame
    .iter()
    .position(|tile| *tile == (corner, true))
    .expect("the outline's corner");
  assert!(outline_at < lifted);
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
}

#[test]
fn a_tile_is_held_in_place_until_the_pointer_snaps_it_off() {
  // A move the client asked for, as Firefox does on the first motion
  // after a press in its tab bar: the button was pressed on the window.
  let (mut fixture, [alpha, bravo, charlie]) = three_windows();
  let home = place(&fixture, alpha);
  let (x, y) = fixture.center(alpha);
  fixture.move_pointer(x, y);
  fixture.button(BTN_LEFT, true);
  fixture.frontend.compositor_mut().begin_move_window(alpha);
  fixture.process();
  assert!(matches!(
    fixture.frontend.drag,
    Some(DragState::Move { source, .. }) if source == alpha
  ));
  // A hand's wobble below the threshold: nothing lifts or moves.
  fixture.move_pointer(x + 3.0, y + 2.0);
  fixture.move_pointer(x - 6.0, y + 5.0);
  assert!(fixture.frontend.drag_effects.lift.is_none());
  assert!(fixture.frontend.drag_draws().is_empty());
  fixture.button(BTN_LEFT, false);
  assert!(fixture.frontend.drag.is_none());
  assert!(!fixture.frontend.drag_effects.active());
  assert_eq!(fixture.tiles(), [alpha, bravo, charlie]);
  assert_eq!(place(&fixture, alpha), home);

  // Past the threshold it lifts, grabbed where the button went down.
  let mut now = Instant::now();
  fixture.move_pointer(x, y);
  fixture.button(BTN_LEFT, true);
  fixture.frontend.compositor_mut().begin_move_window(alpha);
  fixture.process();
  fixture.move_pointer(x + 6.0, y);
  assert!(fixture.frontend.drag_effects.lift.is_none());
  fixture.move_pointer(x + 10.0, y);
  let lift = fixture.frontend.drag_effects.lift.expect("lifted");
  assert_eq!(lift.window, alpha);
  fixture.frontend.advance_drag_effects(now);
  run(&mut fixture, &mut now, 400);
  let draw = fixture.frontend.drag_draws()[&alpha];
  assert!(draw.lifted);
  let middle = f64::from(draw.to.x) + f64::from(draw.to.width) / 2.0;
  assert!((middle - (x + 10.0)).abs() < 2.0, "{draw:?}");
  fixture.button(BTN_LEFT, false);
  assert!(fixture.frontend.drag.is_none());
  assert_eq!(fixture.tiles(), [alpha, bravo, charlie]);
}

#[test]
fn a_floating_window_follows_the_pointer_at_once() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.window("alpha");
  let [alpha] = fixture.tiles()[..] else {
    panic!("one window");
  };
  let reply = fixture.ipc(&format!(
    concat!(
      r#"{{"method":"window-rules/configure-view","data":{{"id":{},"#,
      r#""geometry":{{"x":100,"y":100,"width":300,"height":200}}}}}}"#
    ),
    alpha.0
  ));
  assert_eq!(reply, r#"{"result":"ok"}"#);
  fixture.process();
  fixture.move_pointer(250.0, 200.0);
  fixture.key(KEY_LEFTMETA, true);
  fixture.button(BTN_LEFT, true);
  assert!(fixture.frontend.drag_effects.lift.is_some());
  fixture.move_pointer(253.0, 200.0);
  assert_eq!(place(&fixture, alpha).x, 103);
  fixture.button(BTN_LEFT, false);
  fixture.key(KEY_LEFTMETA, false);
}
