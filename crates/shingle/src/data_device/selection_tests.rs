//! Selections set through `wl_data_device` by the in-process test client.

use wayland_client::protocol::{
  wl_data_device_manager::WlDataDeviceManager, wl_seat::WlSeat,
};

use crate::{test_client::TestClient, tests::test_compositor};

#[test]
fn a_source_set_again_as_the_selection_is_no_error() {
  let (mut compositor, path) = test_compositor();
  let mut client = TestClient::connect(&mut compositor, &path);
  let window = client.toplevel(&mut compositor, "copier");
  client.attach_buffer(&mut compositor, &window.surface, 100, 100);
  let seat = client.bind::<WlSeat>(5);
  let manager = client.bind::<WlDataDeviceManager>(3);
  let device = manager.get_data_device(&seat, &client.handle, ());
  let source = manager.create_data_source(&client.handle, ());
  source.offer("text/plain".into());
  device.set_selection(Some(&source), 1);
  // What GTK does on every copy, Firefox's among them.
  source.offer("SAVE_TARGETS".into());
  device.set_selection(Some(&source), 1);
  assert!(client.protocol_error(&mut compositor).is_none());
  let (_, mime_types) =
    super::selection(&compositor.state).expect("the source is the selection");
  assert!(mime_types.contains(&"text/plain".to_owned()));
  let _ = std::fs::remove_file(path);
}

#[test]
fn an_unfocused_data_device_hears_of_no_selection_until_it_is_focused() {
  let (mut compositor, path) = test_compositor();
  let mut copier = TestClient::connect(&mut compositor, &path);
  let window = copier.toplevel(&mut compositor, "copier");
  copier.attach_buffer(&mut compositor, &window.surface, 100, 100);
  let seat = copier.bind::<WlSeat>(5);
  let manager = copier.bind::<WlDataDeviceManager>(3);
  let device = manager.get_data_device(&seat, &copier.handle, ());
  let source = manager.create_data_source(&copier.handle, ());
  source.offer("text/plain".into());
  device.set_selection(Some(&source), 1);
  copier.roundtrip(&mut compositor);
  // A second client binds its data device before it has a window, as Qt
  // does in its first roundtrip: no selection event may reach it.
  let mut reader = TestClient::connect(&mut compositor, &path);
  let reader_seat = reader.bind::<WlSeat>(5);
  let reader_manager = reader.bind::<WlDataDeviceManager>(3);
  let _reader_device =
    reader_manager.get_data_device(&reader_seat, &reader.handle, ());
  reader.roundtrip(&mut compositor);
  compositor.dispatch_pending().expect("dispatch succeeds");
  reader.roundtrip(&mut compositor);
  assert!(
    reader.events.selections.is_empty(),
    "{:?}",
    reader.events.selections
  );
  // Focused, it gets the selection's offer.
  let reader_window = reader.toplevel(&mut compositor, "reader");
  reader.attach_buffer(&mut compositor, &reader_window.surface, 100, 100);
  compositor.dispatch_pending().expect("dispatch succeeds");
  reader.roundtrip(&mut compositor);
  assert_eq!(reader.events.selections, [true]);
  let _ = std::fs::remove_file(path);
}
