//! Pointer drags: moving and resizing windows, grid snapping and
//! workspace switching while dragging, and window rotation.

use std::{collections::HashMap, error::Error, time::Instant};

use shingle::Direction;
use shingle_core::WindowId as TileWindowId;
use shingle_render::{
  GpuTexture, PreviewDirection, Projection, RenderRect, RenderTile,
  split_preview, srgb_fill,
};

use super::Frontend;
use crate::{
  drag_effects::{self, Area, Goals, Lift},
  render_target::RenderTarget,
};

/// Texels a logical pixel of the outline's and the shadow's masks, so that
/// they stay smooth on outputs scaled up to twice.
const MASK_SCALE: u32 = 2;

/// Whether a move drag of a window in `state` holds it in place until
/// the pointer has gone the snap-off threshold: Wayfire holds a view
/// that is fullscreen or has tiled edges, as simple-tile's tiles, grid
/// slots and maximized views have.
fn held_in_place(state: &shingle_core::LeafState) -> bool {
  state.fullscreen
    || state.maximized
    || state.snapped.is_some()
    || state.tiled_edges != 0
}

/// The layout a drop of `source` on a candidate would give
/// ([`Frontend::drop_candidate`]).
pub(super) struct DropRoom {
  source: TileWindowId,
  candidate: (TileWindowId, Direction),
  /// Each window whose tile the drop would move: its layout geometry now
  /// and after the drop.
  moves: HashMap<TileWindowId, (shingle_core::Rect, shingle_core::Rect)>,
}

/// The masks the drop target's outline and the lifted window's shadow
/// are drawn with, made when first needed.
#[derive(Default)]
pub(super) struct DragMasks {
  fill: Option<GpuTexture>,
  ring: Option<(u32, GpuTexture)>,
  shadow: Option<(u32, GpuTexture)>,
}

impl DragMasks {
  /// The shadow tiles of a window drawn as `draw` says, below it.
  pub(super) fn shadow_tiles(&self, draw: &DragDraw) -> Vec<RenderTile<'_>> {
    let (Some((area, alpha)), Some((reach, texture))) =
      (draw.shadow, &self.shadow)
    else {
      return Vec::new();
    };
    let mut tiles = drag_effects::nine_slice(
      area,
      f64::from(2 * reach),
      texture,
      [0.0, 0.0, 0.0, alpha as f32],
    );
    for tile in &mut tiles {
      tile.projection = draw.projection;
    }
    tiles
  }

  /// The drop target's outline as it glides, `shown` at an area and an
  /// opacity: a faint fill and a rounded border, in `colours` as
  /// [`Frontend::drop_colours`] gives them.
  pub(super) fn outline_tiles(
    &self,
    shown: Option<(Area, f64)>,
    (base, border, width): ([f64; 4], [f64; 4], u32),
  ) -> Vec<RenderTile<'_>> {
    let Some((area, alpha)) = shown else {
      return Vec::new();
    };
    let faded = |color: [f64; 4]| srgb_fill(color).map(|c| c * alpha as f32);
    let mut fill = base;
    fill[3] *= drag_effects::FILL_SHARE;
    let corner = f64::from(drag_effects::OUTLINE_RADIUS);
    let mut tiles = Vec::new();
    if let Some(texture) = &self.fill {
      tiles.extend(drag_effects::nine_slice(
        area,
        corner,
        texture,
        faded(fill),
      ));
    }
    if width > 0
      && let Some((_, texture)) = &self.ring
    {
      tiles.extend(drag_effects::nine_slice(
        area,
        corner,
        texture,
        faded(border),
      ));
    }
    tiles
  }

  /// Makes the masks for a border `border` and a shadow `reach` logical
  /// pixels wide, unless made already.
  fn prepare(
    &mut self,
    renderer: &dyn RenderTarget,
    border: u32,
    reach: u32,
  ) -> Result<(), Box<dyn Error>> {
    let upload =
      |(side, rgba): (u32, Vec<u8>)| renderer.create_texture(side, side, &rgba);
    if self.fill.is_none() {
      self.fill = Some(upload(drag_effects::fill_mask(
        drag_effects::OUTLINE_RADIUS * MASK_SCALE,
      ))?);
    }
    if border > 0
      && self.ring.as_ref().is_none_or(|(width, _)| *width != border)
    {
      let mask = drag_effects::ring_mask(
        drag_effects::OUTLINE_RADIUS * MASK_SCALE,
        border * MASK_SCALE,
      );
      self.ring = Some((border, upload(mask)?));
    }
    if reach > 0 && self.shadow.as_ref().is_none_or(|(made, _)| *made != reach)
    {
      let mask = drag_effects::shadow_mask(2 * reach * MASK_SCALE);
      self.shadow = Some((reach, upload(mask)?));
    }
    Ok(())
  }
}

