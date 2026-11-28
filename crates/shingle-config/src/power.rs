//! The power menu's actions (docs/design/power-menu.md): what
//! `shingle-launcher --power` and the launcher's Session entries show and
//! run. Shingle itself does not read it; Wayfire has no power menu, so a
//! Wayfire import keeps the defaults and only gains the Ctrl+Alt+Delete
//! binding (Decision 8).

use serde::Deserialize;

use crate::{Binding, ConfigError, Modifier, ShingleConfig};

/// The command a default Ctrl+Alt+Delete binding runs.
pub const POWER_COMMAND: &str = "shingle-launcher --power";

/// One of the power menu's actions.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PowerAction {
  /// Runs the lock screen.
  Lock,
  /// Ends the session.
  Logout,
  /// Suspends the machine.
  Suspend,
  /// Restarts the machine.
  Restart,
  /// Powers the machine off.
  Shutdown,
}

impl PowerAction {
  /// Every action, in the menu's order.
  pub const ALL: [Self; 5] = [
    Self::Lock,
    Self::Logout,
    Self::Suspend,
    Self::Restart,
    Self::Shutdown,
  ];

  /// The name the config uses: `lock`, `logout`, `suspend`, `restart` or
  /// `shutdown`.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Lock => "lock",
      Self::Logout => "logout",
      Self::Suspend => "suspend",
      Self::Restart => "restart",
      Self::Shutdown => "shutdown",
    }
  }

  /// The label shown unless the config renames it.
  pub fn default_label(self) -> &'static str {
    match self {
      Self::Lock => "Lock",
      Self::Logout => "Log out",
      Self::Suspend => "Suspend",
      Self::Restart => "Restart",
      Self::Shutdown => "Shut down",
    }
  }

  /// Whether the action ends the session or the machine's run, and so
  /// asks once more before it runs.
  pub fn destructive(self) -> bool {
    matches!(self, Self::Logout | Self::Restart | Self::Shutdown)
  }
}

impl std::str::FromStr for PowerAction {
  type Err = ConfigError;

  fn from_str(text: &str) -> Result<Self, ConfigError> {
    let text = text.trim();
    Self::ALL
      .into_iter()
      .find(|action| action.as_str() == text)
      .ok_or_else(|| {
        ConfigError::Invalid(format!(
          "power actions are lock, logout, suspend, restart and shutdown, \
           not {text:?}"
        ))
      })
  }
}

/// How one action is shown and what it runs (`power.ACTION`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerActionConfig {
  /// The label shown; empty (the default) is the action's own, such as
  /// "Shut down".
  pub label: String,
  /// A `/bin/sh` command line run instead of the action's own; empty (the
  /// default) keeps it: `lock.command` for lock, Shingle's `shingle/quit`
  /// or `loginctl terminate-session` for log out, and `systemctl suspend`,
  /// `reboot` or `poweroff`.
  pub command: String,
  /// Whether the action is left out of the menu and the launcher.
  pub hidden: bool,
}

/// The `power` section.
#[derive(Clone, Debug, Deserialize, PartialEq, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerConfig {
  /// Locking the session.
  pub lock: PowerActionConfig,
  /// Logging out.
  pub logout: PowerActionConfig,
  /// Suspending.
  pub suspend: PowerActionConfig,
  /// Restarting.
  pub restart: PowerActionConfig,
  /// Shutting down.
  pub shutdown: PowerActionConfig,
  /// How long a destructive action waits for its confirmation before the
  /// button turns back, in seconds; 1–30; default 4.
  pub confirm_seconds: f64,
}

impl Default for PowerConfig {
  fn default() -> Self {
    Self {
      lock: PowerActionConfig::default(),
      logout: PowerActionConfig::default(),
      suspend: PowerActionConfig::default(),
      restart: PowerActionConfig::default(),
      shutdown: PowerActionConfig::default(),
      confirm_seconds: 4.0,
    }
  }
}

impl PowerConfig {
  /// The settings of `action`.
  pub fn action(&self, action: PowerAction) -> &PowerActionConfig {
    match action {
      PowerAction::Lock => &self.lock,
      PowerAction::Logout => &self.logout,
      PowerAction::Suspend => &self.suspend,
      PowerAction::Restart => &self.restart,
      PowerAction::Shutdown => &self.shutdown,
    }
  }

