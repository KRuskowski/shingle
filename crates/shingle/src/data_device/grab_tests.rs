//! Drags start only from the implicit grab of a held button, as in
//! wlroots ([`super::refuse_drag`]), a target's repeated answers are not
//! echoed back, and a drop ends as wlroots ends it: dropped only on an
//! accepting target, and cancelled when the target lets the dropped offer
//! go unfinished.

use wayland_client::protocol::{
  wl_data_device::WlDataDevice,
  wl_data_device_manager::{DndAction, WlDataDeviceManager},
  wl_data_offer::WlDataOffer,
  wl_data_source::WlDataSource,
  wl_seat::WlSeat,
};

use crate::{
  Compositor,
  test_client::{TestClient, Toplevel},
  tests::test_compositor,
};

const LEFT: u32 = 0x110;

/// A client with a 200x200 window under the pointer and a data device.
struct Fixture {
  compositor: Compositor,
  client: TestClient,
  window: Toplevel,
  manager: WlDataDeviceManager,
  device: WlDataDevice,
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
    let window = client.toplevel(&mut compositor, "source");
    client.attach_buffer(&mut compositor, &window.surface, 200, 200);
    let seat = client.bind::<WlSeat>(5);
    let manager = client.bind::<WlDataDeviceManager>(3);
    let device = manager.get_data_device(&seat, &client.handle, ());
    client.roundtrip(&mut compositor);
    let mut fixture = Self {
      compositor,
      client,
      window,
      manager,
      device,
      path,
    };
    let rect = fixture.window_rect();
    crate::input::pointer_motion(
      &mut fixture.compositor.state,
      f64::from(rect.x) + 50.0,
      f64::from(rect.y) + 50.0,
    );
    fixture.client.roundtrip(&mut fixture.compositor);
    fixture
  }

  fn window_rect(&self) -> shingle_core::Rect {
    let state = &self.compositor.state;
    let object = state
      .surfaces
      .iter()
      .find(|(_, surface)| surface.role.toplevel().is_some())
      .map(|(object, _)| object.clone())
      .unwrap();
    crate::shell::surface_geometry(state, &object).unwrap()
  }

  fn button(&mut self, pressed: bool) {
    crate::input::pointer_button(&mut self.compositor.state, LEFT, pressed);
    self.client.roundtrip(&mut self.compositor);
  }

  /// Asks for a drag of text, as a client does once the pointer moved far
  /// enough from its press.
  fn start_drag(&mut self) -> WlDataSource {
    let source = self.manager.create_data_source(&self.client.handle, ());
    source.offer("text/plain".into());
    source.set_actions(DndAction::Copy);
    self
      .device
      .start_drag(Some(&source), &self.window.surface, None, 1);
    self.client.roundtrip(&mut self.compositor);
    source
  }

  /// The offer the window under the pointer got last.
  fn offer(&self) -> WlDataOffer {
    self
      .client
      .events
      .drag_offers
      .last()
      .cloned()
      .flatten()
      .expect("the window under the pointer gets an offer")
  }

  fn dragging(&self) -> bool {
    self.compositor.state.data_devices.drag.is_some()
  }
}

#[test]
fn a_drag_asked_for_after_the_release_is_cancelled() {
  let mut fixture = Fixture::new();
  fixture.button(true);
  fixture.button(false);
  let _source = fixture.start_drag();
  assert!(!fixture.dragging());
  assert_eq!(fixture.client.events.data_source, ["cancelled"]);
  assert!(fixture.client.events.drag.is_empty());
  // The next click is a click again, not the drop of a drag that had no
  // release left to end it.
  fixture.button(true);
  fixture.button(false);
  assert!(fixture.client.events.drag.is_empty());
  assert_eq!(fixture.client.events.data_source, ["cancelled"]);
}

#[test]
fn a_drag_asked_for_while_the_button_is_held_starts_and_drops() {
  let mut fixture = Fixture::new();
  fixture.button(true);
  let _source = fixture.start_drag();
  assert!(fixture.dragging());
  assert!(fixture.client.events.data_source.is_empty());
  let offer = fixture.offer();
  offer.accept(1, Some("text/plain".into()));
  offer.set_actions(DndAction::Copy, DndAction::Copy);
  fixture.client.roundtrip(&mut fixture.compositor);
  fixture.button(false);
  assert_eq!(fixture.client.events.drag.last(), Some(&"drop"));
  assert_eq!(
    fixture.client.events.data_source.last().map(String::as_str),
    Some("dnd_drop_performed")
  );
  offer.finish();
  offer.destroy();
  fixture.client.roundtrip(&mut fixture.compositor);
  assert_eq!(
    fixture.client.events.data_source.last().map(String::as_str),
    Some("dnd_finished")
  );
  assert!(
    !fixture
      .client
      .events
      .data_source
      .contains(&"cancelled".to_string())
  );
}

