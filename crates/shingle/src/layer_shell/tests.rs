//! Keyboard focus of exclusive layer surfaces.

use wayland_client::{
  Proxy,
  protocol::{
    wl_compositor::WlCompositor, wl_keyboard::WlKeyboard, wl_seat::WlSeat,
    wl_surface::WlSurface,
  },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
  zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
  zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
  Compositor, InputDeviceId, InputDeviceInfo, InputDeviceKind,
  test_client::TestClient, tests::test_compositor,
};

const KEY_A: u32 = 30;
const KEY_L: u32 = 38;

/// A client with a keyboard and a mapped toplevel, which has the focus.
fn app(
  compositor: &mut Compositor,
  path: &std::path::Path,
) -> (TestClient, WlKeyboard, crate::test_client::Toplevel) {
  let mut client = TestClient::connect(compositor, path);
  let seat = client.bind::<WlSeat>(5);
  let keyboard = seat.get_keyboard(&client.handle, ());
  let toplevel = client.toplevel(compositor, "app");
  client.attach_buffer(compositor, &toplevel.surface, 64, 64);
  client.roundtrip(compositor);
  (client, keyboard, toplevel)
}

/// A mapped overlay layer surface with exclusive keyboard interactivity,
/// as the launcher's.
fn exclusive_layer(
  compositor: &mut Compositor,
  client: &mut TestClient,
) -> (WlSurface, ZwlrLayerSurfaceV1) {
  let wl_compositor = client.bind::<WlCompositor>(4);
  let shell = client.bind::<ZwlrLayerShellV1>(4);
  let surface = wl_compositor.create_surface(&client.handle, ());
  let layer = shell.get_layer_surface(
    &surface,
    None,
    Layer::Overlay,
    "launcher".into(),
    &client.handle,
    (),
  );
  layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
  layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
  surface.commit();
  client.roundtrip(compositor);
  let &(_, serial, width, height) =
    client.events.layer_configures.last().expect("configured");
  layer.ack_configure(serial);
  client.attach_buffer(compositor, &surface, width as i32, height as i32);
  (surface, layer)
}

fn keyboard_device(compositor: &mut Compositor) -> InputDeviceId {
  compositor.add_input_device(InputDeviceInfo {
    name: "keyboard".into(),
    vendor: None,
    product: None,
    kind: InputDeviceKind::Keyboard,
  })
}

/// Ctrl and Alt, as the frontend's xkb state reports them depressed.
const CTRL_ALT: u32 = 0x4 | 0x8;

fn modifiers(depressed: u32) -> crate::Modifiers {
  crate::Modifiers {
    depressed,
    latched: 0,
    locked: 0,
    group: 0,
  }
}

// The power menu on the workstation: Ctrl+Alt+Delete, pressed in a
// window, opens the launcher's exclusive layer surface; Ctrl and Alt are
// released while it has the keyboard, L picks Lock, and the launcher
// exits. The window never got a leave, nor an enter afterwards, so it
// still held Ctrl and Alt and took typed text as shortcuts until another
// modifier changed.
#[test]
fn the_window_gets_the_keyboard_back_with_the_modifiers_of_now() {
  let (mut compositor, path) = test_compositor();
  let device = keyboard_device(&mut compositor);
  let (mut app, _keyboard, toplevel) = app(&mut compositor, &path);
  compositor.keyboard_modifiers(device, modifiers(CTRL_ALT));
  app.roundtrip(&mut compositor);
  assert_eq!(app.events.keyboard_modifiers.last(), Some(&CTRL_ALT));
  app.events.keyboard.clear();
  app.events.keyboard_entered.clear();

  let mut launcher = TestClient::connect(&mut compositor, &path);
  let seat = launcher.bind::<WlSeat>(5);
  let _launcher_keyboard = seat.get_keyboard(&launcher.handle, ());
  launcher.roundtrip(&mut compositor);
  app.roundtrip(&mut compositor);
  assert_eq!(
    app.events.keyboard,
    Vec::<String>::new(),
    "another client's new keyboard sends the focused window nothing"
  );
  let (surface, layer) = exclusive_layer(&mut compositor, &mut launcher);
  app.roundtrip(&mut compositor);
  assert_eq!(
    app.events.keyboard,
    ["leave"],
    "the window loses the keyboard"
  );
  assert_eq!(
    launcher.events.keyboard_entered,
    [surface.id()],
    "the menu gets an enter before its keys"
  );
  compositor.keyboard_modifiers(device, modifiers(0));
  compositor.keyboard_key(device, KEY_L, true);
  launcher.roundtrip(&mut compositor);
  assert_eq!(launcher.events.keyboard_modifiers.last(), Some(&0));
  assert_eq!(launcher.events.keyboard.last().unwrap(), "key 38 pressed");

  // The launcher runs the lock command and exits on the press.
  layer.destroy();
  surface.destroy();
  launcher.roundtrip(&mut compositor);
  drop(launcher);
  for _ in 0..5 {
    compositor.dispatch_pending().expect("dispatches");
  }
  app.roundtrip(&mut compositor);
  assert_eq!(app.events.keyboard_entered, [toplevel.surface.id()]);
  assert_eq!(
    app.events.keyboard_modifiers.last(),
    Some(&0),
    "the enter comes with today's modifiers, not the Ctrl+Alt of before"
  );
  compositor.keyboard_key(device, KEY_L, false);
  compositor.keyboard_key(device, KEY_A, true);
  compositor.keyboard_key(device, KEY_A, false);
  app.roundtrip(&mut compositor);
  assert_eq!(
    app.events.keyboard,
    [
      "leave",
      "enter [38]",
      "key 38 released",
      "key 30 pressed",
      "key 30 released"
    ]
  );
  let _ = std::fs::remove_file(path);
}
