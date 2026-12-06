//! Clicks on popups: a popup without an explicit grab, such as Firefox's
//! context menu, leaves the keyboard on its window, or Firefox closes the
//! menu at the press and the release chooses nothing; a popup that asked
//! for a grab takes the keyboard.

use wayland_client::{
  Proxy,
  backend::ObjectId,
  protocol::{wl_pointer, wl_seat::WlSeat},
};
use wayland_protocols::xdg::shell::client::xdg_positioner::{Anchor, Gravity};

use crate::{test_client::TestClient, tests::test_compositor};

const BTN_LEFT: u32 = 0x110;

/// What the client got from a click on its popup.
struct Clicked {
  /// The popup's surface.
  popup: ObjectId,
  /// The keyboard events since the popup mapped.
  keyboard: Vec<String>,
  /// The surfaces the keyboard entered since then.
  entered: Vec<ObjectId>,
  /// The surface the pointer entered first.
  pointer_entered: Option<ObjectId>,
  /// How many button events the pointer sent.
  buttons: usize,
}

/// Opens a 100x80 popup 20, 20 into a focused 400x300 window, asking for
/// an explicit grab if `grab`, and clicks its middle.
fn click_popup(grab: bool) -> Clicked {
  let (mut compositor, path) = test_compositor();
  let mut app = TestClient::connect(&mut compositor, &path);
  let seat = app.bind::<WlSeat>(5);
  let _keyboard = seat.get_keyboard(&app.handle, ());
  let _pointer = seat.get_pointer(&app.handle, ());
  let window = app.toplevel(&mut compositor, "browser");
  app.attach_buffer(&mut compositor, &window.surface, 400, 300);
  let browser = compositor.focused_window().expect("the browser has focus");
  let (surface, popup) = app.popup(&mut compositor, &window, |positioner| {
    positioner.set_size(100, 80);
    positioner.set_anchor_rect(20, 20, 1, 1);
    positioner.set_anchor(Anchor::TopLeft);
    positioner.set_gravity(Gravity::BottomRight);
  });
  if grab {
    popup.grab(&seat, 0);
  }
  app.attach_buffer(&mut compositor, &surface, 100, 80);
  app.events.keyboard.clear();
  app.events.keyboard_entered.clear();
  app.events.pointer.clear();

  let geometry = compositor
    .core()
    .window_layout(browser)
    .expect("the browser is laid out")
    .geometry;
  let (x, y) = (f64::from(geometry.x) + 70.0, f64::from(geometry.y) + 60.0);
  super::pointer_motion(&mut compositor.state, x, y);
  super::pointer_button(&mut compositor.state, BTN_LEFT, true);
  super::pointer_button(&mut compositor.state, BTN_LEFT, false);
  app.roundtrip(&mut compositor);
  let pointer = &app.events.pointer;
  let clicked = Clicked {
    popup: surface.id(),
    keyboard: app.events.keyboard.clone(),
    entered: app.events.keyboard_entered.clone(),
    pointer_entered: pointer.iter().find_map(|event| match event {
      wl_pointer::Event::Enter { surface, .. } => Some(surface.id()),
      _ => None,
    }),
    buttons: pointer
      .iter()
      .filter(|event| matches!(event, wl_pointer::Event::Button { .. }))
      .count(),
  };
  drop(app);
  let _ = std::fs::remove_file(path);
  clicked
}

#[test]
fn a_click_on_a_popup_without_a_grab_keeps_the_keyboard_on_its_window() {
  let clicked = click_popup(false);
  assert!(
    clicked.keyboard.is_empty(),
    "no leave, enter or other keyboard event: {:?}",
    clicked.keyboard
  );
  assert_eq!(
    clicked.pointer_entered,
    Some(clicked.popup),
    "the pointer is on the popup"
  );
  assert_eq!(clicked.buttons, 2, "the press and the release reach it");
}

#[test]
fn a_click_on_a_grabbing_popup_gives_it_the_keyboard() {
  let clicked = click_popup(true);
  assert_eq!(clicked.keyboard, ["leave", "enter []"]);
  assert_eq!(clicked.entered, [clicked.popup]);
}