  /// The settings of `action`, to change them.
  pub fn action_mut(&mut self, action: PowerAction) -> &mut PowerActionConfig {
    match action {
      PowerAction::Lock => &mut self.lock,
      PowerAction::Logout => &mut self.logout,
      PowerAction::Suspend => &mut self.suspend,
      PowerAction::Restart => &mut self.restart,
      PowerAction::Shutdown => &mut self.shutdown,
    }
  }

  /// The label of `action`: the configured one, else its own.
  pub fn label(&self, action: PowerAction) -> String {
    let label = self.action(action).label.trim();
    if label.is_empty() {
      action.default_label().to_owned()
    } else {
      label.to_owned()
    }
  }

  /// The actions shown, in the menu's order.
  pub fn shown(&self) -> Vec<PowerAction> {
    PowerAction::ALL
      .into_iter()
      .filter(|action| !self.action(*action).hidden)
      .collect()
  }

  /// Checks the confirmation time and that something is shown.
  pub fn validate(&self) -> Result<(), ConfigError> {
    if !self.confirm_seconds.is_finite()
      || !(1.0..=30.0).contains(&self.confirm_seconds)
    {
      return Err(ConfigError::Invalid(
        "power.confirm_seconds must be between 1 and 30".into(),
      ));
    }
    if self.shown().is_empty() {
      return Err(ConfigError::Invalid(
        "power hides every action; show at least one".into(),
      ));
    }
    Ok(())
  }
}

/// Whether `text` is a binding of Ctrl+Alt+Delete, with no other
/// modifier: the key is `delete` (evdev's `KEY_DELETE`) or the keysym
/// `xkb:Delete`.
pub fn binds_ctrl_alt_delete(text: &str) -> bool {
  let Ok(binding) = Binding::try_from(text.to_owned()) else {
    return false;
  };
  let mut modifiers = binding.modifiers.clone();
  modifiers.sort_by_key(|modifier| *modifier as u8);
  modifiers.dedup();
  (binding.key == "delete" || binding.key.eq_ignore_ascii_case("xkb:delete"))
    && modifiers == [Modifier::Control, Modifier::Alt]
}

/// Whether any binding of `config` is Ctrl+Alt+Delete: each of its
/// strings is tried as a binding, which finds bindings of every plugin,
/// commands and pointer bindings alike.
pub(crate) fn any_ctrl_alt_delete(config: &ShingleConfig) -> bool {
  fn walk(value: &serde_yaml::Value) -> bool {
    match value {
      serde_yaml::Value::String(text) => binds_ctrl_alt_delete(text),
      serde_yaml::Value::Sequence(items) => items.iter().any(walk),
      serde_yaml::Value::Mapping(map) => map.values().any(walk),
      serde_yaml::Value::Tagged(tagged) => walk(&tagged.value),
      _ => false,
    }
  }
  serde_yaml::to_value(config).is_ok_and(|value| walk(&value))
}

/// Adds Ctrl+Alt+Delete running [`POWER_COMMAND`] to an imported
/// `config` unless one of its bindings already is Ctrl+Alt+Delete;
/// returns whether it did.
pub(crate) fn add_power_binding(config: &mut ShingleConfig) -> bool {
  if any_ctrl_alt_delete(config) {
    return false;
  }
  config.commands.push(crate::CommandBinding {
    binding: Binding::new("delete", vec![Modifier::Control, Modifier::Alt]),
    command: POWER_COMMAND.to_owned(),
    repeatable: false,
    on_release: false,
    always: false,
  });
  true
}

#[cfg(test)]
mod tests {
  use crate::{ConfigFormat, ShingleConfig};

  use super::*;

