//! Clicks inside a window's subsurface: the pointer enters the subsurface
//! and the keyboard stays on the window's own surface, as Firefox needs
//! for the dropdowns and extension menus it draws as subsurfaces.

use wayland_client::{
  Proxy,
  protocol::{wl_pointer, wl_seat::WlSeat},
};

use crate::{test_client::TestClient, tests::test_compositor};

const BTN_LEFT: u32 = 0x110;

#[test]
fn a_click_in_a_subsurface_keeps_the_keyboard_on_the_window() {
  let (mut compositor, path) = test_compositor();
  let mut app = TestClient::connect(&mut compositor, &path);
  let seat = app.bind::<WlSeat>(5);
  let _keyboard = seat.get_keyboard(&app.handle, ());
  let _pointer = seat.get_pointer(&app.handle, ());
  let window = app.toplevel(&mut compositor, "browser");
  app.attach_buffer(&mut compositor, &window.surface, 400, 300);
  let browser = compositor.focused_window().expect("the browser has focus");
  let (dropdown, _subsurface) =
    app.subsurface(&mut compositor, &window.surface, (20, 30), (60, 40));
  // Another window takes the focus, so that the click moves it back.
  let mut other = TestClient::connect(&mut compositor, &path);
  let other_window = other.toplevel(&mut compositor, "other");
  other.attach_buffer(&mut compositor, &other_window.surface, 64, 64);
  assert_ne!(compositor.focused_window(), Some(browser));
  app.roundtrip(&mut compositor);
  app.events.keyboard.clear();
  app.events.keyboard_entered.clear();
  app.events.pointer.clear();

  let geometry = compositor
    .core()
    .window_layout(browser)
    .expect("the browser is laid out")
    .geometry;
  let (x, y) = (f64::from(geometry.x) + 50.0, f64::from(geometry.y) + 50.0);
  super::pointer_motion(&mut compositor.state, x, y);
  super::pointer_button(&mut compositor.state, BTN_LEFT, true);
  super::pointer_button(&mut compositor.state, BTN_LEFT, false);
  app.roundtrip(&mut compositor);

  assert_eq!(compositor.focused_window(), Some(browser));
  assert_eq!(
    app.events.keyboard_entered,
    [window.surface.id()],
    "the keyboard enters the window's surface, not the subsurface: {:?}",
    app.events.keyboard
  );
  assert!(!app.events.keyboard.iter().any(|event| event == "leave"));
  let entered = app
    .events
    .pointer
    .iter()
    .filter_map(|event| match event {
      wl_pointer::Event::Enter { surface, .. } => Some(surface.id()),
      _ => None,
    })
    .collect::<Vec<_>>();
  assert_eq!(entered.last(), Some(&dropdown.id()), "the pointer is on it");
  let buttons = app
    .events
    .pointer
    .iter()
    .filter(|event| matches!(event, wl_pointer::Event::Button { .. }))
    .count();
  assert_eq!(buttons, 2, "the subsurface's client gets the click");

  // A second click inside it sends no keyboard events at all.
  app.events.keyboard.clear();
  super::pointer_button(&mut compositor.state, BTN_LEFT, true);
  super::pointer_button(&mut compositor.state, BTN_LEFT, false);
  app.roundtrip(&mut compositor);
  assert_eq!(app.events.keyboard, Vec::<String>::new());
  let _ = std::fs::remove_file(path);
}
