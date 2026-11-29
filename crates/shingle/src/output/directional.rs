//! Directional focus and moves that continue onto the neighbouring output,
//! a Shingle extra over Wayfire's simple-tile, whose `focus_adjacent` stays
//! on the active output (docs/design/wayfire-gaps.md, focus across outputs
//! as built).
//!
//! When the active output has no tile in the direction asked for, the
//! output next to it that way in the output layout is chosen by
//! [`neighbour_output`], and on it the window that [`nearest_window`]
//! ranks first: nearest along the direction, then overlapping the source
//! best across it. Everything is in layout coordinates, so outputs of
//! different sizes and scales line up as the pointer crosses them.

use std::cmp::Reverse;

use shingle_core::{Direction, OutputId, Rect, WindowId};

use crate::{Error, state::CompositorState};

/// A window that directional focus may go to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Candidate {
  /// The window.
  pub(crate) window: WindowId,
  /// Its geometry in layout coordinates, frame included.
  pub(crate) rect: Rect,
  /// Whether it is tiled rather than floating.
  pub(crate) tiled: bool,
  /// Whether it is fullscreen.
  pub(crate) fullscreen: bool,
}

/// The two edges of `rect` along `direction`'s axis: the one crossed when
/// leaving it in `direction` first, then the one facing back.
fn edges(rect: Rect, direction: Direction) -> (i64, i64) {
  let left = i64::from(rect.x);
  let top = i64::from(rect.y);
  let right = left + i64::from(rect.width);
  let bottom = top + i64::from(rect.height);
  match direction {
    Direction::Left => (left, right),
    Direction::Right => (right, left),
    Direction::Up => (top, bottom),
    Direction::Down => (bottom, top),
  }
}

/// `rect`'s span across `direction`'s axis, start and end.
fn span(rect: Rect, direction: Direction) -> (i64, i64) {
  match direction {
    Direction::Left | Direction::Right => (
      i64::from(rect.y),
      i64::from(rect.y) + i64::from(rect.height),
    ),
    Direction::Up | Direction::Down => {
      (i64::from(rect.x), i64::from(rect.x) + i64::from(rect.width))
    }
  }
}

/// How far `to` begins beyond `from` in `direction`: the distance from the
/// edge of `from` being crossed to the facing edge of `to`, negative when
/// they overlap along the axis.
fn gap(from: Rect, to: Rect, direction: Direction) -> i64 {
  let (crossed, _) = edges(from, direction);
  let (_, facing) = edges(to, direction);
  match direction {
    Direction::Right | Direction::Down => facing - crossed,
    Direction::Left | Direction::Up => crossed - facing,
  }
}

/// How much `a` and `b` overlap across `direction`'s axis.
fn overlap(a: Rect, b: Rect, direction: Direction) -> i64 {
  let (a_start, a_end) = span(a, direction);
  let (b_start, b_end) = span(b, direction);
  (a_end.min(b_end) - a_start.max(b_start)).max(0)
}

/// How far the middle of `from`'s span across the axis lies outside
/// `to`'s span, zero inside it.
fn cross_distance(from: Rect, to: Rect, direction: Direction) -> i64 {
  let (start, end) = span(from, direction);
  let middle = start + (end - start) / 2;
  let (to_start, to_end) = span(to, direction);
  if middle < to_start {
    to_start - middle
  } else if middle >= to_end {
    middle - to_end + 1
  } else {
    0
  }
}

/// The output next to `from` in `direction`: of the `outputs` that lie
/// wholly beyond `from`'s edge that way and overlap it across the axis,
/// the nearest, then the one overlapping it most, then the one whose span
/// is nearest its middle, then the first listed. Outputs that only touch
/// at a corner are not neighbours, as the pointer cannot cross there.
pub(crate) fn neighbour_output<K: Clone>(
  from: Rect,
  direction: Direction,
  outputs: &[(K, Rect)],
) -> Option<K> {
  outputs
    .iter()
    .enumerate()
    .filter_map(|(index, (key, rect))| {
      let distance = gap(from, *rect, direction);
      let shared = overlap(from, *rect, direction);
      (distance >= 0 && shared > 0).then(|| {
        (
          (
            distance,
            Reverse(shared),
            cross_distance(from, *rect, direction),
            index,
          ),
          key,
        )
      })
    })
    .min_by_key(|(rank, _)| *rank)
    .map(|(_, key)| key.clone())
}

