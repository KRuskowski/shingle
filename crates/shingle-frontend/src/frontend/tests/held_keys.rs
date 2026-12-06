//! Keys whose release a binding or a mode takes: the client that was sent
//! the press still gets the release, so that Firefox does not think Super
//! is held after Super+E (the operator's session, 2026-12-06), and no
//! later `enter` lists a key that is up.

use super::*;

const KEY_H: u32 = 35;

impl Fixture {
  /// Starts recording the client's keyboard events, with the ones so far
  /// dropped.
  fn listen_for_keys(&mut self) {
    self.client.listen_for_keys(self.frontend.compositor_mut());
    self.client.take_keys();
  }
}

#[test]
fn super_released_in_expo_reaches_the_focused_client() {
  let mut config = ShingleConfig::default();
  config.expo.duration_ms = 0;
  let mut fixture = Fixture::new(config);
  fixture.window("alpha");
  fixture.listen_for_keys();
  fixture.key(KEY_LEFTMETA, true);
  fixture.key(KEY_E, true);
  assert!(fixture.frontend.expo.is_some(), "Expo is open");
  fixture.key(KEY_E, false);
  fixture.key(KEY_LEFTMETA, false);
  fixture.tap(KEY_ESC, &[]);
  assert!(fixture.frontend.expo.is_none(), "Esc closed Expo");
  assert_eq!(
    fixture.client.take_keys(),
    ["key 125 pressed", "mods 64", "key 125 released", "mods 0"]
  );
  // Focus moves away and back: no key is listed as held.
  fixture.window("bravo");
  fixture.tap(KEY_H, &[KEY_LEFTMETA]);
  let entered = fixture
    .client
    .take_keys()
    .into_iter()
    .filter(|event| event.starts_with("enter"))
    .collect::<Vec<_>>();
  assert_eq!(entered, ["enter []", "enter [125]"]);
}

#[test]
fn alt_released_in_the_switcher_reaches_the_window_it_leaves() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.window("alpha");
  fixture.window("bravo");
  fixture.listen_for_keys();
  fixture.key(KEY_LEFTALT, true);
  fixture.tap(KEY_TAB, &[]);
  assert!(fixture.frontend.switcher.is_some(), "switching");
  fixture.key(KEY_LEFTALT, false);
  assert!(fixture.frontend.switcher.is_none());
  assert_eq!(
    fixture.client.take_keys(),
    [
      "key 56 pressed",
      "mods 8",
      "key 56 released",
      "mods 0",
      "leave",
      "enter []",
      "mods 0",
    ]
  );
}

#[test]
fn a_release_the_client_had_already_is_not_sent_twice() {
  let mut fixture = Fixture::new(ShingleConfig::default());
  fixture.window("alpha");
  fixture.listen_for_keys();
  fixture.tap(KEY_A, &[]);
  assert_eq!(
    fixture.client.take_keys(),
    ["key 30 pressed", "key 30 released"]
  );
}
