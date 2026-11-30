//! The globals of Wayfire's protocol plugins ([`crate::ProtocolPlugins`]),
//! which follow `[core] plugins` when the configuration is reloaded.
//!
//! As Wayfire's plugin loader (`src/core/plugin-loader.cpp`), a reload
//! loads a plugin that joined the list, so its global appears at once,
//! and unloads one that left it only when the plugin is unloadable. Of the
//! protocol plugins only `wayfire-shell` is: the others' `is_unloadable`
//! returns false, so their globals stay until Shingle restarts. A removed
//! global is retired as an output's is: disabled at once, so no client
//! sees it any more, and removed [`crate::output::RETIRED_GLOBAL_DELAY`]
//! later, while objects clients bound from it keep working until they are
//! destroyed.

use std::{collections::HashMap, time::Instant};

use wayland_server::{DisplayHandle, backend::GlobalId};

use crate::{CompositorState, ProtocolPlugins};

/// One of Wayfire's protocol plugins.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Plugin {
  /// `xdg-activation`.
  XdgActivation,
  /// `foreign-toplevel`.
  ForeignToplevel,
  /// `ext-toplevel`, with the toplevel image capture source manager.
  ExtToplevel,
  /// `ext-workspace`.
  ExtWorkspace,
  /// `security-context-v1`.
  SecurityContext,
  /// `session-lock`.
  SessionLock,
  /// `shortcuts-inhibit`.
  ShortcutsInhibit,
  /// `wayfire-shell`.
  WayfireShell,
}

impl Plugin {
  /// Every protocol plugin.
  pub(crate) const ALL: [Self; 8] = [
    Self::XdgActivation,
    Self::ForeignToplevel,
    Self::ExtToplevel,
    Self::ExtWorkspace,
    Self::SecurityContext,
    Self::SessionLock,
    Self::ShortcutsInhibit,
    Self::WayfireShell,
  ];

  /// The plugin's name in `[core] plugins`.
  pub(crate) fn name(self) -> &'static str {
    match self {
      Self::XdgActivation => "xdg-activation",
      Self::ForeignToplevel => "foreign-toplevel",
      Self::ExtToplevel => "ext-toplevel",
      Self::ExtWorkspace => "ext-workspace",
      Self::SecurityContext => "security-context-v1",
      Self::SessionLock => "session-lock",
      Self::ShortcutsInhibit => "shortcuts-inhibit",
      Self::WayfireShell => "wayfire-shell",
    }
  }

  /// Whether `plugins` loads this plugin.
  pub(crate) fn enabled_in(self, plugins: ProtocolPlugins) -> bool {
    match self {
      Self::XdgActivation => plugins.xdg_activation,
      Self::ForeignToplevel => plugins.foreign_toplevel,
      Self::ExtToplevel => plugins.ext_toplevel,
      Self::ExtWorkspace => plugins.ext_workspace,
      Self::SecurityContext => plugins.security_context,
      Self::SessionLock => plugins.session_lock,
      Self::ShortcutsInhibit => plugins.shortcuts_inhibit,
      Self::WayfireShell => plugins.wayfire_shell,
    }
  }

  /// `plugins` with this plugin loaded or not.
  fn set_in(self, plugins: &mut ProtocolPlugins, on: bool) {
    let field = match self {
      Self::XdgActivation => &mut plugins.xdg_activation,
      Self::ForeignToplevel => &mut plugins.foreign_toplevel,
      Self::ExtToplevel => &mut plugins.ext_toplevel,
      Self::ExtWorkspace => &mut plugins.ext_workspace,
      Self::SecurityContext => &mut plugins.security_context,
      Self::SessionLock => &mut plugins.session_lock,
      Self::ShortcutsInhibit => &mut plugins.shortcuts_inhibit,
      Self::WayfireShell => &mut plugins.wayfire_shell,
    };
    *field = on;
  }

  /// Whether a reload that leaves the plugin out unloads it: Wayfire's
  /// `is_unloadable`, false for every protocol plugin but `wayfire-shell`.
  pub(crate) fn unloadable(self) -> bool {
    matches!(self, Self::WayfireShell)
  }

  /// Creates the plugin's globals.
  fn create(self, handle: &DisplayHandle) -> Vec<GlobalId> {
    match self {
      Self::XdgActivation => vec![crate::activation::create_global(handle)],
      Self::ForeignToplevel => {
        vec![crate::foreign_toplevel::create_global(handle)]
      }
      Self::ExtToplevel => vec![
        crate::ext_toplevel::create_global(handle),
        crate::image_copy_capture::create_toplevel_source_global(handle),
      ],
      Self::ExtWorkspace => vec![crate::ext_workspace::create_global(handle)],
      Self::SecurityContext => {
        vec![crate::security_context::create_global(handle)]
      }
      Self::SessionLock => vec![crate::shell::create_lock_global(handle)],
      Self::ShortcutsInhibit => vec![crate::shortcuts::create_global(handle)],
      Self::WayfireShell => vec![crate::wayfire_shell::create_global(handle)],
    }
  }
}