  #[test]
  fn the_section_is_optional_and_partial() {
    let (config, _) = ShingleConfig::parse_with_warnings(
      "power:\n  confirm_seconds: 6\n  suspend:\n    hidden: true\n  \
       restart:\n    label: Reboot\n    command: record restart\n",
      ConfigFormat::Yaml,
    )
    .unwrap();
    let power = &config.power;
    assert_eq!(power.confirm_seconds, 6.0);
    assert!(power.suspend.hidden);
    assert_eq!(power.label(PowerAction::Restart), "Reboot");
    assert_eq!(power.label(PowerAction::Shutdown), "Shut down");
    assert_eq!(power.restart.command, "record restart");
    assert_eq!(
      power.shown(),
      [
        PowerAction::Lock,
        PowerAction::Logout,
        PowerAction::Restart,
        PowerAction::Shutdown
      ]
    );
    let (config, _) =
      ShingleConfig::parse_with_warnings("", ConfigFormat::Yaml).unwrap();
    assert_eq!(config.power, PowerConfig::default());
    assert_eq!(config.power.shown(), PowerAction::ALL);
  }

  #[test]
  fn bad_values_are_refused() {
    for text in [
      "power:\n  confirm_seconds: 0\n",
      "power:\n  confirm_seconds: 100\n",
      "power:\n  hibernate: {}\n",
      "power:\n  lock:\n    colour: x\n",
      "power:\n  lock: {hidden: true}\n  logout: {hidden: true}\n  \
       suspend: {hidden: true}\n  restart: {hidden: true}\n  \
       shutdown: {hidden: true}\n",
    ] {
      assert!(
        ShingleConfig::parse_with_warnings(text, ConfigFormat::Yaml).is_err(),
        "{text}"
      );
    }
  }

  #[test]
  fn names_round_trip_and_only_three_actions_are_destructive() {
    for action in PowerAction::ALL {
      assert_eq!(action.as_str().parse::<PowerAction>().ok(), Some(action));
    }
    assert!("hibernate".parse::<PowerAction>().is_err());
    let destructive = PowerAction::ALL
      .into_iter()
      .filter(|action| action.destructive())
      .collect::<Vec<_>>();
    assert_eq!(
      destructive,
      [
        PowerAction::Logout,
        PowerAction::Restart,
        PowerAction::Shutdown
      ]
    );
  }

  #[test]
  fn ctrl_alt_delete_bindings_are_recognised() {
    for text in ["ctrl+alt+delete", "alt+ctrl+delete", "ctrl+alt+xkb:Delete"] {
      assert!(binds_ctrl_alt_delete(text), "{text}");
    }
    for text in [
      "delete",
      "ctrl+delete",
      "super+ctrl+alt+delete",
      "ctrl+alt+backspace",
      "",
      "foot",
    ] {
      assert!(!binds_ctrl_alt_delete(text), "{text}");
    }
  }

  #[test]
  fn the_sample_config_binds_ctrl_alt_delete_to_the_power_menu() {
    let sample = include_str!("../../../data/shingle.yaml");
    let (config, _) =
      ShingleConfig::parse_with_warnings(sample, ConfigFormat::Yaml).unwrap();
    assert_eq!(config.power, PowerConfig::default());
    let power = config
      .commands
      .iter()
      .find(|command| command.command == POWER_COMMAND)
      .expect("a power menu binding");
    assert!(binds_ctrl_alt_delete(&String::from(power.binding.clone())));
  }

  #[test]
  fn a_wayfire_import_gains_ctrl_alt_delete_unless_it_binds_it() {
    let (config, _) = ShingleConfig::parse_with_warnings(
      "[command]\nbinding_term = <super> KEY_ENTER\ncommand_term = foot\n",
      ConfigFormat::Wayfire,
    )
    .unwrap();
    let power = config
      .commands
      .iter()
      .find(|command| command.command == POWER_COMMAND)
      .expect("Ctrl+Alt+Delete added");
    assert!(binds_ctrl_alt_delete(&String::from(power.binding.clone())));
    assert_eq!(config.power, PowerConfig::default());
    let ini = "[command]\nbinding_menu = <ctrl> <alt> KEY_DELETE\n\
               command_menu = wlogout\n";
    let (config, _) =
      ShingleConfig::parse_with_warnings(ini, ConfigFormat::Wayfire).unwrap();
    assert!(
      config
        .commands
        .iter()
        .all(|command| command.command != POWER_COMMAND)
    );
    assert!(
      config
        .commands
        .iter()
        .any(|command| command.command == "wlogout")
    );
  }
}
