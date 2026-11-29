//! Directional focus and moves across outputs with real clients
//! (crates/shingle/src/output/directional.rs).

use shingle_config::OutputPosition;
use shingle_core::{Direction, WindowId};
use wayland_server::protocol::wl_output::Transform;

use super::{MoveGeometry, OutputHandle, OutputInfo, OutputPlacement};
use crate::{
  Compositor, Config,
  test_client::{TestClient, Toplevel},
  tests::test_compositor_with,
};

fn handle(name: &str) -> OutputHandle {
  OutputHandle::new(name)
}

fn placement(x: i32, y: i32, size: (u32, u32), scale: f64) -> OutputPlacement {
  OutputPlacement {
    position: OutputPosition::Fixed { x, y },
    width: size.0,
    height: size.1,
    scale,
    transform: Transform::Normal,
    refresh_mhz: 0,
  }
}

/// A compositor with HEADLESS-1 (1280x720) and HEADLESS-2 (800x600), the
/// second where `second` puts it.
fn two_outputs(
  mut config: Config,
  second: Option<OutputPlacement>,
) -> (Compositor, std::path::PathBuf) {
  if let Some(second) = second {
    config.output_placements.insert("HEADLESS-2".into(), second);
  }
  let (mut compositor, path) = test_compositor_with(config);
  compositor
    .add_output(
      OutputInfo {
        name: "HEADLESS-2".into(),
        ..OutputInfo::default()
      },
      (800, 600),
    )
    .expect("a second output");
  (compositor, path)
}

/// A mapped toplevel and its window, on HEADLESS-1.
fn mapped(
  compositor: &mut Compositor,
  client: &mut TestClient,
  app_id: &str,
) -> (Toplevel, WindowId) {
  compositor.focus_output(&handle("HEADLESS-1"));
  let toplevel = client.toplevel(compositor, app_id);
  client.attach_buffer(compositor, &toplevel.surface, 64, 64);
  client.roundtrip(compositor);
  let window = compositor.focused_window().expect("the toplevel maps");
  (toplevel, window)
}

/// Maps `app_id` and moves it to `output`.
fn mapped_on(
  compositor: &mut Compositor,
  client: &mut TestClient,
  app_id: &str,
  output: &str,
) -> (Toplevel, WindowId) {
  let (toplevel, window) = mapped(compositor, client, app_id);
  compositor
    .move_window_to_output(window, &handle(output), MoveGeometry::Scale)
    .unwrap();
  client.roundtrip(compositor);
  (toplevel, window)
}

/// Focuses `window` on HEADLESS-1 and forgets the events so far.
fn start_on(compositor: &mut Compositor, window: WindowId) {
  compositor.focus_output(&handle("HEADLESS-1"));
  compositor.focus_window(window);
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
  compositor.drain_events();
  compositor.state.ipc_events.clear();
}

fn output_of(compositor: &Compositor, window: WindowId) -> String {
  let info = compositor.core().window_info(window).unwrap();
  info.location.output.as_str().to_owned()
}

#[test]
fn focus_crosses_to_the_right_output_when_no_tile_lies_that_way() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_right_toplevel, right) =
    mapped_on(&mut compositor, &mut client, "right", "HEADLESS-2");
  let (_a, first) = mapped(&mut compositor, &mut client, "first");
  let (_b, second) = mapped(&mut compositor, &mut client, "second");
  start_on(&mut compositor, first);
  // A tile on the same output comes first, as in Wayfire.
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    Some(second)
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    Some(right)
  );
  assert_eq!(compositor.focused_window(), Some(right));
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  compositor.drain_events();
  let events = std::mem::take(&mut compositor.state.ipc_events);
  assert!(
    events
      .iter()
      .any(|event| event["event"] == "output-gain-focus"
        && event["output"]["name"] == "HEADLESS-2"),
    "{events:?}"
  );
  // And back: the tile nearest the edge of HEADLESS-1.
  assert_eq!(
    compositor.focus_directional(Direction::Left).unwrap(),
    Some(second)
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
}

