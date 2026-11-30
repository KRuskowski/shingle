//! Wayfire's plugins as WCM's Plugins page shows them: the plugins
//! Shingle implements ([`shingle_config::PLUGINS`]), grouped, each with
//! a line from Wayfire's metadata (`metadata/*.xml`, `_long`) put in
//! WCM's words (docs/design/wcm.md, "Plugins").
//!
//! The YAML's `plugins` list says which are on: unset, every one is.
//! Turning one off writes the whole list without it; turning the last
//! one back on keeps the list, which "Turn every plugin on" removes.

use shingle_config::{PLUGINS, ShingleConfig};

/// One plugin's row.
#[derive(Clone, Copy, Debug)]
pub struct Plugin {
  /// Its name in the list, as Wayfire names it.
  pub name: &'static str,
  /// Wayfire's short name.
  pub title: &'static str,
  /// What it does, one line.
  pub help: &'static str,
  /// The question asked before it is turned off, if any.
  pub warning: Option<&'static str>,
}

/// A titled group of plugins.
#[derive(Clone, Copy, Debug)]
pub struct Group {
  /// Its heading.
  pub title: &'static str,
  /// Its plugins in order.
  pub plugins: &'static [Plugin],
}

const fn p(
  name: &'static str,
  title: &'static str,
  help: &'static str,
) -> Plugin {
  Plugin {
    name,
    title,
    help,
    warning: None,
  }
}

/// Every plugin of [`PLUGINS`], grouped.
pub const GROUPS: &[Group] = &[
  Group {
    title: "Windows",
    plugins: &[
      Plugin {
        warning: Some(
          "Every window floats at once, tiled ones included, and the \
           tiling keys stop working until it is on again.",
        ),
        ..p(
          "simple-tile",
          "Simple Tile",
          "Tiles windows as Sway does: the tiles, their gaps and keys.",
        )
      },
      p(
        "move",
        "Move",
        "Drag a window by any part with the move button.",
      ),
      p(
        "resize",
        "Resize",
        "Resize a window from any part with the resize button.",
      ),
      p(
        "grid",
        "Grid",
        "Snap windows to halves and quarters by key or at the edges.",
      ),
      p("place", "Place", "Where new floating windows appear."),
      p(
        "decoration",
        "Decoration",
        "Title bars and borders for windows that want them from Shingle.",
      ),
      p(
        "window-rules",
        "Window Rules",
        "Apply the window rules when windows open or change.",
      ),
      p(
        "wm-actions",
        "WM Actions",
        "Keys to maximize, minimize, keep on top and make sticky.",
      ),
      p(
        "alpha",
        "Alpha",
        "Change a window's opacity with a modifier and \
                           scroll.",
      ),
      p("wrot", "Window Rotate", "Rotate windows with the mouse."),
      p(
        "animate",
        "Animate",
        "Animations when windows open, close and minimize.",
      ),
    ],
  },
  Group {
    title: "Switching and overviews",
    plugins: &[
      p(
        "scale",
        "Scale",
        "Show every window side by side to pick one.",
      ),
      p(
        "scale-title-filter",
        "Scale Title Filter",
        "Type to filter the windows Scale shows.",
      ),
      p("switcher", "Switcher", "Alt+Tab with a turning 3D view."),
      p(
        "fast-switcher",
        "Fast Switcher",
        "Alt+Esc through the windows.",
      ),
      p("expo", "Expo", "An overview of every workspace."),
      p("vswitch", "Viewport Switcher", "Keys to switch workspaces."),
      p(
        "vswipe",
        "Viewport Swipe",
        "Swipe between workspaces on a touchpad.",
      ),
      p("wsets", "Workspace Sets", "Keys for workspace sets."),
      p(
        "oswitch",
        "Output Switcher",
        "Keys to focus another output.",
      ),
      p(
        "zoom",
        "Zoom",
        "Magnify the output with a modifier and scroll.",
      ),
      p("invert", "Invert", "A key to invert an output's colours."),
    ],
  },
  Group {
    title: "Input and bindings",
    plugins: &[
      p("command", "Command", "Keys and buttons that run commands."),
      p(
        "xkb-bindings",
        "XKB Bindings",
        "Command bindings by keysym, written xkb:NAME.",
      ),
      p(
        "extra-gestures",
        "Extra Gestures",
        "Touchscreen gestures to move and close windows.",
      ),
      p(
        "input-method-v1",
        "Input Method",
        "text-input and input-method-v1, for Fcitx5 and similar.",
      ),
      p(
        "shortcuts-inhibit",
        "Shortcuts Inhibit",
        "Let windows such as virtual machines take every key.",
      ),
    ],
  },
  Group {
    title: "Session and protocols",
    plugins: &[
      p(
        "autostart",
        "Autostart",
        "Run the autostart commands at start.",
      ),
      p(
        "idle",
        "Idle",
        "Blank, turn off and lock the screens when idle.",
      ),
      Plugin {
        warning: Some(
          "Lock screens such as shingle-lock and swaylock cannot lock the \
           session without it.",
        ),
        ..p(
          "session-lock",
          "Session Lock",
          "ext-session-lock-v1, which lock screens lock with.",
        )
      },
      p(
        "wayfire-shell",
        "Wayfire Shell",
        "The wayfire-shell protocol of wf-panel and its menu key.",
      ),
      p(
        "xdg-activation",
        "XDG Activation",
        "Lets an application hand the focus to another window.",
      ),
      p(
        "foreign-toplevel",
        "Foreign Toplevel",
        "Window lists for panels and docks (wlr protocol).",
      ),
      p(
        "ext-toplevel",
        "Ext Foreign Toplevel List",
        "Window lists for panels and docks (ext protocol).",
      ),
      p(
        "ext-workspace",
        "Ext Workspace",
        "Workspaces for panels and pagers.",
      ),
      p(
        "security-context-v1",
        "Security Context",
        "Withhold privileged protocols from Flatpak and other sandboxes.",
      ),
      p(
        "preserve-output",
        "Preserve Output",
        "Put windows back when an output returns.",
      ),
    ],
  },
];

