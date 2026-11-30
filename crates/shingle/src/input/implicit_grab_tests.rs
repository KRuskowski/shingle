//! The implicit grab: while a button is held, the surface it was pressed
//! on keeps the pointer, as when dragging a scrollbar's handle past the
//! window's edge.

use wayland_client::{
  Proxy,
  protocol::{wl_pointer, wl_seat::WlSeat},
};

use crate::{test_client::TestClient, tests::test_compositor};

const BTN_LEFT: u32 = 0x110;

fn entered(
  events: &[wl_pointer::Event],
) -> Vec<wayland_client::backend::ObjectId> {
  events
    .iter()
    .filter_map(|event| match event {
      wl_pointer::Event::Enter { surface, .. } => Some(surface.id()),
      _ => None,
    })
    .collect()
}

fn count(events: &[wl_pointer::Event], motion: bool) -> usize {
  events
    .iter()
    .filter(|event| {
      if motion {
        matches!(event, wl_pointer::Event::Motion { .. })
      } else {
        matches!(event, wl_pointer::Event::Leave { .. })
      }
    })
    .count()
}

#[test]
fn a_held_button_keeps_the_pointer_on_the_surface_it_was_pressed_on() {
  let (mut compositor, path) = test_compositor();
  let mut left = TestClient::connect(&mut compositor, &path);
  let seat = left.bind::<WlSeat>(5);
  let _pointer = seat.get_pointer(&left.handle, ());
  let left_window = left.toplevel(&mut compositor, "scrolling");
  left.attach_buffer(&mut compositor, &left_window.surface, 400, 300);
  let mut right = TestClient::connect(&mut compositor, &path);
  let right_seat = right.bind::<WlSeat>(5);
  let _right_pointer = right_seat.get_pointer(&right.handle, ());
  let right_window = right.toplevel(&mut compositor, "beside");
  right.attach_buffer(&mut compositor, &right_window.surface, 400, 300);
  let mut rects = compositor
    .core()
    .window_ids()
    .filter_map(|window| compositor.core().window_layout(window).ok())
    .map(|layout| layout.geometry)
    .collect::<Vec<_>>();
  rects.sort_by_key(|rect| rect.x);
  let [a, b] = rects[..] else {
    panic!("two tiles: {rects:?}");
  };
  assert!(b.x >= a.x + a.width as i32, "side by side: {a:?} {b:?}");
  let inside_a = (f64::from(a.x) + 20.0, f64::from(a.y) + 20.0);
  let inside_b = (f64::from(b.x) + 20.0, f64::from(b.y) + 20.0);
  super::pointer_motion(&mut compositor.state, inside_a.0, inside_a.1);
  left.roundtrip(&mut compositor);
  right.roundtrip(&mut compositor);
  left.events.pointer.clear();
  right.events.pointer.clear();

  // Press in the left window and drag into the right one.
  super::pointer_button(&mut compositor.state, BTN_LEFT, true);
  super::pointer_motion(&mut compositor.state, inside_b.0, inside_b.1);
  super::pointer_motion(&mut compositor.state, inside_b.0 + 10.0, inside_b.1);
  left.roundtrip(&mut compositor);
  right.roundtrip(&mut compositor);
  assert_eq!(count(&left.events.pointer, false), 0, "no leave while held");
  assert_eq!(count(&left.events.pointer, true), 2, "motion goes on");
  assert!(entered(&right.events.pointer).is_empty(), "no enter beside");
  let last_x = left
    .events
    .pointer
    .iter()
    .rev()
    .find_map(|event| match event {
      wl_pointer::Event::Motion { surface_x, .. } => Some(*surface_x),
      _ => None,
    })
    .unwrap();
  assert!(last_x > f64::from(a.width), "beyond the window: {last_x}");

  // Releasing over the right window hands the pointer to it.
  super::pointer_button(&mut compositor.state, BTN_LEFT, false);
  left.roundtrip(&mut compositor);
  right.roundtrip(&mut compositor);
  assert!(
    left
      .events
      .pointer
      .iter()
      .any(|event| matches!(event, wl_pointer::Event::Button { .. })),
    "the release goes to the left window"
  );
  assert_eq!(count(&left.events.pointer, false), 1, "then it leaves");
  assert_eq!(entered(&right.events.pointer), [right_window.surface.id()]);
  let _ = std::fs::remove_file(path);
}
