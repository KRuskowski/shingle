//! Protocol plugins' globals across reloads of `[core] plugins`.

use std::time::{Duration, Instant};

use wayland_client::protocol::{
  wl_compositor::WlCompositor, wl_output::WlOutput,
};
use wayland_protocols::ext::session_lock::v1::client::{
  ext_session_lock_manager_v1::ExtSessionLockManagerV1,
};

use super::{Plugin, remove_retired, retired_deadline};
use crate::{
  Config, LockState, ProtocolPlugins, output::RETIRED_GLOBAL_DELAY,
  test_client::TestClient, tests::test_compositor_with,
  wayfire_shell::protocol::client::zwf_shell_manager_v2::ZwfShellManagerV2,
};

/// A configuration whose `[core] plugins` is `plugins`.
fn config_with(plugins: &str) -> Config {
  let wayfire = shingle_config::ShingleConfig::parse(
    &format!("[core]\nplugins = {plugins}\n"),
    shingle_config::ConfigFormat::Wayfire,
  )
  .expect("the Wayfire file parses");
  Config {
    protocol_plugins: ProtocolPlugins::from_config(&wayfire),
    ..Config::default()
  }
}

/// Whether `client` has been told of a global for `interface`.
fn offers(client: &TestClient, interface: &str) -> bool {
  client
    .events
    .globals
    .iter()
    .any(|(_, name, _)| name == interface)
}

#[test]
fn a_plugin_added_on_reload_offers_its_global() {
  let (mut compositor, path) = test_compositor_with(config_with("ipc"));
  let mut early = TestClient::connect(&mut compositor, &path);
  assert!(!offers(&early, "ext_session_lock_manager_v1"));

  compositor
    .apply_config(config_with("ipc session-lock"))
    .expect("the reload applies");
  assert!(compositor.state.plugin_globals.is_live(Plugin::SessionLock));
  // A client connected before the reload hears of the new global, and
  // one connected after sees it.
  early.roundtrip(&mut compositor);
  assert!(offers(&early, "ext_session_lock_manager_v1"));
  let mut locker = TestClient::connect(&mut compositor, &path);
  assert!(offers(&locker, "ext_session_lock_manager_v1"));

  // The lock works through it.
  let output = locker.bind::<WlOutput>(4);
  let wl_compositor = locker.bind::<WlCompositor>(4);
  let manager = locker.bind::<ExtSessionLockManagerV1>(1);
  let lock = manager.lock(&locker.handle, ());
  let surface = wl_compositor.create_surface(&locker.handle, ());
  let _lock_surface =
    lock.get_lock_surface(&surface, &output, &locker.handle, ());
  locker.roundtrip(&mut compositor);
  assert_eq!(compositor.lock_state(), LockState::Pending);
  assert_eq!(locker.events.lock_configures.len(), 1);

  // A second reload with the plugin creates no second global.
  compositor
    .apply_config(config_with("ipc session-lock"))
    .expect("the reload applies");
  let late = TestClient::connect(&mut compositor, &path);
  let count = late
    .events
    .globals
    .iter()
    .filter(|(_, name, _)| name == "ext_session_lock_manager_v1")
    .count();
  assert_eq!(count, 1);
  let _ = std::fs::remove_file(path);
}

#[test]
fn every_protocol_plugin_follows_a_reload_that_adds_it() {
  let (mut compositor, path) = test_compositor_with(config_with("ipc"));
  let interfaces = [
    "xdg_activation_v1",
    "zwlr_foreign_toplevel_manager_v1",
    "ext_foreign_toplevel_list_v1",
    "ext_foreign_toplevel_image_capture_source_manager_v1",
    "ext_workspace_manager_v1",
    "wp_security_context_manager_v1",
    "ext_session_lock_manager_v1",
    "zwp_keyboard_shortcuts_inhibit_manager_v1",
    "zwf_shell_manager_v2",
  ];
  let before = TestClient::connect(&mut compositor, &path);
  for interface in interfaces {
    assert!(!offers(&before, interface), "{interface}");
  }
  let all = Plugin::ALL.map(Plugin::name).join(" ");
  compositor
    .apply_config(config_with(&all))
    .expect("the reload applies");
  let after = TestClient::connect(&mut compositor, &path);
  for interface in interfaces {
    assert!(offers(&after, interface), "{interface}");
  }
  let _ = std::fs::remove_file(path);
}

