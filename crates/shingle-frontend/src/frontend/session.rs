//! Session saving, config reload and the lock client.

use std::{
  cell::Cell,
  error::Error,
  rc::Rc,
  time::{Duration, Instant},
};

use shingle_config::{ConfigWatcher, ShingleConfig};

use super::Frontend;
use crate::clock_widget::Process;

/// The variable that names Shingle's config file for the lock client,
/// which reads its `lock` section (crates/shingle-lock/src/options.rs).
pub const LOCK_CONFIG_VARIABLE: &str = "SHINGLE_CONFIG_FILE";

/// The environment of a client Shingle starts with its own config:
/// [`shingle::Compositor::client_environment`] with
/// [`LOCK_CONFIG_VARIABLE`] naming the file Shingle read, made absolute.
fn config_environment(
  compositor: &shingle::Compositor,
  config_path: Option<&std::path::Path>,
) -> shingle_session::ClientEnvironment {
  let environment = compositor.client_environment();
  match config_path {
    Some(path) => {
      let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
      environment.with_variable(LOCK_CONFIG_VARIABLE, path.as_os_str())
    }
    None => environment,
  }
}

/// The shortest time between two polls of the config file.
const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Puts the inotify descriptor of `watcher` into the compositor's loop,
/// whose dispatch reads it and sets `notified`. Returns whether it did;
/// otherwise the config is polled whenever the loop wakes.
pub(super) fn watch_config(
  compositor: &mut shingle::Compositor,
  watcher: &ConfigWatcher,
  notified: &Rc<Cell<bool>>,
) -> bool {
  let Some(fd) = watcher
    .notify_fd()
    .and_then(|fd| fd.try_clone_to_owned().ok())
  else {
    return false;
  };
  let notified = Rc::clone(notified);
  compositor
    .watch_fd(fd, move |fd| {
      if ConfigWatcher::read_notifications(fd) {
        notified.set(true);
      }
    })
    .is_ok()
}

impl Frontend {
  /// When the next config poll is due, for the loop's sleep
  /// ([`Frontend::next_deadline`]): soon after an inotify event, and when
  /// a change has waited out the reload delay. Without inotify the loop
  /// polls whenever it wakes, at least every [`crate::MAX_SLEEP`].
  pub(super) fn config_deadline(&self) -> Option<Instant> {
    if !self.auto_reload_config {
      return None;
    }
    let poll = self.last_config_poll + CONFIG_POLL_INTERVAL;
    if self.config_notified.get() {
      return Some(poll);
    }
    self
      .config_watcher
      .deadline(self.config_reload_delay)
      .map(|due| due.max(poll))
  }

  pub(super) fn start_lock_client(&mut self) {
    if self
      .lock_client
      .as_mut()
      .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    {
      return;
    }
    // TILEFIRE_LOCK is the pre-rename name and is still honoured.
    let program = std::env::var_os("SHINGLE_LOCK")
      .or_else(|| std::env::var_os("TILEFIRE_LOCK"))
      .unwrap_or_else(|| self.lock_command.clone().into());
    // shingle-lock reads its `lock` section from the file Shingle read.
    let environment =
      config_environment(&self.compositor, self.config_path.as_deref());
    match shingle_session::launch_program(&program, &[], &environment) {
      Ok(child) => self.lock_client = Some(child),
      Err(error) => {
        shingle::report!("shingle: failed to start lock client: {error}")
      }
    }
  }

  /// Starts, reaps or restarts shingle-clock as `clock_widget` says
  /// ([`crate::clock_widget::ClockWidget`]): `start` at session start,
  /// `reconfigure` with a reloaded section, otherwise a poll each turn.
  pub(super) fn supervise_clock_widget(
    &mut self,
    reloaded: Option<&shingle_config::ClockWidgetConfig>,
    start: bool,
  ) {
    let compositor = &self.compositor;
    let config_path = self.config_path.as_deref();
    let mut spawn = || -> std::io::Result<Box<dyn Process>> {
      // shingle-clock reads its section from the file Shingle read.
      let environment = config_environment(compositor, config_path);
      let program = crate::clock_widget::program();
      shingle_session::launch_program(&program, &[], &environment)
        .map(|child| Box::new(child) as Box<dyn Process>)
    };
    let now = Instant::now();
    match (reloaded, start) {
      (Some(config), _) => {
        self.clock_widget.reconfigure(config, now, &mut spawn)
      }
      (None, true) => self.clock_widget.start(now, &mut spawn),
      (None, false) => self.clock_widget.poll(now, &mut spawn),
    }
  }

  /// Queues the session for the background writer. Only the model is
  /// cloned here; validation, serialization and the synced write happen
  /// on the writer's thread.
  pub(super) fn save(&self) {
    if let Some(session) = &self.session {
      session.submit(self.compositor.core().snapshot());
    }
  }

  /// Waits until the background writer has written every queued session.
  #[cfg(test)]
  pub(super) fn flush_session(&self) {
    if let Some(session) = &self.session {
      session.flush();
    }
  }