/// The window directional focus from `from` goes to among `candidates`:
/// a fullscreen one if there is one, as it covers the others, else a
/// tiled one, else a floating one; of those the nearest along
/// `direction` (a window reaching back past `from`'s edge counts as
/// touching it), then the one overlapping `from` most across the axis,
/// then the one whose span is nearest `from`'s middle, then the lowest
/// id. With `beyond`, only windows wholly past `from`'s edge count, as
/// on `from`'s own output.
pub(crate) fn nearest_window(
  from: Rect,
  direction: Direction,
  candidates: &[Candidate],
  beyond: bool,
) -> Option<WindowId> {
  let eligible = candidates
    .iter()
    .filter(|candidate| !beyond || gap(from, candidate.rect, direction) >= 0)
    .collect::<Vec<_>>();
  let pool = if eligible.iter().any(|candidate| candidate.fullscreen) {
    eligible
      .into_iter()
      .filter(|candidate| candidate.fullscreen)
      .collect::<Vec<_>>()
  } else if eligible.iter().any(|candidate| candidate.tiled) {
    eligible
      .into_iter()
      .filter(|candidate| candidate.tiled)
      .collect()
  } else {
    eligible
  };
  pool
    .into_iter()
    .min_by_key(|candidate| {
      (
        gap(from, candidate.rect, direction).max(0),
        Reverse(overlap(from, candidate.rect, direction)),
        cross_distance(from, candidate.rect, direction),
        candidate.window,
      )
    })
    .map(|candidate| candidate.window)
}

/// The windows directional focus may go to on `output`'s current
/// workspace: every focusable window but `except`, with its geometry.
pub(crate) fn candidates_on(
  state: &CompositorState,
  output: &OutputId,
  except: Option<WindowId>,
) -> Vec<Candidate> {
  let Ok(workspace) = state.core.current_workspace(output) else {
    return Vec::new();
  };
  let Ok(tree) = state.core.tree(output, workspace) else {
    return Vec::new();
  };
  // Topmost first, so that of two equal candidates the one on top wins
  // only by id; stacking does not rank them.
  tree
    .stack_order()
    .iter()
    .rev()
    .copied()
    .filter(|window| Some(*window) != except)
    .filter_map(|window| {
      let leaf = tree.leaf_state(window).ok()?;
      if !leaf.focusable() {
        return None;
      }
      let object = crate::input::object_for_window(state, window)?;
      let rect = crate::shell::window_geometry(state, &object)?;
      Some(Candidate {
        window,
        rect,
        tiled: leaf.floating.is_none(),
        fullscreen: leaf.fullscreen,
      })
    })
    .collect()
}

/// Where directional focus starts from: the focused window's geometry,
/// or the active output's workarea when nothing is focused.
pub(crate) fn source_rect(
  state: &CompositorState,
  focused: Option<WindowId>,
) -> Rect {
  focused
    .and_then(|window| crate::input::object_for_window(state, window))
    .and_then(|object| crate::shell::window_geometry(state, &object))
    .unwrap_or_else(|| {
      let output = &state.active_output;
      state
        .core
        .current_workspace(output)
        .ok()
        .and_then(|workspace| state.core.tree(output, workspace).ok())
        .map_or(state.active().rect, |tree| tree.workarea())
    })
}

/// The output next to the active one in `direction`, if any, among the
/// outputs that are lit.
pub(crate) fn neighbour_of_active(
  state: &CompositorState,
  direction: Direction,
) -> Option<OutputId> {
  let outputs = state
    .outputs
    .iter()
    .filter(|output| !output.dark && output.id != state.active_output)
    .map(|output| (output.id.clone(), output.rect))
    .collect::<Vec<_>>();
  neighbour_output(state.active().rect, direction, &outputs)
}

/// Continues directional focus from `from` onto the output next to the
/// active one in `direction`: focuses its best window, which makes it the
/// active output, or makes it active with the focus Wayfire gives an
/// output it focuses when it shows no window. The source window keeps its
/// maximized and fullscreen state, which are its own output's. Returns
/// the newly focused window, or `None` when there is no output that way
/// or it shows no window.
pub(crate) fn focus_across(
  state: &mut CompositorState,
  from: Rect,
  direction: Direction,
) -> Result<Option<WindowId>, Error> {
  let Some(output) = neighbour_of_active(state, direction) else {
    return Ok(None);
  };
  let candidates = candidates_on(state, &output, None);
  match nearest_window(from, direction, &candidates, false) {
    Some(window) => {
      crate::input::focus_window(state, window);
      // A window that cannot take focus, as during show-desktop, still
      // leaves its output active, as a click there would.
      super::focus_output(state, &output);
      Ok(Some(window))
    }
    None => {
      super::focus_output(state, &output);
      Ok(None)
    }
  }
}

/// The direction opposite `direction`.
fn opposite(direction: Direction) -> Direction {
  match direction {
    Direction::Left => Direction::Right,
    Direction::Right => Direction::Left,
    Direction::Up => Direction::Down,
    Direction::Down => Direction::Up,
  }
}