/// How one window is drawn away from its place during or after a drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct DragDraw {
  /// Its visible geometry, where it is.
  pub(super) from: RenderRect,
  /// Where it is drawn.
  pub(super) to: RenderRect,
  /// Its tilt.
  pub(super) projection: Option<Projection>,
  /// Its shadow and the shadow's opacity.
  pub(super) shadow: Option<(Area, f64)>,
  /// Whether it is the lifted window, drawn above the others.
  pub(super) lifted: bool,
}

fn render_rect(rect: shingle_core::Rect) -> RenderRect {
  RenderRect {
    x: rect.x,
    y: rect.y,
    width: rect.width,
    height: rect.height,
  }
}

/// `area` carried along when `from` becomes `to`.
fn map_area(
  area: Area,
  from: shingle_core::Rect,
  to: shingle_core::Rect,
) -> Area {
  let (from, to) = (Area::of(render_rect(from)), Area::of(render_rect(to)));
  if from.width <= 0.0 || from.height <= 0.0 {
    return area;
  }
  let scale_x = to.width / from.width;
  let scale_y = to.height / from.height;
  Area {
    x: to.x + (area.x - from.x) * scale_x,
    y: to.y + (area.y - from.y) * scale_y,
    width: area.width * scale_x,
    height: area.height * scale_y,
  }
}

pub(super) enum DragState {
  Move {
    source: TileWindowId,
    last_x: f64,
    last_y: f64,
    snap_off_origin: Option<(f64, f64)>,
  },
  Resize {
    window: TileWindowId,
    horizontal: Option<Direction>,
    vertical: Option<Direction>,
    last_x: f64,
    last_y: f64,
    aspect: Option<(f64, f64, shingle_core::Rect)>,
    /// Whether a resize of this drag failed and was logged: a tile with
    /// no neighbour on the dragged side fails at every motion, and is
    /// logged once ([`report_resize_failure`]).
    failed: bool,
  },
}

/// Logs a failed resize of a drag unless one of the same drag was logged
/// already, as `failed` says; returns whether it logged. Wayfire's
/// simple-tile ignores a resize towards a side without a neighbour
/// (wayfire:plugins/tile/tree-controller.cpp, `find_resizing_pair` and
/// `input_motion`), which Shingle's core reports as an error.
pub(super) fn report_resize_failure(
  failed: &mut bool,
  error: &dyn std::fmt::Display,
) -> bool {
  if std::mem::replace(failed, true) {
    return false;
  }
  shingle::report!("shingle: pointer resize failed: {error}");
  true
}

#[derive(Clone, Copy)]
pub(super) struct RotationDrag {
  pub(super) window: TileWindowId,
  pub(super) last_x: f64,
  pub(super) last_y: f64,
}

impl Frontend {
  /// Ends a move or resize drag where the window currently is, without the
  /// drop, swap or snap a button release would perform.
  pub(super) fn abandon_drag(&mut self) {
    if self.drag.take().is_none() {
      return;
    }
    self.release_lift();
    self.drop_slot = None;
    self.drop_preview = None;
    self.drop_candidate = None;
    self.drop_room = None;
    self.workspace_switch_started = None;
    self.save();
  }

  pub(super) fn window_geometry(
    &self,
    window: TileWindowId,
  ) -> Option<shingle_core::Rect> {
    self
      .compositor
      .core()
      .window_layout(window)
      .map(|layout| layout.geometry)
      .ok()
      .or_else(|| {
        self
          .compositor
          .core()
          .window_info(window)
          .ok()
          .and_then(|info| info.state.floating)
      })
  }