  pub(super) fn reload_config(&mut self) {
    self.config_watcher.mark_loaded();
    let result = (|| {
      let (config, warnings) =
        ShingleConfig::load_with_warnings(self.config_path.as_deref())?;
      let path = self
        .config_path
        .clone()
        .unwrap_or_else(shingle_config::default_path);
      for warning in &warnings {
        shingle::report!("shingle: {}: {warning}", path.display());
      }
      let keymap = config.input.load_keymap()?;
      self.compositor.apply_config(config.clone().into())?;
      self
        .compositor
        .set_wayfire_config_file(config.wayfire_config_file(&path).as_deref());
      self.compositor.set_keymap(&keymap)?;
      self.keyboard.set_keymap(&keymap)?;
      self
        .compositor
        .set_repeat(config.input.repeat_rate, config.input.repeat_delay);
      self
        .key_repeat
        .configure(config.input.repeat_rate, config.input.repeat_delay);
      let warnings = warnings.iter().map(ToString::to_string).collect();
      Ok::<_, Box<dyn Error>>((config, warnings))
    })();
    let path = self
      .config_path
      .clone()
      .unwrap_or_else(shingle_config::default_path);
    match result {
      Ok((config, warnings)) => {
        self.compositor.record_config_load(&path, Ok(warnings));
        let gestures_enabled = config.plugin_enabled("extra-gestures");
        let scale_filter_enabled = config.plugin_enabled("scale-title-filter");
        let vswipe_enabled = config.plugin_enabled("vswipe");
        self.reloaded_config = Some(config.clone());
        self.cancel_switcher();
        self.cancel_scale();
        self.clear_expo();
        for scene in self.scenes.values_mut() {
          scene.workspace_transition = None;
        }
        self.wsets_label_duration =
          Duration::from_millis(config.wsets.label_duration);
        self.lock_command = config.lock.command.clone();
        self.supervise_clock_widget(Some(&config.clock_widget), false);
        self.unlock_fade = Duration::from_secs_f64(config.lock.unlock_fade);
        self.scale_exit = None;
        self.scale_titles.clear();
        self.scale_icons.clear();
        self.decoration_config = config.decoration.clone();
        self.focus_highlight = config.focus.highlight;
        self.frame_textures.clear();
        self.scale_filter.clear();
        self.scale_filter_texture = None;
        self.switcher_inactive_alpha = config.fast_switcher.inactive_alpha;
        self.switcher_config = config.switcher.clone();
        self.scale_config = config.scale.clone();
        self.scale_title_filter = config.scale_title_filter.clone();
        self.scale_filter_enabled = scale_filter_enabled;
        self.expo_config = config.expo.clone();
        self.vswitch = config.vswitch.clone();
        self.cancel_vswipe();
        self.vswipe_config = config.vswipe.clone();
        self.vswipe_enabled = vswipe_enabled;
        self.keybindings = config.keybindings;
        self.commands = config.commands;
        self.modifier_binding_timeout = config.input.modifier_binding_timeout;
        self.pointer_bindings = config.pointer;
        self.minimum_extent = config.tiling.minimum_extent;
        self.resize = config.resize.clone();
        self.discard_command_output = config.behavior.discard_command_output;
        self.zoom = config.zoom.clone();
        self.alpha = config.alpha.clone();
        self.left_handed_mode = config.input.left_handed_mode;
        self.middle_emulation = config.input.middle_emulation;
        self.compositor.clamp_opacity(self.alpha.min_value);
        // Running animations finish as they started, as in Wayfire.
        self.animate = config.animate.clone();
        self.invert_preserve_hue = config.effects.invert_preserve_hue;
        self.background_color = config.background_color;
        self.animation_duration =
          Duration::from_millis(config.tiling.animation_duration);
        self.animation_easing = config.tiling.animation_easing;
        self.preview_base_color = config.tiling.preview_base_color;
        self.preview_border_color = config.tiling.preview_border_color;
        self.preview_border_width = config.tiling.preview_border_width;
        self.snap_preview_base_color = config.grid.preview_base_color;
        self.snap_preview_border_color = config.grid.preview_border_color;
        self.snap_preview_border_width = config.grid.preview_border_width;
        self.grid_snap = config.grid.enable_snap;
        self.snap_threshold = config.grid.snap_threshold;
        self.quarter_snap_threshold = config.grid.quarter_snap_threshold;
        self.enable_snap_off = config.grid.enable_snap_off;
        self.snap_off_threshold = config.grid.snap_off_threshold;
        self.join_views = config.grid.join_views;
        self.drag_effects_config = config.grid.effects;
        self.drag_masks = Default::default();
        self.gestures.set_config(config.extra_gestures.clone());
        self.gestures_enabled = gestures_enabled;
        self.wrot_reset_radius = config.effects.wrot_reset_radius;
        self.workspace_switch_after = (config.grid.workspace_switch_after >= 0)
          .then(|| {
            Duration::from_millis(config.grid.workspace_switch_after as u64)
          });
        if self.workspace_switch_after.is_none() {
          self.workspace_switch_started = None;
        }
        self.auto_reload_config = config.behavior.auto_reload;
        self.config_reload_delay =
          Duration::from_millis(config.behavior.config_reload_delay);
        self.request_redraw();
      }
      Err(error) => {
        shingle::report!("shingle: config reload failed: {error}");
        self
          .compositor
          .record_config_load(&path, Err(error.to_string()));
      }
    }
  }

  /// Polls the config file at most every [`CONFIG_POLL_INTERVAL`], and
  /// only when its inotify descriptor said something changed or a change
  /// waits out the reload delay; without inotify, whenever the loop wakes.
  /// Reloads it once it is stable.
  pub(super) fn reload_if_changed(&mut self) -> bool {
    let wanted = !self.config_watched
      || self.config_notified.get()
      || self
        .config_watcher
        .deadline(self.config_reload_delay)
        .is_some();
    if !self.auto_reload_config
      || !wanted
      || self.last_config_poll.elapsed() < CONFIG_POLL_INTERVAL
    {
      return false;
    }
    self.config_notified.set(false);
    self.last_config_poll = Instant::now();
    if !self
      .config_watcher
      .poll(self.last_config_poll, self.config_reload_delay)
    {
      return false;
    }
    self.reload_config();
    true
  }
}