/// Moves `window` onto the output next to the active one in `direction`,
/// as Wayfire's `move_view_to_output` with reconfiguring moves it, and
/// focuses it there, which makes that output active. A tile is then
/// dropped beside the tile it enters next to, on the side facing back
/// the way it came, so that moving on in the same direction walks it
/// across that output's tiles; with no tile there it joins the tree as a
/// new window does. A floating window keeps its place relative to the
/// output, scaled. Returns whether it moved.
pub(crate) fn move_across(
  state: &mut CompositorState,
  window: WindowId,
  direction: Direction,
) -> Result<bool, Error> {
  let Some(output) = neighbour_of_active(state, direction) else {
    return Ok(false);
  };
  let window = super::moving::topmost_parent(state, window);
  let info = state.core.window_info(window)?;
  let tiled = info.state.floating.is_none();
  let from = source_rect(state, Some(window));
  let target = if tiled {
    let tiles = candidates_on(state, &output, None)
      .into_iter()
      .filter(|candidate| candidate.tiled)
      .collect::<Vec<_>>();
    nearest_window(from, direction, &tiles, false)
  } else {
    None
  };
  let moved = super::moving::move_window_to_output(
    state,
    window,
    &output,
    super::MoveGeometry::Scale,
  )?;
  if moved.is_empty() {
    return Ok(false);
  }
  if let Some(target) = target
    && target != window
  {
    crate::input::drop_window(state, window, target, opposite(direction))?;
  }
  crate::input::focus_window(state, window);
  super::focus_output(state, &output);
  Ok(true)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect::new(x, y, width, height)
  }

  fn tiled(id: u64, rect: Rect) -> Candidate {
    Candidate {
      window: WindowId(id),
      rect,
      tiled: true,
      fullscreen: false,
    }
  }

  fn floating(id: u64, rect: Rect) -> Candidate {
    Candidate {
      tiled: false,
      ..tiled(id, rect)
    }
  }

  /// A 1920x1080 output at the origin and its neighbours on each side.
  fn around() -> Vec<(&'static str, Rect)> {
    vec![
      ("left", rect(-1280, 0, 1280, 1024)),
      ("right", rect(1920, 0, 1280, 720)),
      ("above", rect(0, -1080, 1920, 1080)),
      ("below", rect(320, 1080, 1280, 800)),
    ]
  }

  #[test]
  fn the_neighbour_output_is_found_on_every_side() {
    let from = rect(0, 0, 1920, 1080);
    let outputs = around();
    assert_eq!(
      neighbour_output(from, Direction::Left, &outputs),
      Some("left")
    );
    assert_eq!(
      neighbour_output(from, Direction::Right, &outputs),
      Some("right")
    );
    assert_eq!(
      neighbour_output(from, Direction::Up, &outputs),
      Some("above")
    );
    assert_eq!(
      neighbour_output(from, Direction::Down, &outputs),
      Some("below")
    );
  }

  #[test]
  fn there_is_no_neighbour_past_the_edge_of_the_layout() {
    let from = rect(1920, 0, 1280, 720);
    assert_eq!(neighbour_output(from, Direction::Right, &around()), None);
    // Below the right output is nothing it overlaps: "below" spans
    // 320..1600 only.
    assert_eq!(neighbour_output(from, Direction::Down, &around()), None);
  }

  #[test]
  fn outputs_touching_only_at_a_corner_are_not_neighbours() {
    let from = rect(0, 0, 1920, 1080);
    let outputs = vec![("corner", rect(1920, 1080, 1280, 720))];
    assert_eq!(neighbour_output(from, Direction::Right, &outputs), None);
    assert_eq!(neighbour_output(from, Direction::Down, &outputs), None);
  }

  #[test]
  fn a_gap_between_outputs_is_crossed_and_the_nearest_wins() {
    let from = rect(0, 0, 1920, 1080);
    let outputs = vec![
      ("far", rect(4000, 0, 1920, 1080)),
      ("near", rect(2000, 200, 1280, 720)),
    ];
    assert_eq!(
      neighbour_output(from, Direction::Right, &outputs),
      Some("near")
    );
  }

  #[test]
  fn of_two_outputs_equally_near_the_one_overlapping_more_wins() {
    // Two monitors side by side above a laptop that is mostly below the
    // right one.
    let from = rect(1500, 1080, 1920, 1200);
    let outputs = vec![
      ("left", rect(0, 0, 1920, 1080)),
      ("right", rect(1920, 0, 1920, 1080)),
    ];
    assert_eq!(
      neighbour_output(from, Direction::Up, &outputs),
      Some("right")
    );
    // Equal overlap: the one whose span holds the middle, 1920.
    let from = rect(960, 1080, 1920, 1200);
    assert_eq!(
      neighbour_output(from, Direction::Up, &outputs),
      Some("right")
    );
    // Equal in everything: the first listed.
    let twins = vec![("first", outputs[0].1), ("second", outputs[0].1)];
    assert_eq!(neighbour_output(from, Direction::Up, &twins), Some("first"));
  }

  #[test]
  fn overlapping_outputs_are_not_beside_each_other() {
    let from = rect(0, 0, 1920, 1080);
    let outputs = vec![("mirror", rect(0, 0, 1920, 1080))];
    for direction in [
      Direction::Left,
      Direction::Right,
      Direction::Up,
      Direction::Down,
    ] {
      assert_eq!(neighbour_output(from, direction, &outputs), None);
    }
  }

  #[test]
  fn the_tile_at_the_facing_edge_overlapping_most_is_chosen() {
    // The right output, two columns; the first column split in three.
    let from = rect(960, 400, 960, 680);
    let candidates = [
      tiled(1, rect(1920, 0, 640, 240)),
      tiled(2, rect(1920, 240, 640, 240)),
      tiled(3, rect(1920, 480, 640, 240)),
      tiled(4, rect(2560, 0, 640, 720)),
    ];
    // 2 overlaps 400..480, 3 overlaps 480..720.
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(3))
    );
    let from = rect(960, 0, 960, 300);
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(1))
    );
  }

  #[test]
  fn tiles_are_chosen_on_every_side() {
    let from = rect(0, 0, 1920, 1080);
    let left = [
      tiled(1, rect(-1280, 0, 640, 1024)),
      tiled(2, rect(-640, 0, 640, 1024)),
    ];
    assert_eq!(
      nearest_window(from, Direction::Left, &left, false),
      Some(WindowId(2))
    );
    let above = [
      tiled(1, rect(0, -1080, 1920, 540)),
      tiled(2, rect(0, -540, 1920, 540)),
    ];
    assert_eq!(
      nearest_window(from, Direction::Up, &above, false),
      Some(WindowId(2))
    );
    let below = [
      tiled(1, rect(320, 1080, 640, 800)),
      tiled(2, rect(960, 1080, 640, 800)),
    ];
    // The source's middle, 960, lies in 2's span; both overlap equally.
    let from = rect(0, 0, 1920, 1080);
    assert_eq!(
      nearest_window(from, Direction::Down, &below, false),
      Some(WindowId(2))
    );
  }

  #[test]
  fn without_overlap_the_window_nearest_the_middle_wins() {
    // A short output beside the bottom of a tall one.
    let from = rect(0, 0, 1080, 400);
    let candidates = [
      tiled(1, rect(1080, 1200, 1280, 360)),
      tiled(2, rect(1080, 1560, 1280, 360)),
    ];
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(1))
    );
  }

  #[test]
  fn tiles_win_over_floating_windows_and_floating_ones_follow() {
    let from = rect(0, 0, 1920, 1080);
    let candidates = [
      floating(1, rect(1930, 100, 400, 300)),
      tiled(2, rect(2500, 0, 700, 720)),
    ];
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(2))
    );
    let candidates = [
      floating(1, rect(2600, 100, 400, 300)),
      floating(2, rect(2000, 900, 400, 300)),
      floating(3, rect(2000, 100, 400, 300)),
    ];
    // 2 and 3 are equally near; 3 overlaps the source more.
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(3))
    );
  }

  #[test]
  fn a_fullscreen_window_takes_the_focus_over_what_it_covers() {
    let from = rect(0, 0, 1920, 1080);
    let mut covering = tiled(5, rect(1920, 0, 1280, 720));
    covering.fullscreen = true;
    let candidates = [tiled(1, rect(1920, 0, 640, 720)), covering];
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(5))
    );
  }

  #[test]
  fn a_floating_window_reaching_back_counts_as_touching() {
    let from = rect(0, 0, 1920, 1080);
    let candidates = [
      floating(1, rect(1800, 500, 400, 300)),
      tiled(2, rect(1920, 0, 1280, 720)),
    ];
    // Tiles first, even when a floating window is nearer.
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(2))
    );
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates[..1], false),
      Some(WindowId(1))
    );
    // On the source's own output it must lie wholly beyond.
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates[..1], true),
      None
    );
  }

  #[test]
  fn no_candidates_choose_nothing() {
    assert_eq!(
      nearest_window(rect(0, 0, 10, 10), Direction::Left, &[], false),
      None
    );
  }

  #[test]
  fn ties_go_to_the_lower_id() {
    let from = rect(0, 0, 100, 100);
    let candidates = [
      tiled(7, rect(100, 0, 100, 100)),
      tiled(3, rect(100, 0, 100, 100)),
    ];
    assert_eq!(
      nearest_window(from, Direction::Right, &candidates, false),
      Some(WindowId(3))
    );
  }
}