#[test]
fn nothing_happens_past_the_edge_of_the_layout() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "only");
  start_on(&mut compositor, window);
  for direction in [Direction::Left, Direction::Up, Direction::Down] {
    assert_eq!(compositor.focus_directional(direction).unwrap(), None);
    assert_eq!(compositor.focused_window(), Some(window));
    assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
  }
}

#[test]
fn an_empty_output_becomes_active_without_a_window() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "only");
  start_on(&mut compositor, window);
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    None
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  assert_eq!(compositor.focused_window(), None);
  // From the empty output, focus comes back to the window.
  assert_eq!(
    compositor.focus_directional(Direction::Left).unwrap(),
    Some(window)
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
}

#[test]
fn turned_off_focus_stays_on_the_active_output() {
  let mut config = Config::default();
  config.focus.across_outputs = false;
  let (mut compositor, path) = two_outputs(config, None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_right_toplevel, _right) =
    mapped_on(&mut compositor, &mut client, "right", "HEADLESS-2");
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "left");
  start_on(&mut compositor, window);
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    None
  );
  assert_eq!(compositor.focused_window(), Some(window));
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
  assert!(!compositor.move_directional(Direction::Right).unwrap());
  assert_eq!(output_of(&compositor, window), "HEADLESS-1");
}

#[test]
fn an_output_below_at_another_scale_is_reached_downwards() {
  // Automatic outputs follow the fixed ones, so both are fixed.
  let mut config = Config::default();
  config
    .output_placements
    .insert("HEADLESS-1".into(), placement(0, 0, (1280, 720), 1.0));
  let (mut compositor, path) =
    two_outputs(config, Some(placement(240, 720, (800, 600), 2.0)));
  let rects = compositor
    .outputs()
    .into_iter()
    .map(|output| output.rect)
    .collect::<Vec<_>>();
  assert_eq!(
    rects,
    [
      shingle_core::Rect::new(0, 0, 1280, 720),
      shingle_core::Rect::new(240, 720, 400, 300),
    ]
  );
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_below_toplevel, below) =
    mapped_on(&mut compositor, &mut client, "below", "HEADLESS-2");
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "above");
  start_on(&mut compositor, window);

  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    None
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-1"));
  assert_eq!(
    compositor.focus_directional(Direction::Down).unwrap(),
    Some(below)
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  assert_eq!(
    compositor.focus_directional(Direction::Up).unwrap(),
    Some(window)
  );
}

#[test]
fn minimized_windows_are_skipped_and_floating_ones_taken() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_hidden_toplevel, hidden) =
    mapped_on(&mut compositor, &mut client, "hidden", "HEADLESS-2");
  let (_floating_toplevel, floating) =
    mapped_on(&mut compositor, &mut client, "floating", "HEADLESS-2");
  compositor.toggle_tiling(floating).unwrap();
  compositor.set_minimized(hidden, true).unwrap();
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "left");
  start_on(&mut compositor, window);
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    Some(floating)
  );
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  // From the floating window, back left to the tile.
  assert_eq!(
    compositor.focus_directional(Direction::Left).unwrap(),
    Some(window)
  );
}

#[test]
fn a_fullscreen_source_stays_fullscreen_on_its_output() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_right_toplevel, right) =
    mapped_on(&mut compositor, &mut client, "right", "HEADLESS-2");
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "left");
  start_on(&mut compositor, window);
  compositor.set_fullscreen(window, true).unwrap();
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    Some(right)
  );
  let state = compositor.core().window_info(window).unwrap().state;
  assert!(state.fullscreen);
  let state = compositor.core().window_info(right).unwrap().state;
  assert!(
    !state.fullscreen,
    "keep_fullscreen_on_adjacent is per output"
  );
}

#[test]
fn a_fullscreen_window_on_the_target_takes_the_focus() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_tile_toplevel, _tile) =
    mapped_on(&mut compositor, &mut client, "tile", "HEADLESS-2");
  let (_full_toplevel, full) =
    mapped_on(&mut compositor, &mut client, "full", "HEADLESS-2");
  compositor.set_fullscreen(full, true).unwrap();
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "left");
  start_on(&mut compositor, window);
  assert_eq!(
    compositor.focus_directional(Direction::Right).unwrap(),
    Some(full)
  );
}