  /// Ends a move drag of `source` that dropped on no other window: a
  /// window dropped on another output than its own joins that output's
  /// set, as Wayfire's move plugin moves a view to the output a drag ends
  /// on. A floating window stays where the pointer put it; a tiled one is
  /// appended to the target tree.
  pub(super) fn drop_on_output(
    &mut self,
    source: TileWindowId,
    floating: bool,
  ) {
    let Some(output) =
      self.compositor.output_at(self.pointer_x, self.pointer_y)
    else {
      return;
    };
    let own = self
      .compositor
      .core()
      .window_info(source)
      .ok()
      .and_then(|info| self.compositor.core().wset(info.wset).ok())
      .and_then(|wset| wset.output);
    if own.as_ref().map(shingle_core::OutputId::as_str) == Some(output.name()) {
      return;
    }
    let geometry = if floating {
      shingle::MoveGeometry::Keep
    } else {
      shingle::MoveGeometry::Scale
    };
    if let Err(error) = self
      .compositor
      .move_window_to_output(source, &output, geometry)
    {
      shingle::report!(
        "shingle: dropping on {} failed: {error}",
        output.name()
      );
    }
  }

  /// Makes the output under the pointer active while a move drag crosses
  /// into it, as Wayfire's move plugin focuses the output a drag enters.
  fn follow_drag_output(&mut self) {
    if let Some(output) =
      self.compositor.output_at(self.pointer_x, self.pointer_y)
      && output != self.compositor.active_output()
    {
      self.compositor.focus_output(&output);
    }
  }

  pub(super) fn drop_direction(&self, target: TileWindowId) -> Direction {
    let Some(geometry) = self.window_geometry(target) else {
      return Direction::Right;
    };
    let center_x = geometry.x as f64 + geometry.width as f64 / 2.0;
    let center_y = geometry.y as f64 + geometry.height as f64 / 2.0;
    let dx = (self.pointer_x - center_x) / geometry.width.max(1) as f64;
    let dy = (self.pointer_y - center_y) / geometry.height.max(1) as f64;
    if dx.abs() > dy.abs() {
      if dx < 0.0 {
        Direction::Left
      } else {
        Direction::Right
      }
    } else if dy < 0.0 {
      Direction::Up
    } else {
      Direction::Down
    }
  }

  pub(super) fn rotate_pointer(&mut self, x: f64, y: f64) {
    let Some(mut drag) = self.rotation_drag else {
      return;
    };
    let Some(geometry) = self.window_geometry(drag.window) else {
      self.rotation_drag = None;
      return;
    };
    let center_x = f64::from(geometry.x) + f64::from(geometry.width) / 2.0;
    let center_y = f64::from(geometry.y) + f64::from(geometry.height) / 2.0;
    let old = (drag.last_x - center_x, drag.last_y - center_y);
    let new = (x - center_x, y - center_y);
    let old_length = old.0.hypot(old.1);
    let new_length = new.0.hypot(new.1);
    if new_length <= self.wrot_reset_radius {
      self.rotations.remove(&drag.window);
    } else if old_length > 0.0 && new_length > 0.0 {
      let cross = old.0 * new.1 - new.0 * old.1;
      let delta = (cross / (old_length * new_length)).clamp(-1.0, 1.0).asin();
      let angle =
        self.rotations.get(&drag.window).copied().unwrap_or(0.0) - delta as f32;
      self.rotations.insert(drag.window, angle);
    }
    drag.last_x = x;
    drag.last_y = y;
    self.rotation_drag = Some(drag);
    self.request_redraw();
  }

  pub(super) fn update_workspace_switch_timer(&mut self) {
    let direction = if self.workspace_switch_after.is_some()
      && matches!(self.drag, Some(DragState::Move { .. }))
    {
      self.compositor.workspace_drag_direction_at(
        self.pointer_x,
        self.pointer_y,
        self.snap_threshold,
        self.quarter_snap_threshold,
      )
    } else {
      None
    };
    match direction {
      Some((dx, dy)) => {
        if self
          .workspace_switch_started
          .is_none_or(|(old_dx, old_dy, _)| (old_dx, old_dy) != (dx, dy))
        {
          self.workspace_switch_started = Some((dx, dy, Instant::now()));
        }
      }
      None => self.workspace_switch_started = None,
    }
  }