/// Plugins shown always on: Shingle's `--ipc` governs IPC, not the list
/// (Decision 24).
pub const ALWAYS_ON: &[Plugin] = &[
  p(
    "ipc",
    "IPC",
    "Lets programs such as WCM talk to Shingle; --ipc turns it on.",
  ),
  p(
    "ipc-rules",
    "Window Rules IPC",
    "Window rules and window lists over IPC.",
  ),
];

/// The plugin named `name`.
pub fn find(name: &str) -> Option<&'static Plugin> {
  GROUPS
    .iter()
    .flat_map(|group| group.plugins)
    .find(|plugin| plugin.name == name)
}

/// The `plugins` list with `name` turned on or off: every plugin of
/// [`PLUGINS`] but `name` when there was no list, in [`PLUGINS`] order,
/// with names Shingle does not know kept.
pub fn toggled(
  list: Option<&[String]>,
  name: &str,
  on: bool,
) -> Option<Vec<String>> {
  let mut list = match list {
    Some(list) => list.to_vec(),
    None if on => return None,
    None => PLUGINS.iter().map(|plugin| (*plugin).to_owned()).collect(),
  };
  list.retain(|entry| entry != name);
  if on {
    let rank = |entry: &str| PLUGINS.iter().position(|known| *known == entry);
    let at = list
      .iter()
      .position(|entry| rank(entry).zip(rank(name)).is_some_and(|(a, b)| a > b))
      .unwrap_or(list.len());
    list.insert(at, name.to_owned());
  }
  Some(list)
}

/// Whether `name` is on in `config`.
pub fn enabled(config: &ShingleConfig, name: &str) -> bool {
  config.plugin_enabled(name)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_plugin_shingle_has_is_listed_once() {
    let mut names = GROUPS
      .iter()
      .flat_map(|group| group.plugins)
      .map(|plugin| plugin.name)
      .collect::<Vec<_>>();
    names.sort_unstable();
    let mut known = PLUGINS.to_vec();
    known.sort_unstable();
    assert_eq!(names, known);
    for plugin in GROUPS.iter().flat_map(|group| group.plugins) {
      assert!(!plugin.title.is_empty() && plugin.help.ends_with('.'));
    }
    assert!(find("simple-tile").unwrap().warning.is_some());
    assert!(
      ALWAYS_ON
        .iter()
        .all(|plugin| !PLUGINS.contains(&plugin.name))
    );
  }

  #[test]
  fn turning_one_off_writes_the_rest_and_on_puts_it_back_in_order() {
    let off = toggled(None, "expo", false).unwrap();
    assert_eq!(off.len(), PLUGINS.len() - 1);
    assert!(!off.contains(&"expo".to_owned()));
    let on = toggled(Some(&off), "expo", true).unwrap();
    assert_eq!(on, PLUGINS.to_vec());
    assert_eq!(toggled(None, "expo", true), None);
    let custom = vec!["mine".to_owned(), "scale".to_owned()];
    let added = toggled(Some(&custom), "alpha", true).unwrap();
    assert_eq!(added, ["mine", "alpha", "scale"]);
    let removed = toggled(Some(&added), "scale", false).unwrap();
    assert_eq!(removed, ["mine", "alpha"]);
  }
}