#[test]
fn a_move_with_no_tile_that_way_carries_the_tile_to_the_next_output() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_a, first) =
    mapped_on(&mut compositor, &mut client, "first", "HEADLESS-2");
  let (_b, second) =
    mapped_on(&mut compositor, &mut client, "second", "HEADLESS-2");
  let (_c, stays) = mapped(&mut compositor, &mut client, "stays");
  let (_d, moving) = mapped(&mut compositor, &mut client, "moving");
  start_on(&mut compositor, moving);
  // While a tile lies that way the move stays on HEADLESS-1, as in
  // simple-tile: past "stays" and back.
  assert!(compositor.move_directional(Direction::Left).unwrap());
  assert_eq!(output_of(&compositor, moving), "HEADLESS-1");
  assert_eq!(compositor.focused_window(), Some(moving));
  assert!(compositor.move_directional(Direction::Right).unwrap());
  assert_eq!(output_of(&compositor, moving), "HEADLESS-1");
  assert!(compositor.move_directional(Direction::Right).unwrap());
  assert_eq!(output_of(&compositor, moving), "HEADLESS-2");
  assert_eq!(compositor.focused_window(), Some(moving));
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  // It lands left of the tile it entered beside, left of both.
  let layout = |window| compositor.core().window_layout(window).unwrap();
  let entered = layout(moving).geometry;
  assert!(entered.x < layout(first).geometry.x, "{entered:?}");
  assert!(entered.x < layout(second).geometry.x, "{entered:?}");
  assert_eq!(output_of(&compositor, stays), "HEADLESS-1");
  // Past the edge of the layout nothing moves.
  assert!(!compositor.move_directional(Direction::Up).unwrap());
}

#[test]
fn a_move_onto_an_empty_output_joins_its_tree() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "only");
  start_on(&mut compositor, window);
  assert!(compositor.move_directional(Direction::Right).unwrap());
  assert_eq!(output_of(&compositor, window), "HEADLESS-2");
  assert_eq!(compositor.focused_window(), Some(window));
  assert_eq!(compositor.active_output(), handle("HEADLESS-2"));
  let geometry = compositor.core().window_layout(window).unwrap().geometry;
  assert!(geometry.x >= 1280, "{geometry:?}");
}

#[test]
fn a_floating_window_moves_to_its_scaled_place_on_the_next_output() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (_toplevel, window) = mapped(&mut compositor, &mut client, "floating");
  compositor.toggle_tiling(window).unwrap();
  start_on(&mut compositor, window);
  assert!(compositor.move_directional(Direction::Right).unwrap());
  assert_eq!(output_of(&compositor, window), "HEADLESS-2");
  let state = compositor.core().window_info(window).unwrap().state;
  let floating = state.floating.expect("still floating");
  assert!(floating.x >= 1280, "{floating:?}");
  assert_eq!(compositor.focused_window(), Some(window));
}

#[test]
fn the_window_geometry_leaves_out_client_side_shadows() {
  let (mut compositor, path) = two_outputs(Config::default(), None);
  let mut client = TestClient::connect(&mut compositor, &path);
  let (toplevel, window) = mapped(&mut compositor, &mut client, "shadowed");
  let tile = compositor.core().window_layout(window).unwrap().geometry;
  // A 45-pixel shadow around the tile, as Firefox draws one.
  toplevel._xdg_surface.set_window_geometry(
    45,
    45,
    tile.width as i32,
    tile.height as i32,
  );
  client.attach_buffer(
    &mut compositor,
    &toplevel.surface,
    tile.width as i32 + 90,
    tile.height as i32 + 90,
  );
  client.roundtrip(&mut compositor);
  assert_eq!(compositor.window_geometry(window), Some(tile));
  let drawn = compositor
    .window_surfaces(window)
    .into_iter()
    .find(|snapshot| snapshot.window == Some(window))
    .expect("the toplevel's surface")
    .geometry;
  assert_eq!(
    drawn,
    shingle_core::Rect::new(
      tile.x - 45,
      tile.y - 45,
      tile.width + 90,
      tile.height + 90
    ),
    "the surface is drawn with its shadow around the tile"
  );
}