  /// When a window dragged to an edge switches the workspace
  /// ([`Frontend::process_workspace_switch_timeout`]), for the loop's
  /// sleep ([`Frontend::next_deadline`]).
  pub(super) fn workspace_switch_deadline(&self) -> Option<Instant> {
    let (_, _, started) = self.workspace_switch_started?;
    Some(started + self.workspace_switch_after?)
  }

  pub(super) fn process_workspace_switch_timeout(&mut self) {
    let Some((dx, dy, started)) = self.workspace_switch_started else {
      return;
    };
    let Some(delay) = self.workspace_switch_after else {
      return;
    };
    if started.elapsed() < delay {
      return;
    }
    self.workspace_switch_started = None;
    let Some(source) = (match self.drag {
      Some(DragState::Move { source, .. }) => Some(source),
      _ => None,
    }) else {
      return;
    };
    let result = (|| {
      let current = self.compositor.current_workspace_index()?;
      let (width, height) = self.compositor.workspace_grid_dimensions();
      let x = current as i64 % i64::from(width) + i64::from(dx);
      let y = current as i64 / i64::from(width) + i64::from(dy);
      if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
        return Ok(());
      }
      let target = (y * i64::from(width) + x) as usize;
      self.compositor.move_window_to_workspace(source, target)?;
      self.compositor.switch_workspace(target)
    })();
    if let Err(error) = result {
      shingle::report!("shingle: drag workspace switch failed: {error}");
    }
    self.save();
    self.update_drop_preview(source);
  }

  pub(super) fn update_drop_preview(&mut self, source: TileWindowId) {
    self.update_workspace_switch_timer();
    self.drop_preview = None;
    self.drop_slot = None;
    self.drop_candidate = None;
    self.find_drop_preview(source);
    self.update_drop_room(source);
  }

  /// [`Frontend::update_drop_preview`] without the tiles making room.
  fn find_drop_preview(&mut self, source: TileWindowId) {
    if self.grid_snap
      && let Some(slot) = self.compositor.grid_slot_at(
        self.pointer_x,
        self.pointer_y,
        self.snap_threshold,
        self.quarter_snap_threshold,
      )
    {
      self.drop_slot = Some(slot);
      if let Some(geometry) = self.compositor.snap_geometry(slot) {
        self.drop_preview_snaps = true;
        self.drop_preview = Some(RenderRect {
          x: geometry.x,
          y: geometry.y,
          width: geometry.width,
          height: geometry.height,
        });
      }
      return;
    }
    if self
      .compositor
      .core()
      .window_info(source)
      .is_ok_and(|info| info.state.floating.is_some())
    {
      return;
    }
    let Some(target) = self.compositor.focus_at(self.pointer_x, self.pointer_y)
    else {
      return;
    };
    if target == source {
      return;
    }
    let direction = match self.drop_direction(target) {
      Direction::Left => PreviewDirection::Left,
      Direction::Right => PreviewDirection::Right,
      Direction::Up => PreviewDirection::Up,
      Direction::Down => PreviewDirection::Down,
    };
    self.drop_candidate = Some((target, self.drop_direction(target)));
    if let Some(geometry) = self.window_geometry(target) {
      self.drop_preview_snaps = false;
      self.drop_preview = Some(split_preview(
        RenderRect {
          x: geometry.x,
          y: geometry.y,
          width: geometry.width,
          height: geometry.height,
        },
        direction,
      ));
    }
  }

  pub(super) fn move_drag(&mut self, x: f64, y: f64) {
    let (source, released, moved) = {
      let Some(DragState::Move {
        source,
        last_x,
        last_y,
        snap_off_origin,
      }) = &mut self.drag
      else {
        return;
      };
      let mut released = None;
      let (dx, dy) = if let Some((origin_x, origin_y)) = *snap_off_origin {
        if (x - origin_x).hypot(y - origin_y)
          >= f64::from(self.snap_off_threshold)
        {
          *snap_off_origin = None;
          released = Some((origin_x, origin_y));
          ((x - origin_x).round() as i32, (y - origin_y).round() as i32)
        } else {
          (0, 0)
        }
      } else {
        ((x - *last_x).round() as i32, (y - *last_y).round() as i32)
      };
      if released.is_some()
        && let Err(error) = self.compositor.restore_snapped(*source)
      {
        shingle::report!("shingle: snap-off failed: {error}");
      }
      let moved = if snap_off_origin.is_some() {
        false
      } else {
        match self.compositor.move_floating_group(
          *source,
          dx,
          dy,
          self.join_views,
        ) {
          Ok(changed) => changed,
          Err(error) => {
            shingle::report!("shingle: pointer move failed: {error}");
            false
          }
        }
      };
      *last_x = x;
      *last_y = y;
      (*source, released, moved)
    };
    let changed = released.is_some() || moved;
    // Snapped off: it lifts from where it was grabbed.
    if let Some(grab) = released {
      self.lift(source, grab);
    }
    self.follow_drag_output();
    self.update_drop_preview(source);
    if changed {
      self.save();
    }
    // The lifted window is drawn where the pointer is, on any output.
    if self.drag_effects.lift.is_some() {
      self.request_redraw();
    }
  }

  pub(super) fn resize_drag(&mut self, x: f64, y: f64) {
    let Some(DragState::Resize {
      window,
      horizontal,
      vertical,
      last_x,
      last_y,
      aspect,
      failed,
    }) = &mut self.drag
    else {
      return;
    };
    if let Some((start_x, start_y, original)) = *aspect {
      let dx = (x - start_x).round() as i32;
      let dy = (y - start_y).round() as i32;
      if let Err(error) = self.compositor.resize_floating_from(
        *window,
        *horizontal,
        *vertical,
        original,
        dx,
        dy,
      ) {
        report_resize_failure(failed, &error);
      }
    } else {
      let dx = (x - *last_x).round() as i32;
      let dy = (y - *last_y).round() as i32;
      // A floating window's edge follows the pointer's motion, while a
      // tile grows by a positive delta towards `direction`, so dragging a
      // tile's left or top edge left or up grows it.
      let tiled = self
        .compositor
        .core()
        .window_info(*window)
        .is_ok_and(|info| info.state.floating.is_none());
      for (direction, motion) in [(*horizontal, dx), (*vertical, dy)] {
        let delta = match direction {
          Some(Direction::Left | Direction::Up) if tiled => -motion,
          _ => motion,
        };
        if let Some(direction) = direction
          && delta != 0
          && let Err(error) = self.compositor.resize_window(
            *window,
            direction,
            delta,
            self.minimum_extent,
          )
        {
          report_resize_failure(failed, &error);
        }
      }
    }
    *last_x = x;
    *last_y = y;
    self.save();
  }
}

