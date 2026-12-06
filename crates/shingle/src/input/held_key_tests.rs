//! Releases that a binding took (`Compositor::keyboard_key_taken`): the
//! client that was sent a key's press, or found the key in an `enter`,
//! gets its release, and no later `enter` lists it.

use wayland_client::protocol::wl_seat::WlSeat;

use crate::{
  Compositor, InputDeviceId, InputDeviceInfo, InputDeviceKind,
  test_client::TestClient, tests::test_compositor,
};

const KEY_E: u32 = 18;
const KEY_LEFTMETA: u32 = 125;

fn keyboard_device(compositor: &mut Compositor, name: &str) -> InputDeviceId {
  compositor.add_input_device(InputDeviceInfo {
    name: name.into(),
    vendor: None,
    product: None,
    kind: InputDeviceKind::Keyboard,
  })
}

/// A client with a keyboard and a mapped window, its events so far
/// dropped.
fn client_with_window(
  compositor: &mut Compositor,
  path: &std::path::Path,
  title: &str,
) -> TestClient {
  let mut client = TestClient::connect(compositor, path);
  let seat = client.bind::<WlSeat>(5);
  let _keyboard = seat.get_keyboard(&client.handle, ());
  let toplevel = client.toplevel(compositor, title);
  client.attach_buffer(compositor, &toplevel.surface, 8, 8);
  client.roundtrip(compositor);
  client.events.keyboard.clear();
  client
}

#[test]
fn a_taken_release_of_a_delivered_key_reaches_the_client_once() {
  let (mut compositor, path) = test_compositor();
  let mut client = client_with_window(&mut compositor, &path, "firefox");
  let device = keyboard_device(&mut compositor, "test keyboard");
  compositor.keyboard_key(device, KEY_LEFTMETA, true);
  // A binding took KEY_E's press and both releases, as Super+E into Expo.
  compositor.keyboard_key_taken(device, KEY_E);
  compositor.keyboard_key_taken(device, KEY_LEFTMETA);
  compositor.keyboard_key_taken(device, KEY_LEFTMETA);
  client.roundtrip(&mut compositor);
  assert_eq!(
    client.events.keyboard,
    ["key 125 pressed", "key 125 released"]
  );
  // After a release the client had already, there is nothing to send.
  client.events.keyboard.clear();
  compositor.keyboard_key(device, KEY_E, true);
  compositor.keyboard_key(device, KEY_E, false);
  compositor.keyboard_key_taken(device, KEY_E);
  client.roundtrip(&mut compositor);
  assert_eq!(
    client.events.keyboard,
    ["key 18 pressed", "key 18 released"]
  );
  drop(client);
  let _ = std::fs::remove_file(path);
}

#[test]
fn a_key_released_while_a_binding_held_it_is_not_listed_by_enter() {
  let (mut compositor, path) = test_compositor();
  let mut first = client_with_window(&mut compositor, &path, "first");
  let device = keyboard_device(&mut compositor, "test keyboard");
  compositor.keyboard_key(device, KEY_LEFTMETA, true);
  compositor.keyboard_key_taken(device, KEY_LEFTMETA);
  first.roundtrip(&mut compositor);
  // Another window takes the focus: nothing is held any more.
  let mut second = TestClient::connect(&mut compositor, &path);
  let seat = second.bind::<WlSeat>(5);
  let _keyboard = seat.get_keyboard(&second.handle, ());
  let toplevel = second.toplevel(&mut compositor, "second");
  second.attach_buffer(&mut compositor, &toplevel.surface, 8, 8);
  second.roundtrip(&mut compositor);
  assert_eq!(second.events.keyboard, ["enter []"]);
  drop((first, second));
  let _ = std::fs::remove_file(path);
}

#[test]
fn a_taken_release_waits_for_the_last_keyboard_holding_the_key() {
  let (mut compositor, path) = test_compositor();
  let mut client = client_with_window(&mut compositor, &path, "firefox");
  let first = keyboard_device(&mut compositor, "first keyboard");
  let second = keyboard_device(&mut compositor, "second keyboard");
  compositor.keyboard_key(first, KEY_LEFTMETA, true);
  compositor.keyboard_key(second, KEY_LEFTMETA, true);
  compositor.keyboard_key_taken(first, KEY_LEFTMETA);
  client.roundtrip(&mut compositor);
  assert_eq!(
    client.events.keyboard,
    ["key 125 pressed", "key 125 pressed"]
  );
  client.events.keyboard.clear();
  compositor.keyboard_key_taken(second, KEY_LEFTMETA);
  client.roundtrip(&mut compositor);
  assert_eq!(client.events.keyboard, ["key 125 released"]);
  drop(client);
  let _ = std::fs::remove_file(path);
}
