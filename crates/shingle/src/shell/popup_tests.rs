//! Popup placement by `xdg_positioner` rules: anchor, gravity, offset and
//! constraint adjustment ([`super::place_popup`]).

use shingle_core::Rect;
use wayland_protocols::xdg::shell::server::xdg_positioner::{
  Anchor, ConstraintAdjustment, Gravity,
};

use super::{Positioner, place_popup};

/// Firefox's tooltip rules: 86x35 below and right of the pointer at
/// (476, 22), 21 pixels down for the cursor, slid or flipped up.
fn tooltip() -> Positioner {
  Positioner {
    size: (86, 35),
    anchor_rect: Rect::new(476, 22, 1, 1),
    anchor: Anchor::BottomRight,
    gravity: Gravity::BottomRight,
    offset: (0, 21),
    adjustment: ConstraintAdjustment::SlideX
      | ConstraintAdjustment::SlideY
      | ConstraintAdjustment::FlipY,
    ..Positioner::new()
  }
}

#[test]
fn the_offset_moves_the_popup_from_its_anchor_point() {
  let bounds = Rect::new(0, 0, 1232, 672);
  assert_eq!(
    place_popup(&tooltip(), Some(bounds)),
    Rect::new(477, 44, 86, 35),
    "below the cursor, not on the pointer's tip"
  );
  assert_eq!(place_popup(&tooltip(), None), Rect::new(477, 44, 86, 35));
}

#[test]
fn anchor_and_gravity_none_centre_the_popup_on_the_anchor_rectangle() {
  let positioner = Positioner {
    size: (20, 10),
    anchor_rect: Rect::new(100, 100, 40, 40),
    ..Positioner::new()
  };
  assert_eq!(place_popup(&positioner, None), Rect::new(110, 115, 20, 10));
}

#[test]
fn a_popup_past_the_bottom_flips_above_its_anchor_with_the_offset_inverted() {
  let mut positioner = tooltip();
  positioner.anchor_rect = Rect::new(476, 640, 1, 1);
  let bounds = Rect::new(0, 0, 1232, 672);
  // Below it would end at 641 + 21 + 35 = 697; above it is at
  // 640 - 21 - 35.
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(477, 584, 86, 35)
  );
}

#[test]
fn a_flip_that_does_not_fit_either_slides_instead() {
  let mut positioner = tooltip();
  positioner.anchor_rect = Rect::new(476, 40, 1, 1);
  // 60 pixels high: neither below (41 + 21 + 35 = 97) nor above
  // (40 - 21 - 35 = -16) fits, so it slides up to end at the bottom.
  let bounds = Rect::new(0, 0, 1232, 60);
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(477, 25, 86, 35)
  );
}

#[test]
fn a_popup_past_the_right_edge_slides_left_when_allowed() {
  let mut positioner = tooltip();
  positioner.anchor_rect = Rect::new(1200, 22, 1, 1);
  let bounds = Rect::new(0, 0, 1232, 672);
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(1146, 44, 86, 35)
  );
}

#[test]
fn a_flip_x_moves_the_popup_to_the_left_of_its_anchor() {
  let positioner = Positioner {
    size: (100, 30),
    anchor_rect: Rect::new(1180, 10, 20, 20),
    anchor: Anchor::Right,
    gravity: Gravity::Right,
    offset: (4, 0),
    adjustment: ConstraintAdjustment::FlipX,
    ..Positioner::new()
  };
  let bounds = Rect::new(0, 0, 1232, 672);
  // Right of it, it would end at 1200 + 4 + 100; flipped, it is left of
  // the anchor rectangle, the offset to the left too.
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(1076, 5, 100, 30)
  );
}

#[test]
fn without_a_constraint_adjustment_the_popup_stays_where_it_was_put() {
  let mut positioner = tooltip();
  positioner.adjustment = ConstraintAdjustment::empty();
  positioner.anchor_rect = Rect::new(1200, 650, 1, 1);
  let bounds = Rect::new(0, 0, 1232, 672);
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(1201, 672, 86, 35)
  );
}

#[test]
fn bounds_left_and_above_the_parent_are_negative() {
  // The parent at (24, 24) on its output: the output starts at -24.
  let mut positioner = tooltip();
  positioner.anchor_rect = Rect::new(-20, 0, 1, 1);
  positioner.gravity = Gravity::BottomLeft;
  positioner.anchor = Anchor::BottomLeft;
  let bounds = Rect::new(-24, -24, 1280, 720);
  assert_eq!(
    place_popup(&positioner, Some(bounds)),
    Rect::new(-24, 22, 86, 35),
    "slid right onto the output"
  );
}