impl Frontend {
  /// Starts a move drag of `window` from the pointer. A tiled, snapped,
  /// maximized or fullscreen window is held in place until the pointer
  /// has gone `snap_off_threshold` pixels, as Wayfire's move plugin holds
  /// a view with tiled edges or fullscreen
  /// (wayfire:plugins/single_plugins/move.cpp, `initiate`, and
  /// plugins/common/move-drag-interface.cpp, `handle_motion`). Firefox
  /// asks to move on the first motion after a press in its tab bar, so a
  /// click there that moved a pixel lifted the whole tile until the
  /// release (the operator's session, 2026-12-10). The drag effects lift
  /// the window once it follows the pointer.
  pub(super) fn begin_move(&mut self, window: TileWindowId) {
    let info = self.compositor.core().window_info(window).ok();
    let floating = info.as_ref().and_then(|info| info.state.floating);
    let held = self.enable_snap_off
      && info.as_ref().is_some_and(|info| held_in_place(&info.state));
    self.drag = Some(DragState::Move {
      source: window,
      last_x: self.pointer_x,
      last_y: self.pointer_y,
      snap_off_origin: held.then_some((self.pointer_x, self.pointer_y)),
    });
    self.drag_origin = floating;
    self.drag_cancelled = false;
    self.drop_candidate = None;
    self.drop_room = None;
    if !held {
      self.lift(window, (self.pointer_x, self.pointer_y));
    }
  }