#[test]
fn a_plugin_wayfire_cannot_unload_keeps_its_global() {
  let (mut compositor, path) =
    test_compositor_with(config_with("ipc session-lock"));
  compositor
    .apply_config(config_with("ipc"))
    .expect("the reload applies");
  assert!(compositor.state.protocol_plugins.session_lock);
  let client = TestClient::connect(&mut compositor, &path);
  assert!(offers(&client, "ext_session_lock_manager_v1"));
  assert_eq!(compositor.state.plugin_globals.retired_count(), 0);
  let _ = std::fs::remove_file(path);
}

#[test]
fn an_unloaded_plugin_retires_its_global_and_bound_objects_keep_working() {
  let (mut compositor, path) =
    test_compositor_with(config_with("ipc wayfire-shell"));
  let mut client = TestClient::connect(&mut compositor, &path);
  let output = client.bind::<WlOutput>(4);
  let shell = client.bind::<ZwfShellManagerV2>(1);
  let name = client.global_name::<ZwfShellManagerV2>();
  client.roundtrip(&mut compositor);

  compositor
    .apply_config(config_with("ipc"))
    .expect("the reload applies");
  assert!(!compositor.state.protocol_plugins.wayfire_shell);
  client.roundtrip(&mut compositor);
  assert!(!offers(&client, "zwf_shell_manager_v2"));
  assert!(client.events.globals_removed.contains(&name));
  let other = TestClient::connect(&mut compositor, &path);
  assert!(!offers(&other, "zwf_shell_manager_v2"));

  // The manager the client bound before still answers.
  let _shell_output = shell.get_wf_output(&output, &client.handle, ());
  client.roundtrip(&mut compositor);
  let error = client.connection.protocol_error();
  assert!(error.is_none(), "{error:?}");

  // The global goes for good once the delay has passed, and the loop
  // wakes for it.
  assert_eq!(compositor.state.plugin_globals.retired_count(), 1);
  let due = retired_deadline(&compositor.state).expect("a removal is due");
  assert!(due <= Instant::now() + RETIRED_GLOBAL_DELAY);
  assert!(compositor.next_deadline().is_some_and(|next| next <= due));
  let handle = compositor.display.handle();
  remove_retired(&mut compositor.state, &handle, Instant::now());
  assert_eq!(compositor.state.plugin_globals.retired_count(), 1);
  let later = Instant::now() + RETIRED_GLOBAL_DELAY + Duration::from_secs(1);
  remove_retired(&mut compositor.state, &handle, later);
  assert_eq!(compositor.state.plugin_globals.retired_count(), 0);
  assert_eq!(retired_deadline(&compositor.state), None);

  // Loading it again offers a new global.
  compositor
    .apply_config(config_with("ipc wayfire-shell"))
    .expect("the reload applies");
  client.roundtrip(&mut compositor);
  assert!(offers(&client, "zwf_shell_manager_v2"));
  let _ = std::fs::remove_file(path);
}

#[test]
fn names_and_flags_agree() {
  let all = Plugin::ALL.map(Plugin::name).join(" ");
  let plugins = config_with(&all).protocol_plugins;
  for plugin in Plugin::ALL {
    assert!(plugin.enabled_in(plugins), "{}", plugin.name());
  }
  let none = config_with("ipc").protocol_plugins;
  for plugin in Plugin::ALL {
    assert!(!plugin.enabled_in(none), "{}", plugin.name());
    let mut one = none;
    plugin.set_in(&mut one, true);
    assert!(plugin.enabled_in(one));
    assert_eq!(
      Plugin::ALL
        .iter()
        .filter(|other| other.enabled_in(one))
        .count(),
      1
    );
  }
  assert_eq!(
    Plugin::ALL
      .iter()
      .filter(|plugin| plugin.unloadable())
      .collect::<Vec<_>>(),
    [&Plugin::WayfireShell]
  );
}