#[test]
fn a_drop_nobody_accepted_leaves_the_target_and_cancels_the_source() {
  // As wlroots' drag_handle_pointer_button: the target hears `leave`, not
  // a `drop` the source was told did not happen. Firefox detaches a tab
  // dropped where nothing took it.
  let mut fixture = Fixture::new();
  fixture.button(true);
  let _source = fixture.start_drag();
  let offer = fixture.offer();
  offer.accept(1, None);
  fixture.client.roundtrip(&mut fixture.compositor);
  fixture.button(false);
  assert_eq!(fixture.client.events.drag.last(), Some(&"leave"));
  assert!(!fixture.client.events.drag.contains(&"drop"));
  assert_eq!(
    fixture.client.events.data_source.last().map(String::as_str),
    Some("cancelled")
  );
}

#[test]
fn a_dropped_offer_destroyed_without_finish_cancels_the_source() {
  // As wlroots' data_offer_destroy: a version 3 target that lets the
  // dropped offer go unfinished gave up; the source must not wait for a
  // `dnd_finished` that never comes.
  let mut fixture = Fixture::new();
  fixture.button(true);
  let _source = fixture.start_drag();
  let offer = fixture.offer();
  offer.accept(1, Some("text/plain".into()));
  offer.set_actions(DndAction::Copy, DndAction::Copy);
  fixture.client.roundtrip(&mut fixture.compositor);
  fixture.button(false);
  assert_eq!(fixture.client.events.drag.last(), Some(&"drop"));
  offer.destroy();
  fixture.client.roundtrip(&mut fixture.compositor);
  assert_eq!(
    fixture.client.events.data_source.last().map(String::as_str),
    Some("cancelled")
  );
  // Once only.
  fixture.client.roundtrip(&mut fixture.compositor);
  let ends = fixture
    .client
    .events
    .data_source
    .iter()
    .filter(|line| *line == "cancelled" || *line == "dnd_finished")
    .count();
  assert_eq!(ends, 1);
}

#[test]
fn a_drag_from_a_client_without_the_held_button_is_cancelled() {
  let mut fixture = Fixture::new();
  fixture.button(true);
  let socket = fixture.path.clone();
  let mut other = TestClient::connect(&mut fixture.compositor, &socket);
  let window = other.toplevel(&mut fixture.compositor, "other");
  let seat = other.bind::<WlSeat>(5);
  let manager = other.bind::<WlDataDeviceManager>(3);
  let device = manager.get_data_device(&seat, &other.handle, ());
  let source = manager.create_data_source(&other.handle, ());
  source.offer("text/plain".into());
  device.start_drag(Some(&source), &window.surface, None, 1);
  other.roundtrip(&mut fixture.compositor);
  assert!(!fixture.dragging());
  assert_eq!(other.events.data_source, ["cancelled"]);
}

#[test]
fn repeated_accepts_and_actions_are_not_echoed() {
  let mut fixture = Fixture::new();
  fixture.button(true);
  let _source = fixture.start_drag();
  let offer = fixture
    .client
    .events
    .drag_offers
    .last()
    .cloned()
    .flatten()
    .expect("the window under the pointer gets an offer");
  // Firefox answers every action event with both requests again.
  for _ in 0..5 {
    offer.accept(1, Some("text/plain".into()));
    offer.set_actions(DndAction::Copy, DndAction::Copy);
  }
  fixture.client.roundtrip(&mut fixture.compositor);
  assert_eq!(
    fixture.client.events.data_source,
    ["target text/plain", "action 1"]
  );
  assert_eq!(fixture.client.events.offer_actions, [1], "only enter's");
  // A change is still told.
  offer.accept(1, None);
  fixture.client.roundtrip(&mut fixture.compositor);
  assert_eq!(
    fixture.client.events.data_source.last().map(String::as_str),
    Some("target -")
  );
  fixture.button(false);
}