  /// Lifts `window`, grabbed at `grab`, when the drag effects are on.
  fn lift(&mut self, window: TileWindowId, grab: (f64, f64)) {
    if !self.drag_effects_config.enabled {
      return;
    }
    let tiled = self
      .compositor
      .core()
      .window_info(window)
      .is_ok_and(|info| info.state.floating.is_none());
    self.drag_effects.lift = Some(Lift::new(window, grab, tiled));
    self.request_redraw();
  }

  /// The visible geometry of `window`, as the drag effects move it.
  fn home_area(&self, window: TileWindowId) -> Option<Area> {
    self
      .compositor
      .window_geometry(window)
      .map(|rect| Area::of(render_rect(rect)))
  }

  /// Lets the lifted window go from where it is drawn now, to fly to its
  /// place. Call it before the drop changes the layout.
  pub(super) fn release_lift(&mut self) {
    let pointer = (self.pointer_x, self.pointer_y);
    let Some(window) = self.drag_effects.lift.map(|lift| lift.window) else {
      return;
    };
    let Some(home) = self.home_area(window) else {
      self.drag_effects.lift = None;
      return;
    };
    let config = self.drag_effects_config;
    if let Some(lift) = &mut self.drag_effects.lift {
      let drawn = lift.look(&config, pointer, home).area;
      lift.release(drawn);
    }
    self.request_redraw();
  }

  /// Cancels a move drag, as Esc does with the drag effects on: the
  /// window flies back, a floating one to where the drag started, and
  /// the button's release does nothing. Returns whether there was one.
  pub(super) fn cancel_move_drag(&mut self) -> bool {
    if !self.drag_effects_config.enabled {
      return false;
    }
    let Some(DragState::Move { source, .. }) = self.drag else {
      return false;
    };
    self.release_lift();
    self.drag = None;
    self.drop_slot = None;
    self.drop_preview = None;
    self.drop_candidate = None;
    self.drop_room = None;
    self.workspace_switch_started = None;
    if let Some(origin) = self.drag_origin.take()
      && let Some(now) = self
        .compositor
        .core()
        .window_info(source)
        .ok()
        .and_then(|info| info.state.floating)
      && let Err(error) = self.compositor.move_floating_group(
        source,
        origin.x.saturating_sub(now.x),
        origin.y.saturating_sub(now.y),
        self.join_views,
      )
    {
      shingle::report!("shingle: cancelling the move failed: {error}");
    }
    self.drag_cancelled = true;
    self.save();
    true
  }

  /// Works out where a drop of `source` on the current candidate would
  /// put each tile, unless known already, for the tiles to make room.
  /// A clone of the core takes the drop, so that the layout is the one
  /// the drop will give.
  fn update_drop_room(&mut self, source: TileWindowId) {
    if !self.drag_effects_config.enabled {
      self.drop_room = None;
      return;
    }
    let Some(candidate) = self.drop_candidate else {
      self.drop_room = None;
      return;
    };
    let core = self.compositor.core();
    let fresh = self.drop_room.as_ref().is_some_and(|room| {
      room.source == source
        && room.candidate == candidate
        && room.moves.iter().all(|(window, (before, _))| {
          core
            .window_layout(*window)
            .is_ok_and(|layout| layout.geometry == *before)
        })
    });
    if fresh {
      return;
    }
    let mut preview = core.clone();
    if preview
      .drop_window(source, candidate.0, candidate.1)
      .is_err()
    {
      self.drop_room = None;
      return;
    }
    let moves = core
      .window_ids()
      .filter(|window| *window != source)
      .filter_map(|window| {
        let before = core.window_layout(window).ok()?.geometry;
        let after = preview.window_layout(window).ok()?.geometry;
        (before != after).then_some((window, (before, after)))
      })
      .collect();
    self.drop_room = Some(DropRoom {
      source,
      candidate,
      moves,
    });
  }