/// The live and retired globals of the protocol plugins.
#[derive(Debug, Default)]
pub(crate) struct PluginGlobals {
  /// The globals of each loaded plugin that has created them.
  live: HashMap<Plugin, Vec<GlobalId>>,
  /// Disabled globals and when they were disabled, removed by
  /// [`remove_retired`].
  retired: Vec<(GlobalId, Instant)>,
}

impl PluginGlobals {
  /// Whether `plugin`'s globals exist and are advertised.
  pub(crate) fn is_live(&self, plugin: Plugin) -> bool {
    self.live.contains_key(&plugin)
  }

  /// How many retired globals still wait for their removal.
  #[cfg(test)]
  pub(crate) fn retired_count(&self) -> usize {
    self.retired.len()
  }
}

/// Creates `plugin`'s globals if it is loaded and has none yet.
pub(crate) fn create(
  state: &mut CompositorState,
  handle: &DisplayHandle,
  plugin: Plugin,
) {
  if !plugin.enabled_in(state.protocol_plugins)
    || state.plugin_globals.is_live(plugin)
  {
    return;
  }
  let globals = plugin.create(handle);
  state.plugin_globals.live.insert(plugin, globals);
}

/// Takes the protocol plugins of a reloaded configuration: loads those
/// that joined, creating their globals once the display exists, and
/// unloads those that left and are [`Plugin::unloadable`], retiring their
/// globals. A plugin that left but cannot be unloaded stays loaded, as in
/// Wayfire, and is logged.
pub(crate) fn apply(state: &mut CompositorState, wanted: ProtocolPlugins) {
  let handle = state.display.clone();
  for plugin in Plugin::ALL {
    let loaded = plugin.enabled_in(state.protocol_plugins);
    let on = plugin.enabled_in(wanted);
    if on == loaded {
      continue;
    }
    if on {
      plugin.set_in(&mut state.protocol_plugins, true);
      crate::report!("shingle: loaded plugin {}", plugin.name());
      if let Some(handle) = &handle {
        create(state, handle, plugin);
      }
    } else if plugin.unloadable() {
      plugin.set_in(&mut state.protocol_plugins, false);
      crate::report!("shingle: unloaded plugin {}", plugin.name());
      retire(state, plugin);
    } else {
      crate::report!(
        "shingle: plugin {} stays loaded until Shingle restarts, as in \
         Wayfire",
        plugin.name()
      );
    }
  }
}

/// Disables `plugin`'s globals, to be removed later.
fn retire(state: &mut CompositorState, plugin: Plugin) {
  let Some(globals) = state.plugin_globals.live.remove(&plugin) else {
    return;
  };
  let Some(handle) = state.display.clone() else {
    return;
  };
  let now = Instant::now();
  for global in globals {
    handle.disable_global::<CompositorState>(global.clone());
    state.plugin_globals.retired.push((global, now));
  }
}

/// Removes plugin globals retired more than
/// [`crate::output::RETIRED_GLOBAL_DELAY`] ago.
pub(crate) fn remove_retired(
  state: &mut CompositorState,
  handle: &DisplayHandle,
  now: Instant,
) {
  state.plugin_globals.retired.retain(|(global, since)| {
    if now.duration_since(*since) < crate::output::RETIRED_GLOBAL_DELAY {
      return true;
    }
    handle.remove_global::<CompositorState>(global.clone());
    false
  });
}

/// When the oldest retired plugin global is removed, for the loop's wake
/// timer ([`crate::wake`]).
pub(crate) fn retired_deadline(state: &CompositorState) -> Option<Instant> {
  state
    .plugin_globals
    .retired
    .iter()
    .map(|(_, since)| *since + crate::output::RETIRED_GLOBAL_DELAY)
    .min()
}

#[cfg(test)]
mod tests;
