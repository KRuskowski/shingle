//! The primary selection as the in-process test client sees it.

use wayland_client::protocol::wl_seat::WlSeat;
use wayland_protocols::wp::primary_selection::zv1::client::{
  zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
};

use crate::{test_client::TestClient, tests::test_compositor};

#[test]
fn an_unfocused_device_hears_of_no_primary_selection_until_focused() {
  let (mut compositor, path) = test_compositor();
  let mut copier = TestClient::connect(&mut compositor, &path);
  let window = copier.toplevel(&mut compositor, "copier");
  copier.attach_buffer(&mut compositor, &window.surface, 100, 100);
  let seat = copier.bind::<WlSeat>(5);
  let manager = copier.bind::<ZwpPrimarySelectionDeviceManagerV1>(1);
  let device = manager.get_device(&seat, &copier.handle, ());
  let source = manager.create_source(&copier.handle, ());
  source.offer("text/plain".into());
  device.set_selection(Some(&source), 1);
  copier.roundtrip(&mut compositor);
  // A second client binds its device before it has a window, as Qt does
  // in its first roundtrip: no selection event may reach it.
  let mut reader = TestClient::connect(&mut compositor, &path);
  let reader_seat = reader.bind::<WlSeat>(5);
  let reader_manager = reader.bind::<ZwpPrimarySelectionDeviceManagerV1>(1);
  let _reader_device =
    reader_manager.get_device(&reader_seat, &reader.handle, ());
  reader.roundtrip(&mut compositor);
  compositor.dispatch_pending().expect("dispatch succeeds");
  reader.roundtrip(&mut compositor);
  assert!(
    reader.events.primary_selections.is_empty(),
    "{:?}",
    reader.events.primary_selections
  );
  // Focused, it gets the selection's offer.
  let reader_window = reader.toplevel(&mut compositor, "reader");
  reader.attach_buffer(&mut compositor, &reader_window.surface, 100, 100);
  compositor.dispatch_pending().expect("dispatch succeeds");
  reader.roundtrip(&mut compositor);
  assert_eq!(reader.events.primary_selections, [true]);
  let _ = std::fs::remove_file(path);
}