  /// Advances the drag effects' springs to `now`, the frame time, and
  /// notes whether they still move.
  pub(super) fn advance_drag_effects(&mut self, now: Instant) {
    if !self.drag_effects_config.enabled {
      self.drag_effects = Default::default();
      self.drag_effects_moving = false;
      return;
    }
    let moving_drag = matches!(self.drag, Some(DragState::Move { .. }));
    if !moving_drag && !self.drag_effects.active() {
      self.drag_effects_moving = false;
      return;
    }
    let lifted = self.drag_effects.lift.map(|lift| lift.window);
    let target = self
      .drop_preview
      .filter(|_| moving_drag)
      .map(drag_effects::outline_area);
    let moves = self
      .drop_room
      .as_ref()
      .filter(|room| moving_drag && Some(room.candidate) == self.drop_candidate)
      .map(|room| &room.moves);
    let mut windows =
      self.drag_effects.room.keys().copied().collect::<Vec<_>>();
    windows.extend(moves.into_iter().flat_map(|moves| moves.keys().copied()));
    let room = windows
      .into_iter()
      .filter(|window| Some(*window) != lifted)
      .filter_map(|window| {
        let place = self.home_area(window)?;
        let goal = moves
          .and_then(|moves| moves.get(&window))
          .map_or(place, |(before, after)| map_area(place, *before, *after));
        Some((window, (place, goal)))
      })
      .collect();
    let goals = Goals {
      pointer: (self.pointer_x, self.pointer_y),
      home: lifted.and_then(|window| self.home_area(window)),
      target,
      room,
    };
    self.drag_effects_moving =
      self
        .drag_effects
        .advance(&self.drag_effects_config, now, &goals);
  }

  /// How each window the drag effects move is drawn at this frame.
  pub(super) fn drag_draws(&self) -> HashMap<TileWindowId, DragDraw> {
    let mut draws = HashMap::new();
    if !self.drag_effects_config.enabled {
      return draws;
    }
    for (window, rect) in &self.drag_effects.room {
      let Some(place) = self.compositor.window_geometry(*window) else {
        continue;
      };
      draws.insert(
        *window,
        DragDraw {
          from: render_rect(place),
          to: rect.area().rect(),
          projection: None,
          shadow: None,
          lifted: false,
        },
      );
    }
    if let Some(lift) = &self.drag_effects.lift
      && let Some(place) = self.compositor.window_geometry(lift.window)
    {
      let config = &self.drag_effects_config;
      let look = lift.look(
        config,
        (self.pointer_x, self.pointer_y),
        Area::of(render_rect(place)),
      );
      let to = look.area.rect();
      let shadow = (config.shadow > 0 && look.shadow > 0.0).then(|| {
        (
          drag_effects::shadow_area(look.area, config.shadow),
          look.shadow,
        )
      });
      draws.insert(
        lift.window,
        DragDraw {
          from: render_rect(place),
          to,
          projection: drag_effects::tilt_projection(to, &look),
          shadow,
          lifted: true,
        },
      );
    }
    draws
  }

  /// Makes the masks the drag effects draw with, while they show.
  pub(super) fn prepare_drag_masks(
    &mut self,
    renderer: &dyn RenderTarget,
  ) -> Result<(), Box<dyn Error>> {
    if !self.drag_effects_config.enabled || !self.drag_effects.active() {
      return Ok(());
    }
    let (_, _, border) = self.drop_colours();
    self
      .drag_masks
      .prepare(renderer, border, self.drag_effects_config.shadow)
  }

  /// The colours of the drop target: those of the plugin whose preview
  /// it is, its fill, border and border width.
  pub(super) fn drop_colours(&self) -> ([f64; 4], [f64; 4], u32) {
    if self.drop_preview_snaps {
      (
        self.snap_preview_base_color,
        self.snap_preview_border_color,
        self.snap_preview_border_width,
      )
    } else {
      (
        self.preview_base_color,
        self.preview_border_color,
        self.preview_border_width,
      )
    }
  }

  /// Whether the drag effects need another frame.
  pub(super) fn drag_effects_moving(&self) -> bool {
    self.drag_effects_moving
  }
}
