//! `xdg_toplevel.move` and `resize` start only from a button still held on
//! one of the client's surfaces, as in wlroots.

use crate::{
  Compositor, Event,
  test_client::{TestClient, Toplevel},
  tests::test_compositor,
};

const LEFT: u32 = 0x110;

/// A client with a 200x200 window under the pointer.
struct Fixture {
  compositor: Compositor,
  client: TestClient,
  window: Toplevel,
  path: std::path::PathBuf,
}

impl Drop for Fixture {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.path);
  }
}

impl Fixture {
  fn new() -> Self {
    let (mut compositor, path) = test_compositor();
    let mut client = TestClient::connect(&mut compositor, &path);
    let window = client.toplevel(&mut compositor, "browser");
    client.attach_buffer(&mut compositor, &window.surface, 200, 200);
    client.roundtrip(&mut compositor);
    let state = &compositor.state;
    let object = state
      .surfaces
      .iter()
      .find(|(_, surface)| surface.role.toplevel().is_some())
      .map(|(object, _)| object.clone())
      .unwrap();
    let rect = crate::shell::surface_geometry(state, &object).unwrap();
    crate::input::pointer_motion(
      &mut compositor.state,
      f64::from(rect.x) + 50.0,
      f64::from(rect.y) + 50.0,
    );
    client.roundtrip(&mut compositor);
    compositor.drain_events();
    Self {
      compositor,
      client,
      window,
      path,
    }
  }

  fn button(&mut self, pressed: bool) {
    crate::input::pointer_button(&mut self.compositor.state, LEFT, pressed);
    self.client.roundtrip(&mut self.compositor);
  }

  /// Sends `move` and `resize`, and returns the interactive moves and
  /// resizes they started.
  fn request_move_and_resize(&mut self) -> (usize, usize) {
    let seat = self
      .client
      .bind::<wayland_client::protocol::wl_seat::WlSeat>(5);
    self.window.toplevel._move(&seat, 1);
    self.window.toplevel.resize(
      &seat,
      1,
      wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge::Right,
    );
    self.client.roundtrip(&mut self.compositor);
    let events = self.compositor.drain_events();
    let moves = events
      .iter()
      .filter(|event| matches!(event, Event::BeginMove { .. }))
      .count();
    let resizes = events
      .iter()
      .filter(|event| matches!(event, Event::BeginResize { .. }))
      .count();
    (moves, resizes)
  }
}

#[test]
fn a_move_asked_for_with_the_button_held_starts() {
  let mut fixture = Fixture::new();
  fixture.button(true);
  assert_eq!(fixture.request_move_and_resize(), (1, 1));
}

#[test]
fn a_move_asked_for_after_the_release_is_ignored() {
  let mut fixture = Fixture::new();
  // A quick click on Firefox's tab bar: its move request arrives after
  // the release.
  fixture.button(true);
  fixture.button(false);
  assert_eq!(fixture.request_move_and_resize(), (0, 0));
}

#[test]
fn a_move_asked_for_with_no_click_at_all_is_ignored() {
  let mut fixture = Fixture::new();
  assert_eq!(fixture.request_move_and_resize(), (0, 0));
}
