//! WCM's state and what input does to it, without a window: the window
//! ([`crate::window`]), the screenshots and the tests all drive it the
//! same way (docs/design/wcm.md, "Live apply").
//!
//! Every change is checked as Shingle checks its file
//! ([`crate::value`]), written at once ([`Document::save`]) and undoable
//! ([`History`]); an invalid value stays in its field with the reason
//! and is never written. After a write WCM asks Shingle over IPC
//! whether it reloaded the file, and says so in the status line.

use std::{
  collections::BTreeMap,
  path::PathBuf,
  time::{Duration, Instant},
};

use serde_json::json;
use serde_yaml::Value;
use shingle_config::{Binding, Modifier, ShingleConfig};

use crate::{
  document::Document,
  history::History,
  hit::{Area, Hit, Layout},
  ipc::Ipc,
  keys,
  monitors::{self, Fit, Monitor, Source, Trial},
  plugins,
  rules::{self, ActionKind, Matcher, OpenView, RuleForm},
  schema::{self, Editor, Page},
  search::{self, Target},
  text_edit::{Edit, TextEdit},
  ui::curve::Preview,
  value,
};

/// How long a jumped-to row stays highlighted.
const FLASH: Duration = Duration::from_millis(1600);
/// How often Shingle is asked whether it reloaded.
const POLL: Duration = Duration::from_millis(150);
/// How long WCM waits for Shingle to reload a write.
const RELOAD_WAIT: Duration = Duration::from_secs(3);
/// How close, in layout pixels, a dragged output snaps.
const SNAP: i32 = 48;
/// The margin around the outputs on the Monitors canvas.
pub const CANVAS_MARGIN: f32 = 28.0;
/// The title of the window, which the key recorder's inhibition matches.
pub const TITLE: &str = "Shingle Settings";
/// The option the key recorder adds its window to.
const INHIBIT: &str = "shortcuts-inhibit/inhibit_by_default";

/// A key as WCM handles it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Named {
  /// Esc.
  Escape,
  /// Enter.
  Enter,
  /// Tab.
  Tab,
  /// Backspace.
  Backspace,
  /// Delete.
  Delete,
  /// Left arrow.
  Left,
  /// Right arrow.
  Right,
  /// Up arrow.
  Up,
  /// Down arrow.
  Down,
  /// Home.
  Home,
  /// End.
  End,
  /// Page up.
  PageUp,
  /// Page down.
  PageDown,
  /// Anything else; its text, if any, is in [`KeyInput::text`].
  Other,
}

/// One key press or release.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyInput {
  /// The evdev code, for the recorder.
  pub code: Option<u32>,
  /// What it is.
  pub named: Named,
  /// The text it types, if any.
  pub text: Option<String>,
  /// Pressed rather than released.
  pub pressed: bool,
}

/// What Shingle made of the last write.
#[derive(Clone, Debug, PartialEq)]
pub enum Reload {
  /// Asking.
  Waiting,
  /// Reloaded it.
  Applied,
  /// Refused it with this reason.
  Failed(String),
  /// Did not reload within the wait: auto reload is off, or it reads
  /// another file.
  NotSeen,
  /// No IPC: WCM read the file back as Shingle would.
  Checked(Option<String>),
}

/// The status line.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
  /// Nothing happened yet; says where changes go.
  Ready,
  /// A change was written.
  Saved(Reload),
  /// Something failed.
  Error(String),
  /// Something worth a line.
  Note(String),
}

/// A drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub enum Drag {
  /// A slider's knob.
  Slider {
    /// The setting.
    key: String,
    /// Its editor.
    editor: Editor,
    /// The track in window coordinates.
    track: Area,
  },
  /// A window rule by its grip.
  Rule {
    /// Which.
    index: usize,
    /// The pointer's height in the window.
    y: f32,
  },
  /// An output on the Monitors canvas.
  Monitor {
    /// Which.
    index: usize,
    /// The pointer's distance from its corner, in canvas pixels.
    grab: (f32, f32),
    /// The canvas mapping when the drag started.
    fit: Fit,
    /// The canvas in window coordinates.
    canvas: Area,
  },
}

/// The Monitors page's state.
#[derive(Clone, Debug)]
pub struct Monitors {
  /// The outputs as they are.
  pub live: Vec<Monitor>,
  /// The outputs as the user arranged them, not applied yet.
  pub staged: Vec<Monitor>,
  /// Where `live` came from.
  pub source: Source,
  /// The output whose settings are shown.
  pub selected: usize,
  /// An applied layout waiting for "Keep".
  pub trial: Option<Trial>,
}

impl Monitors {
  /// Whether the arrangement differs from the outputs as they are.
  pub fn changed(&self) -> bool {
    self.staged != self.live
  }
}

/// A desktop application for the command picker.
#[derive(Clone, Debug, PartialEq)]
pub struct AppEntry {
  /// Its name.
  pub name: String,
  /// The command that starts it.
  pub command: String,
}

/// The command picker.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
  /// The command it sets.
  pub command: usize,
  /// What was typed to filter.
  pub query: TextEdit,
  /// The highlighted application among the matches.
  pub selected: usize,
}

/// One of Shingle's recent messages.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
  /// When, in seconds since the Unix epoch.
  pub time: f64,
  /// What it said.
  pub text: String,
}

/// A question asked before a change that matters, such as turning off
/// simple-tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
  /// Its heading.
  pub title: String,
  /// What the change does.
  pub text: String,
  /// The label of the button that makes it.
  pub button: String,
  /// The target that button activates.
  pub action: String,
}

/// Waiting for Shingle to reload a write.
#[derive(Clone, Debug)]
struct Awaiting {
  since: Instant,
  base: u64,
  polled: Option<Instant>,
}

/// Everything WCM shows and edits.
pub struct App {
  /// The configuration as edited.
  pub config: ShingleConfig,
  /// The file.
  pub document: Document,
  /// Undo and redo.
  pub history: History,
  /// The page shown.
  pub page: Page,
  /// The search field.
  pub search: TextEdit,
  /// The highlighted search result.
  pub search_selected: usize,
  /// The field with the keyboard: `search`, `picker` or `field:KEY`.
  pub focus: Option<String>,
  /// The target Tab and the arrows moved to, which Enter or Space
  /// activates.
  pub nav: Option<String>,
  /// The buffer of the focused setting field.
  pub edit: TextEdit,
  /// Why the last value typed into a setting was refused, by key.
  pub errors: BTreeMap<String, String>,
  /// Refused text kept in its field, by key.
  pub pending: BTreeMap<String, String>,
  /// The target under the pointer.
  pub hover: Option<String>,
  /// The target the pointer went down on.
  pub pressed: Option<String>,
  /// A drag in progress.
  pub drag: Option<Drag>,
  /// The setting whose list of choices is open.
  pub expanded: Option<String>,
  /// The status line.
  pub status: Status,
  /// Shingle's IPC, if it can be reached.
  pub ipc: Option<Ipc>,
  /// The file Shingle reads, as it says over IPC.
  pub shingle_file: Option<PathBuf>,
  /// The Monitors page.
  pub monitors: Monitors,
  /// The binding being recorded.
  pub recording: Option<String>,
  /// The held modifiers.
  pub modifiers: Vec<Modifier>,
  /// The command picker, when open.
  pub picker: Option<Picker>,
  /// A question waiting for an answer.
  pub confirm: Option<Confirm>,
  /// The easing preview running, if any.
  pub preview: Option<Preview>,
  /// The open windows, for the rules they match; `None` until read or
  /// without IPC.
  pub views: Option<Vec<OpenView>>,
  /// When the open windows were read.
  views_read: Option<Instant>,
  /// What Shingle last said of its config file, for the Status & log
  /// page.
  pub shingle_status: Option<crate::ipc::ConfigStatus>,
  /// Shingle's recent messages; `None` until read or without IPC.
  pub log: Option<Vec<LogLine>>,
  /// The log shows errors and warnings alone.
  pub log_problems_only: bool,
  /// When the log was read.
  pub log_read: Option<Instant>,
  /// The desktop applications, read when the picker first opens.
  pub apps: Option<Vec<AppEntry>>,
  /// A row highlighted after a jump, and since when.
  pub flash: Option<(String, Instant)>,
  /// How far the content is scrolled.
  pub scroll: f32,
  /// A row to scroll to once it is laid out.
  pub scroll_to: Option<String>,
  /// The last layout.
  pub layout: Layout,
  /// What search searches.
  pub index: Vec<search::Item>,
  /// The default configuration as a YAML tree, for the rows changed
  /// from it.
  pub defaults: Value,
  /// Print JSON lines of what happens, for the GPU harness.
  pub trace: bool,
  /// Reads the outputs over wlr-output-management when IPC cannot; only
  /// the window sets it, never the screenshots (Decision 14).
  pub wayland_outputs: Option<OutputReader>,
  awaiting: Option<Awaiting>,
  known_generation: u64,
  recorder_restore: Option<String>,
  last_status: String,
}

/// Reads the outputs over Wayland, for [`App::wayland_outputs`].
pub type OutputReader = fn() -> Result<Vec<Monitor>, String>;

/// How often the open windows are read again on the Rules page.
const VIEWS_EVERY: Duration = Duration::from_secs(2);

/// The editor of `key`: the schema's, or what list items need.
pub fn editor_for(key: &str) -> Editor {
  if let Some((_, setting)) = schema::find(key) {
    return setting.editor;
  }
  if key.starts_with("pointer.") || key.ends_with(".binding") {
    return Editor::Binding;
  }
  Editor::Text("")
}

/// The label of setting `key`, or the key.
fn label_of(key: &str) -> String {
  schema::find(key).map_or_else(|| key.to_owned(), |(_, s)| s.label.into())
}

impl App {
  /// WCM on `document` holding `config`, asking Shingle at `ipc`.
  pub fn new(
    document: Document,
    config: ShingleConfig,
    ipc: Option<Ipc>,
  ) -> Self {
    let monitors = Monitors {
      live: Vec::new(),
      staged: Vec::new(),
      source: Source::Config,
      selected: 0,
      trial: None,
    };
    let mut app = Self {
      config,
      document,
      history: History::default(),
      page: Page::General,
      search: TextEdit::default(),
      search_selected: 0,
      focus: None,
      nav: None,
      edit: TextEdit::default(),
      errors: BTreeMap::new(),
      pending: BTreeMap::new(),
      hover: None,
      pressed: None,
      drag: None,
      expanded: None,
      status: Status::Ready,
      ipc,
      shingle_file: None,
      monitors,
      recording: None,
      modifiers: Vec::new(),
      picker: None,
      confirm: None,
      preview: None,
      views: None,
      views_read: None,
      shingle_status: None,
      log: None,
      log_problems_only: true,
      log_read: None,
      apps: None,
      flash: None,
      scroll: 0.0,
      scroll_to: None,
      layout: Layout::default(),
      index: Vec::new(),
      defaults: value::tree(&ShingleConfig::default()),
      trace: false,
      wayland_outputs: None,
      awaiting: None,
      known_generation: 0,
      recorder_restore: None,
      last_status: String::new(),
    };
    if let Some(ipc) = &app.ipc
      && let Ok(status) = ipc.config_status()
    {
      app.known_generation = status.generation;
      app.shingle_file = status.path;
    }
    app.reindex();
    app.load_outputs();
    app
  }

  /// Search's items: settings, pages and the bindings.
  fn reindex(&mut self) {
    let bindings =
      keys::inventory(&self.config)
        .into_iter()
        .map(|entry| search::Item {
          target: Target::Binding(entry.id.clone()),
          page: Page::Keys,
          title: entry.action.clone(),
          path: format!("Keys › {}", entry.area.title()),
          key: format!("{} {}", keys::describe(&entry.binding), entry.id),
          help: String::from(entry.binding.clone()),
        });
    let plugins = plugins::GROUPS.iter().flat_map(|group| {
      group.plugins.iter().map(move |plugin| search::Item {
        target: Target::Row(Page::Plugins, format!("plugin.{}", plugin.name)),
        page: Page::Plugins,
        title: plugin.title.to_owned(),
        path: format!("Plugins › {}", group.title),
        key: plugin.name.to_owned(),
        help: plugin.help.to_owned(),
      })
    });
    self.index = search::index(bindings.chain(plugins));
  }

  /// Reads the outputs: from Shingle with their modes, from Wayfire's
  /// IPC, or from the config.
  pub fn load_outputs(&mut self) {
    let asked = self.ipc.as_ref().and_then(|ipc| {
      match ipc.call("shingle/list-outputs", json!(null)) {
        Ok(reply) => Some((monitors::from_shingle(&reply), Source::Shingle)),
        Err(_) => ipc
          .call("window-rules/list-outputs", json!(null))
          .ok()
          .map(|reply| (monitors::from_wayfire(&reply), Source::Wayfire)),
      }
    });
    let (live, source) = asked
      .or_else(|| {
        let read = self.wayland_outputs?;
        let outputs = read()
          .inspect_err(|error| {
            self.emit(json!({"event": "wayland-outputs", "error": error}))
          })
          .ok()?;
        (!outputs.is_empty()).then_some((outputs, Source::Wayland))
      })
      .unwrap_or_else(|| (monitors::from_config(&self.config), Source::Config));
    let names = live
      .iter()
      .map(|monitor| monitor.name.clone())
      .collect::<Vec<_>>();
    self.emit(json!({
      "event": "outputs",
      "source": format!("{source:?}").to_lowercase(),
      "names": names,
    }));
    self.set_outputs(live, source);
  }

  /// Shows `live` as the outputs as they are, dropping the arrangement.
  pub fn set_outputs(&mut self, live: Vec<Monitor>, source: Source) {
    self.monitors.staged = live.clone();
    self.monitors.live = live;
    self.monitors.source = source;
    self.monitors.selected = self
      .monitors
      .selected
      .min(self.monitors.live.len().saturating_sub(1));
  }

  /// The search results for the current query.
  pub fn results(&self) -> Vec<&search::Item> {
    search::search(&self.index, &self.search.text)
  }

  /// The text the status line shows.
  pub fn status_text(&self) -> String {
    let destination = self.document.destination.display();
    match &self.status {
      Status::Ready if self.document.imported() => format!(
        "Imported {}; changes are saved to {destination}",
        self.document.source.display()
      ),
      Status::Ready => format!("Changes are saved to {destination} at once"),
      Status::Saved(reload) => match reload {
        Reload::Waiting => "Saved".to_owned(),
        Reload::Applied => "Saved · Shingle reloaded it".to_owned(),
        Reload::Failed(error) => {
          format!("Saved · Shingle refused it: {error}")
        }
        Reload::NotSeen => match &self.shingle_file {
          Some(path) if !self.writes_shingles_file() => {
            format!("Saved · Shingle reads {}, not this file", path.display())
          }
          _ if !self.config.behavior.auto_reload => {
            "Saved · auto reload is off; Shingle reads it on reload".into()
          }
          _ => "Saved · Shingle has not reloaded it yet".to_owned(),
        },
        Reload::Checked(None) => "Saved".to_owned(),
        Reload::Checked(Some(error)) => format!("Saved, but: {error}"),
      },
      Status::Error(error) => error.clone(),
      Status::Note(note) => note.clone(),
    }
  }

  /// Whether Shingle reads the file WCM writes, as far as known.
  pub fn writes_shingles_file(&self) -> bool {
    let canonical = |path: &PathBuf| {
      std::path::absolute(path).unwrap_or_else(|_| path.clone())
    };
    self.shingle_file.as_ref().is_none_or(|path| {
      canonical(path) == canonical(&self.document.destination)
    })
  }

  /// Prints a JSON line for the harness.
  pub fn emit(&self, event: serde_json::Value) {
    if self.trace {
      println!("{event}");
    }
  }

  /// Applies `new` as the configuration: recorded for undo under
  /// `label` (merging into the last change of `merge`), and written at
  /// once unless a drag is still going.
  pub fn apply(
    &mut self,
    new: ShingleConfig,
    label: &str,
    merge: Option<&str>,
  ) {
    if value::tree(&new) == value::tree(&self.config) {
      return;
    }
    let old = std::mem::replace(&mut self.config, new);
    self.history.record(&old, label, merge);
    self.reindex();
    if self.drag.is_none() {
      self.save();
    }
  }

  /// Writes the configuration and starts asking Shingle about it.
  pub fn save(&mut self) {
    match self.document.save(&self.config) {
      Ok(()) => {
        self.emit(json!({
          "event": "saved",
          "path": self.document.destination.display().to_string(),
        }));
        if self.ipc.is_some() {
          self.awaiting = Some(Awaiting {
            since: Instant::now(),
            base: self.known_generation,
            polled: None,
          });
          self.status = Status::Saved(Reload::Waiting);
        } else {
          self.status =
            Status::Saved(Reload::Checked(self.document.check_written()));
        }
      }
      Err(error) => self.status = Status::Error(error),
    }
  }

  /// Sets setting `key` from typed `text`; on refusal the text and the
  /// reason stay with the field. Returns whether it was taken.
  pub fn set_text(&mut self, key: &str, text: &str) -> bool {
    if let Some(field) = key.strip_prefix("rule:") {
      return self.set_rule_text(key, field, text);
    }
    match value::set_text(&self.config, key, editor_for(key), text) {
      Ok(new) => {
        self.errors.remove(key);
        self.pending.remove(key);
        self.apply(new, &label_of(key), None);
        true
      }
      Err(error) => {
        self.emit(json!({"event": "invalid", "key": key, "error": error}));
        self.errors.insert(key.to_owned(), error);
        self.pending.insert(key.to_owned(), text.to_owned());
        false
      }
    }
  }

  /// Sets `key` to `value` as a whole YAML value.
  pub fn set_value(&mut self, key: &str, value: Value, label: &str) -> bool {
    match value::set(&self.config, key, value) {
      Ok(new) => {
        self.errors.remove(key);
        self.apply(new, label, None);
        true
      }
      Err(error) => {
        self.errors.insert(key.to_owned(), error.clone());
        self.status = Status::Error(error);
        false
      }
    }
  }

  /// What a field of `key` shows when it is not being edited.
  pub fn shown_text(&self, key: &str) -> String {
    if let Some(pending) = self.pending.get(key) {
      return pending.clone();
    }
    if let Some(field) = key.strip_prefix("rule:") {
      return self.rule_text(field).unwrap_or_default();
    }
    let current = value::read(&self.config, key).unwrap_or(Value::Null);
    value::text(&current, editor_for(key))
  }

  /// Gives field `key` the keyboard, committing any other first.
  pub fn focus_field(&mut self, key: &str) {
    let id = format!("field:{key}");
    if self.focus.as_deref() == Some(id.as_str()) {
      return;
    }
    self.commit_focus();
    self.edit = TextEdit::new(&self.shown_text(key));
    self.focus = Some(id);
    self.emit(json!({"event": "focus", "field": key}));
  }

  /// Commits the focused setting field and lets go of the keyboard.
  pub fn commit_focus(&mut self) {
    let Some(focus) = self.focus.take() else {
      return;
    };
    let Some(key) = focus.strip_prefix("field:") else {
      if focus == "picker" {
        self.picker = None;
      }
      return;
    };
    let text = std::mem::take(&mut self.edit).text;
    let unchanged =
      text == self.shown_text(key) && !self.pending.contains_key(key);
    if !unchanged {
      self.set_text(key, &text);
    }
  }

  /// Lets go of the keyboard without committing.
  pub fn cancel_focus(&mut self) {
    if let Some(key) = self
      .focus
      .take()
      .and_then(|focus| focus.strip_prefix("field:").map(str::to_owned))
    {
      self.pending.remove(&key);
      self.errors.remove(&key);
    }
    self.edit = TextEdit::default();
  }

  /// Shows `page`.
  pub fn show_page(&mut self, page: Page) {
    self.commit_focus();
    self.stop_recording(None);
    if self.page != page {
      self.scroll = 0.0;
    }
    self.page = page;
    self.expanded = None;
    if page == Page::Monitors && self.monitors.trial.is_none() {
      self.load_outputs();
    }
    if page == Page::Rules {
      self.load_views(Instant::now());
    }
    if page == Page::Log {
      self.load_log(Instant::now());
    }
    self.emit(json!({"event": "page", "page": page.name()}));
  }

  /// Goes to a search result.
  pub fn jump(&mut self, target: &Target) {
    self.search = TextEdit::default();
    self.search_selected = 0;
    self.focus = None;
    match target {
      Target::Page(page) => self.show_page(*page),
      Target::Setting(key) => {
        if let Some((section, setting)) = schema::find(key) {
          self.show_page(section.page);
          self.scroll_to = Some(key.clone());
          self.flash = Some((key.clone(), Instant::now()));
          if !matches!(
            setting.editor,
            Editor::Switch | Editor::Choice(_) | Editor::Binding
          ) {
            self.focus_field(key);
            self.nav = Some(format!("field:{key}"));
          }
        }
      }
      Target::Binding(id) => {
        self.show_page(Page::Keys);
        self.scroll_to = Some(id.clone());
        self.flash = Some((id.clone(), Instant::now()));
      }
      Target::Row(page, id) => {
        self.show_page(*page);
        self.scroll_to = Some(id.clone());
        self.flash = Some((id.clone(), Instant::now()));
        // The keyboard lands on the row's switch.
        if let Some(name) = id.strip_prefix("plugin.") {
          self.nav = Some(format!("plugin:{name}"));
        }
      }
    }
  }

  /// Undoes the last change.
  pub fn undo(&mut self) {
    self.commit_focus();
    if let Some((config, label)) = self.history.undo(&self.config) {
      self.config = config;
      self.errors.clear();
      self.pending.clear();
      self.reindex();
      self.save();
      self.note_after_save(format!("Undid: {label}"));
    }
  }

  /// Redoes the last undone change.
  pub fn redo(&mut self) {
    self.commit_focus();
    if let Some((config, label)) = self.history.redo(&self.config) {
      self.config = config;
      self.reindex();
      self.save();
      self.note_after_save(format!("Redid: {label}"));
    }
  }

  fn note_after_save(&mut self, note: String) {
    if !matches!(self.status, Status::Error(_)) {
      self.status = Status::Note(note);
    }
  }

  /// Reads the file again, dropping what was not written; undoable.
  pub fn revert_to_file(&mut self) {
    self.cancel_focus();
    match self.document.reread() {
      Ok(config) => {
        let old = std::mem::replace(&mut self.config, config);
        if value::tree(&old) != value::tree(&self.config) {
          self.history.record(&old, "Revert to file", None);
        }
        self.errors.clear();
        self.pending.clear();
        self.reindex();
        self.status = Status::Note(format!(
          "Read {} again",
          self.document.destination.display()
        ));
      }
      Err(error) => self.status = Status::Error(error),
    }
  }

  /// The keys a setting's row edits: its own and its easing curve's.
  fn keys_of(setting: &schema::Setting) -> Vec<&'static str> {
    let mut keys = vec![setting.key];
    if let Editor::Duration {
      easing: Some(easing),
      ..
    } = setting.editor
    {
      keys.push(easing);
    }
    keys
  }

  /// Whether setting `key`, or its easing curve, differs from Shingle's
  /// default.
  #[cfg(test)]
  pub fn changed_from_default(&self, key: &str) -> bool {
    self.changed_in(&value::tree(&self.config), key)
  }

  /// Whether setting `key`, or its easing curve, differs from Shingle's
  /// default in the configuration's `tree`.
  pub fn changed_in(&self, tree: &Value, key: &str) -> bool {
    let Some((_, setting)) = schema::find(key) else {
      return false;
    };
    Self::keys_of(setting).into_iter().any(|key| {
      let default = value::get(&self.defaults, key).unwrap_or(&Value::Null);
      value::get(tree, key).unwrap_or(&Value::Null) != default
    })
  }

  /// `config` with `settings` back at their defaults.
  fn defaults_of<'a>(
    &mut self,
    settings: impl IntoIterator<Item = &'a schema::Setting>,
  ) -> ShingleConfig {
    let mut config = self.config.clone();
    for setting in settings {
      for key in Self::keys_of(setting) {
        let default = value::get(&self.defaults, key)
          .cloned()
          .unwrap_or(Value::Null);
        if let Ok(changed) = value::set(&config, key, default) {
          config = changed;
        }
        self.errors.remove(key);
        self.pending.remove(key);
      }
    }
    config
  }

  /// Resets the settings of section `index` of [`schema::SECTIONS`],
  /// easing curves included.
  pub fn reset_section(&mut self, index: usize) {
    let Some(section) = schema::SECTIONS.get(index) else {
      return;
    };
    let config = self.defaults_of(section.settings);
    self.apply(config, &format!("Reset {}", section.title), None);
    self.note_after_save(format!("{} is back to the defaults", section.title));
  }

  /// Resets setting `key`, and its easing curve, to Shingle's default.
  pub fn reset_setting(&mut self, key: &str) {
    let Some((_, setting)) = schema::find(key) else {
      return;
    };
    let config = self.defaults_of([setting]);
    self.apply(config, &format!("Reset {}", setting.label), None);
    self.note_after_save(format!("{} is back to its default", setting.label));
  }

  /// What a click on target `action` does.
  pub fn activate(&mut self, action: &str) {
    let (verb, argument) = action.split_once(':').unwrap_or((action, ""));
    match verb {
      "page" => {
        if let Some(page) = Page::named(argument) {
          self.search = TextEdit::default();
          self.show_page(page);
        }
      }
      "search" => {
        self.commit_focus();
        self.focus = Some("search".into());
      }
      "result" => {
        let target = argument.parse::<usize>().ok().and_then(|index| {
          self.results().get(index).map(|item| item.target.clone())
        });
        if let Some(target) = target {
          self.jump(&target);
        }
      }
      "clear-search" => {
        self.search = TextEdit::default();
        self.focus = None;
      }
      "undo" => self.undo(),
      "redo" => self.redo(),
      "revert" => self.revert_to_file(),
      "reset" => {
        if let Ok(index) = argument.parse() {
          self.commit_focus();
          self.reset_section(index);
        }
      }
      "reset-key" => {
        self.cancel_focus();
        self.reset_setting(argument);
      }
      "field" => self.focus_field(argument),
      "toggle" => {
        self.commit_focus();
        let current = value::read(&self.config, argument)
          .and_then(|value| value.as_bool())
          .unwrap_or(false);
        self.set_value(argument, Value::Bool(!current), &label_of(argument));
      }
      "choice" | "swatch" | "easing" => {
        self.commit_focus();
        if let Some((key, chosen)) = argument.split_once('=') {
          self.expanded = None;
          self.set_text(key, chosen);
        }
      }
      "select" => {
        self.commit_focus();
        self.expanded = (self.expanded.as_deref() != Some(argument))
          .then(|| argument.to_owned());
      }
      "optional" => {
        self.commit_focus();
        let current =
          value::read(&self.config, argument).unwrap_or(Value::Null);
        let next = match (current.is_null(), editor_for(argument)) {
          (
            true,
            Editor::Optional {
              on, whole: true, ..
            },
          ) => Value::Number((on as u64).into()),
          (true, Editor::Optional { on, .. }) => Value::Number(on.into()),
          _ => Value::Null,
        };
        self.set_value(argument, next, &label_of(argument));
      }
      "record" => self.start_recording(argument),
      "unbind" => {
        self.commit_focus();
        self.set_value(argument, Value::String("none".into()), "Unbind");
      }
      "add-command" => self.add_command(),
      "remove-command" => {
        self.remove_item("commands", argument, "Remove command")
      }
      "add-autostart" => {
        self.push_item("autostart", Value::String(String::new()))
      }
      "remove-autostart" => {
        self.remove_item("autostart", argument, "Remove autostart command")
      }
      "add-rule" => {
        let mut form = rules::rule_for(&OpenView::default());
        form.matcher = Matcher::Simple(Default::default());
        self.add_rule(form, "Added a rule");
      }
      "rule-from" => {
        let view = self
          .views
          .iter()
          .flatten()
          .find(|view| argument.parse::<u64>().is_ok_and(|id| id == view.id));
        if let Some(view) = view.cloned() {
          let note = format!("Added a rule for {}", view.name());
          self.add_rule(rules::rule_for(&view), &note);
        }
      }
      "refresh-views" => self.load_views(Instant::now()),
      "refresh-log" => self.load_log(Instant::now()),
      "log-filter" => {
        self.log_problems_only = argument.ends_with("=problems");
      }
      verb if verb.starts_with("rule-") => self.rule_action(verb, argument),
      "remove-rule" => {
        self.remove_item("window_rules", argument, "Remove rule")
      }
      "pick" => {
        if let Ok(command) = argument.parse() {
          self.open_picker(command);
        }
      }
      "app" => {
        if let Ok(index) = argument.parse::<usize>() {
          self.choose_app(index);
        }
      }
      "close-picker" => {
        self.picker = None;
        self.focus = None;
      }
      "monitor" => {
        if let Ok(index) = argument.parse() {
          self.monitors.selected = index;
        }
      }
      "mode" | "scale" | "transform" | "vrr" | "enable" => {
        self.change_monitor(verb, argument)
      }
      "apply-monitors" => self.apply_monitors(Instant::now()),
      "discard-monitors" => {
        self.monitors.staged = self.monitors.live.clone();
      }
      "keep" => self.keep_monitors(),
      "revert-monitors" => self.revert_monitors(),
      "reload-outputs" => self.load_outputs(),
      "plugin" => self.toggle_plugin(argument, true),
      "plugin-off" => self.toggle_plugin(argument, false),
      "all-plugins" => {
        self.set_value("plugins", Value::Null, "Turn every plugin on");
      }
      "confirm" => {
        if let Some(confirm) = self.confirm.take() {
          self.activate(&confirm.action);
        }
      }
      "cancel" => self.confirm = None,
      "preview" => self.start_preview(argument, Instant::now()),
      _ => {}
    }
  }

  /// Moves the square of duration `key` along its curve from `now`.
  pub fn start_preview(&mut self, key: &str, now: Instant) {
    let length = value::read(&self.config, key)
      .and_then(|value| value::as_f64(&value))
      .unwrap_or(0.0)
      .max(0.0);
    let easing = match editor_for(key) {
      Editor::Duration {
        easing: Some(easing),
        ..
      } => value::read(&self.config, easing)
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default(),
      _ => String::new(),
    };
    self.emit(json!({
      "event": "preview", "key": key, "ms": length, "easing": easing,
    }));
    self.preview = Some(Preview {
      key: key.to_owned(),
      started: now,
      length: Duration::from_secs_f64(length / 1000.0),
    });
  }

  /// Whether something moves at `now`, so the view is rebuilt every
  /// frame.
  pub fn animating(&self, now: Instant) -> bool {
    self
      .preview
      .as_ref()
      .is_some_and(|preview| preview.running(now))
  }

  /// Turns plugin `name` on or off, asking first before turning off one
  /// with a warning when `ask`.
  fn toggle_plugin(&mut self, name: &str, ask: bool) {
    self.commit_focus();
    let on = !self.config.plugin_enabled(name);
    if !on
      && ask
      && let Some(plugin) = plugins::find(name)
      && let Some(warning) = plugin.warning
    {
      self.confirm = Some(Confirm {
        title: format!("Turn off {}?", plugin.title),
        text: warning.to_owned(),
        button: "Turn off".into(),
        action: format!("plugin-off:{name}"),
      });
      self.emit(json!({"event": "confirm", "plugin": name}));
      return;
    }
    let list = plugins::toggled(self.config.plugins.as_deref(), name, on);
    let value = match list {
      Some(list) => {
        Value::Sequence(list.into_iter().map(Value::String).collect())
      }
      None => Value::Null,
    };
    let title = plugins::find(name).map_or(name, |plugin| plugin.title);
    let label = if on {
      format!("Turn on {title}")
    } else {
      format!("Turn off {title}")
    };
    if self.set_value("plugins", value, &label) {
      self.emit(json!({"event": "plugin", "name": name, "on": on}));
    }
  }

  /// Reads the open windows from Shingle, if it can be asked.
  pub fn load_views(&mut self, now: Instant) {
    self.views_read = Some(now);
    let Some(ipc) = &self.ipc else {
      return;
    };
    let views = ipc
      .call("window-rules/list-views", json!(null))
      .ok()
      .map(|reply| OpenView::list(&reply));
    if views != self.views {
      let names = views
        .iter()
        .flatten()
        .map(OpenView::name)
        .collect::<Vec<_>>();
      self.emit(json!({"event": "views", "names": names}));
      self.views = views;
    }
  }

  /// Reads Shingle's config status and recent messages, if it can be
  /// asked.
  pub fn load_log(&mut self, now: Instant) {
    self.log_read = Some(now);
    let Some(ipc) = &self.ipc else {
      return;
    };
    self.shingle_status = ipc.config_status().ok();
    let log = ipc.call("shingle/log", json!(null)).ok().map(|reply| {
      reply
        .get("messages")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|message| {
          Some(LogLine {
            time: message.get("time")?.as_f64()?,
            text: message.get("text")?.as_str()?.to_owned(),
          })
        })
        .collect::<Vec<_>>()
    });
    if log != self.log {
      let problems = log
        .iter()
        .flatten()
        .filter(|line| crate::ui::log::is_problem(&line.text));
      self.emit(json!({"event": "log", "problems": problems.count()}));
      self.log = log;
    }
  }

  /// The open windows rule `index` matches, ignoring its event and
  /// whether it is on; `None` when the windows are not known.
  pub fn rule_matches(&self, index: usize) -> Option<Vec<&OpenView>> {
    let rule = self.config.window_rules.get(index)?;
    let views = self.views.as_ref()?;
    Some(
      views
        .iter()
        .filter(|view| rule.matches_view(&view.properties()))
        .collect(),
    )
  }

  /// The form of rule `index`.
  pub fn rule_form(&self, index: usize) -> Option<RuleForm> {
    self.config.window_rules.get(index).map(RuleForm::of)
  }

  /// The text field `field` of a rule shows: `I.c.N` a condition's
  /// value, `I.matcher` a matcher as text, `I.arg.K` an argument.
  fn rule_text(&self, field: &str) -> Option<String> {
    let mut parts = field.split('.');
    let form = self.rule_form(parts.next()?.parse().ok()?)?;
    match (parts.next()?, parts.next()) {
      ("c", Some(n)) => match &form.matcher {
        Matcher::Simple(simple) => simple
          .conditions
          .get(n.parse::<usize>().ok()?)
          .map(|condition| condition.value.clone()),
        Matcher::Custom(_) => None,
      },
      ("matcher", None) => match form.matcher {
        Matcher::Custom(text) => Some(text),
        Matcher::Simple(simple) => Some(simple.text()),
      },
      ("arg", Some(k)) => form.arguments.get(k.parse::<usize>().ok()?).cloned(),
      _ => None,
    }
  }

  /// Sets the rule text field `key` (`rule:FIELD`) from `text`.
  fn set_rule_text(&mut self, key: &str, field: &str, text: &str) -> bool {
    let mut parts = field.split('.');
    let index = parts.next().and_then(|index| index.parse::<usize>().ok());
    let Some((index, mut form)) =
      index.and_then(|index| Some((index, self.rule_form(index)?)))
    else {
      return false;
    };
    let text = text.trim().to_owned();
    match (parts.next(), parts.next().map(str::parse::<usize>)) {
      (Some("c"), Some(Ok(n))) => {
        if let Matcher::Simple(simple) = &mut form.matcher
          && let Some(condition) = simple.conditions.get_mut(n)
        {
          condition.value = text.clone();
        }
      }
      (Some("matcher"), None) => form.matcher = Matcher::Custom(text.clone()),
      (Some("arg"), Some(Ok(k))) => {
        if let Some(argument) = form.arguments.get_mut(k) {
          *argument = text.clone();
        }
      }
      _ => return false,
    }
    let written = self.write_rule(index, &form, "Window rule", key);
    if !written {
      self.pending.insert(key.to_owned(), text);
    } else {
      self.pending.remove(key);
    }
    written
  }

  /// Writes rule `index` as `form`; a refusal is kept under `key`.
  fn write_rule(
    &mut self,
    index: usize,
    form: &RuleForm,
    label: &str,
    key: &str,
  ) -> bool {
    match value::set(
      &self.config,
      &format!("window_rules.{index}"),
      form.yaml(),
    ) {
      Ok(new) => {
        self.errors.remove(key);
        self.apply(new, label, None);
        true
      }
      Err(error) => {
        self.emit(json!({"event": "invalid", "key": key, "error": error}));
        self.errors.insert(key.to_owned(), error);
        false
      }
    }
  }

  /// Appends `form` as a new rule and says so with `note`.
  fn add_rule(&mut self, form: RuleForm, note: &str) {
    self.commit_focus();
    let index = self.config.window_rules.len();
    if self.write_rule(index, &form, "Add rule", &format!("rule:{index}")) {
      self.scroll_to = Some(format!("rule.{index}"));
      self.flash = Some((format!("rule.{index}"), Instant::now()));
      self.note_after_save(format!(
        "{note}, turned off: choose what it does, then turn it on"
      ));
      self.emit(json!({"event": "rule-added", "index": index,
                       "text": form.text()}));
    }
  }

  /// What a rule control does: `verb` such as `rule-event` with its
  /// `argument`, `I` or `I=VALUE` or `I.N=VALUE`.
  fn rule_action(&mut self, verb: &str, argument: &str) {
    self.commit_focus();
    self.expanded = None;
    let (target, chosen) = argument.split_once('=').unwrap_or((argument, ""));
    let mut parts = target.split('.');
    let Some(index) = parts.next().and_then(|index| index.parse().ok()) else {
      return;
    };
    let item = parts.next().and_then(|n| n.parse::<usize>().ok());
    match verb {
      "rule-up" => {
        if index > 0 {
          self.move_rule(index, index - 1);
        }
        return;
      }
      "rule-down" => {
        self.move_rule(index, index + 1);
        return;
      }
      "rule-remove" => {
        self.remove_item("window_rules", &index.to_string(), "Remove rule");
        return;
      }
      _ => {}
    }
    let Some(mut form) = self.rule_form(index) else {
      return;
    };
    let output = self
      .monitors
      .live
      .first()
      .map_or_else(|| "DP-1".to_owned(), |monitor| monitor.name.clone());
    let mut focus = None;
    let label = match verb {
      "rule-toggle" => {
        form.enabled = !form.enabled;
        if form.enabled {
          "Turn on rule"
        } else {
          "Turn off rule"
        }
      }
      "rule-event" => {
        if let Some(event) = shingle_config::RuleEvent::named(chosen) {
          form.event = event;
        }
        "Rule event"
      }
      "rule-action" => {
        if let Some(kind) = ActionKind::named(chosen) {
          form = form.with_action(kind, &output);
        }
        "Rule action"
      }
      "rule-slot" => {
        form.arguments = vec![chosen.to_owned()];
        "Rule action"
      }
      "rule-as-text" => {
        if let Matcher::Simple(simple) = &form.matcher {
          form.matcher = Matcher::Custom(simple.text());
        }
        "Rule matcher"
      }
      "rule-as-list" => {
        form.matcher = Matcher::Simple(Default::default());
        "Rule matcher"
      }
      _ => {
        let Matcher::Simple(simple) = &mut form.matcher else {
          return;
        };
        match (verb, item) {
          ("rule-join", _) => simple.any = chosen == "any",
          ("rule-add-cond", _) => {
            simple.conditions.push(shingle_config::Condition {
              field: shingle_config::MatchField::AppId,
              contains: false,
              value: String::new(),
            });
            focus =
              Some(format!("rule:{index}.c.{}", simple.conditions.len() - 1));
          }
          ("rule-remove-cond", Some(n)) if n < simple.conditions.len() => {
            simple.conditions.remove(n);
            self.errors.retain(|key, _| !key.starts_with("rule:"));
            self.pending.retain(|key, _| !key.starts_with("rule:"));
          }
          ("rule-field", Some(n)) => {
            if let (Some(condition), Some(field)) =
              (simple.conditions.get_mut(n), rules::field_named(chosen))
            {
              if field == shingle_config::MatchField::Type
                && condition.field != field
              {
                condition.value = "toplevel".into();
              }
              condition.field = field;
            }
          }
          ("rule-op", Some(n)) => {
            if let Some(condition) = simple.conditions.get_mut(n) {
              condition.contains = chosen == "contains";
            }
          }
          ("rule-type", Some(n)) => {
            if let Some(condition) = simple.conditions.get_mut(n) {
              condition.value = chosen.to_owned();
            }
          }
          _ => return,
        }
        "Rule matcher"
      }
    };
    if self.write_rule(index, &form, label, &format!("rule:{index}")) {
      let matches = self
        .rule_matches(index)
        .unwrap_or_default()
        .into_iter()
        .map(OpenView::name)
        .collect::<Vec<_>>();
      self.emit(json!({"event": "rule", "index": index,
                       "text": form.text(), "enabled": form.enabled,
                       "matches": matches}));
      if let Some(key) = focus {
        self.focus_field(&key);
      }
    }
  }

  /// The place a rule dragged to height `y` of the window drops into.
  pub fn rule_drop(&self, y: f32) -> usize {
    let content = y - self.layout.viewport.y + self.scroll;
    self
      .layout
      .rows
      .iter()
      .filter(|(row, _)| {
        row
          .strip_prefix("rule.")
          .is_some_and(|index| index.parse::<usize>().is_ok())
      })
      .filter(|(_, area)| area.y + area.height / 2.0 < content)
      .count()
  }

  /// Moves rule `from` to place `to` among the rest; the order is the
  /// order Shingle applies them in.
  pub fn move_rule(&mut self, from: usize, to: usize) {
    let count = self.config.window_rules.len();
    let to = to.min(count.saturating_sub(1));
    if from >= count || from == to {
      return;
    }
    self.cancel_focus();
    let mut tree = value::tree(&self.config);
    if let Some(Value::Sequence(items)) = top_level(&mut tree, "window_rules") {
      let item = items.remove(from);
      items.insert(to, item);
    }
    match value::from_tree(tree, &self.config) {
      Ok(new) => {
        self.errors.retain(|key, _| !key.starts_with("rule:"));
        self.pending.retain(|key, _| !key.starts_with("rule:"));
        self.apply(new, "Move rule", None);
        self.flash = Some((format!("rule.{to}"), Instant::now()));
        self.emit(json!({"event": "rule-moved", "from": from, "to": to}));
      }
      Err(error) => self.status = Status::Error(error),
    }
  }

  fn push_item(&mut self, list: &str, item: Value) {
    self.commit_focus();
    let mut tree = value::tree(&self.config);
    let Some(Value::Sequence(items)) = top_level(&mut tree, list) else {
      return;
    };
    let index = items.len();
    items.push(item);
    match value::from_tree(tree, &self.config) {
      Ok(new) => {
        self.apply(new, "Add", None);
        let key = match list {
          "commands" => format!("{list}.{index}.command"),
          _ => format!("{list}.{index}"),
        };
        self.focus_field(&key);
      }
      Err(error) => self.status = Status::Error(error),
    }
  }

  fn remove_item(&mut self, list: &str, index: &str, label: &str) {
    self.cancel_focus();
    let Ok(index) = index.parse::<usize>() else {
      return;
    };
    let mut tree = value::tree(&self.config);
    if let Some(Value::Sequence(items)) = top_level(&mut tree, list)
      && index < items.len()
    {
      items.remove(index);
    }
    match value::from_tree(tree, &self.config) {
      Ok(new) => {
        // Rule fields are named by the rule's place, which moves.
        let prefix = match list {
          "window_rules" => "rule:".to_owned(),
          _ => format!("{list}."),
        };
        self.errors.retain(|key, _| !key.starts_with(&prefix));
        self.pending.retain(|key, _| !key.starts_with(&prefix));
        self.apply(new, label, None);
      }
      Err(error) => self.status = Status::Error(error),
    }
  }

  fn add_command(&mut self) {
    // A free chord, so that the new row is no conflict.
    let used = keys::inventory(&self.config);
    let binding = (1..=12)
      .map(|number| format!("super+ctrl+f{number}"))
      .find(|text| {
        let chord = Binding::try_from(text.clone())
          .ok()
          .and_then(|binding| keys::chord(&binding));
        !used
          .iter()
          .any(|entry| keys::chord(&entry.binding) == chord)
      })
      .unwrap_or_else(|| "none".into());
    let item = serde_yaml::to_value(json!({
      "binding": binding,
      "command": "",
      "repeatable": false,
      "on_release": false,
      "always": false,
    }))
    .unwrap_or(Value::Null);
    self.push_item("commands", item);
  }

  /// Opens the picker that sets command `command` to an application's.
  pub fn open_picker(&mut self, command: usize) {
    self.commit_focus();
    if self.apps.is_none() {
      self.apps = Some(desktop_apps());
    }
    self.picker = Some(Picker {
      command,
      query: TextEdit::default(),
      selected: 0,
    });
    self.focus = Some("picker".into());
  }

  /// The applications matching the picker's query.
  pub fn picked(&self) -> Vec<&AppEntry> {
    let query = self
      .picker
      .as_ref()
      .map(|picker| picker.query.text.to_lowercase())
      .unwrap_or_default();
    self
      .apps
      .iter()
      .flatten()
      .filter(|app| {
        query.split_whitespace().all(|word| {
          app.name.to_lowercase().contains(word)
            || app.command.to_lowercase().contains(word)
        })
      })
      .collect()
  }

  fn choose_app(&mut self, index: usize) {
    let command = self.picked().get(index).map(|app| app.command.clone());
    let Some(picker) = self.picker.take() else {
      return;
    };
    self.focus = None;
    if let Some(command) = command {
      self.set_text(&format!("commands.{}.command", picker.command), &command);
    }
  }

  /// Starts recording binding `id`: the next chord pressed in the window
  /// becomes it. Shingle is asked to pass every chord to the window
  /// meanwhile, its own bindings too.
  pub fn start_recording(&mut self, id: &str) {
    self.commit_focus();
    self.recording = Some(id.to_owned());
    self.emit(json!({"event": "recording", "id": id}));
    let Some(ipc) = &self.ipc else {
      return;
    };
    let previous = ipc
      .call("wayfire/get-config-option", json!({"option": INHIBIT}))
      .ok()
      .and_then(|reply| reply.get("value")?.as_str().map(str::to_owned));
    let Some(previous) = previous else {
      return;
    };
    let mine = format!("title is \"{TITLE}\"");
    let combined = match previous.trim() {
      "" | "none" => mine,
      _ => format!("({previous}) | {mine}"),
    };
    if ipc
      .call("wayfire/set-config-options", json!({INHIBIT: combined}))
      .is_ok()
    {
      self.recorder_restore = Some(previous);
    }
  }

  /// Ends recording, setting the binding to `binding` when given.
  pub fn stop_recording(&mut self, binding: Option<Binding>) {
    let Some(id) = self.recording.take() else {
      return;
    };
    if let (Some(ipc), Some(previous)) =
      (&self.ipc, self.recorder_restore.take())
    {
      let _ =
        ipc.call("wayfire/set-config-options", json!({INHIBIT: previous}));
    }
    if let Some(binding) = binding {
      let text = String::from(binding.clone());
      if self.set_value(&id, Value::String(text), "Binding") {
        let entries = keys::inventory(&self.config);
        let others = keys::conflicts_of(&entries, &id);
        let note = match others.first() {
          Some(other) => format!(
            "{} is also bound to: {}",
            keys::describe(&binding),
            other.action
          ),
          None => format!("Bound to {}", keys::describe(&binding)),
        };
        self.note_after_save(note);
      }
    }
    self.emit(json!({"event": "recorded", "id": id}));
  }

  fn change_monitor(&mut self, verb: &str, argument: &str) {
    // Segmented controls name their choice `=VALUE`.
    let argument = argument.trim_start_matches('=');
    let index = self.monitors.selected;
    let Some(monitor) = self.monitors.staged.get_mut(index) else {
      return;
    };
    match verb {
      "mode" => {
        if let Some(mode) = argument
          .parse::<usize>()
          .ok()
          .and_then(|index| monitor.modes.get(index))
        {
          monitor.mode = *mode;
        }
        self.expanded = None;
      }
      "scale" => {
        if let Ok(scale) = argument.parse::<f64>()
          && scale > 0.0
        {
          monitor.scale = scale;
        }
      }
      "transform" => monitor.transform = argument.to_owned(),
      "vrr" => monitor.vrr = !monitor.vrr,
      "enable" => monitor.enabled = !monitor.enabled,
      _ => {}
    }
  }

  /// Writes the arranged outputs and starts the keep-or-revert trial.
  pub fn apply_monitors(&mut self, now: Instant) {
    let previous = self.config.clone();
    let new =
      monitors::write(&self.config, &self.monitors.staged, &self.monitors.live);
    if let Err(error) = new.validate() {
      self.status = Status::Error(value::clean(&error.to_string()));
      return;
    }
    self.apply(new, "Monitors", None);
    self.monitors.trial = Some(Trial::new(previous, now));
    self.emit(json!({"event": "trial"}));
  }

  /// Keeps an applied layout.
  pub fn keep_monitors(&mut self) {
    if self.monitors.trial.take().is_some() {
      self.load_outputs();
      self.status = Status::Note("Kept the new layout".into());
    }
  }

  /// Puts the outputs back as they were before the trial.
  pub fn revert_monitors(&mut self) {
    if let Some(trial) = self.monitors.trial.take() {
      self.apply(trial.previous, "Revert monitors", None);
      self.monitors.staged = self.monitors.live.clone();
      self.note_after_save("Put the outputs back".into());
    }
  }

  /// Time passing: asks Shingle about the last write, reverts a trial
  /// that ran out and ends a highlight.
  pub fn tick(&mut self, now: Instant) {
    let due = self.awaiting.as_ref().is_some_and(|awaiting| {
      awaiting
        .polled
        .is_none_or(|polled| now.duration_since(polled) >= POLL)
    });
    if due && let Some(awaiting) = self.awaiting.clone() {
      self.poll_reload(awaiting, now);
    }
    if self
      .monitors
      .trial
      .as_ref()
      .is_some_and(|trial| now >= trial.deadline)
    {
      self.revert_monitors();
    }
    if self
      .flash
      .as_ref()
      .is_some_and(|(_, since)| now.duration_since(*since) > FLASH)
    {
      self.flash = None;
    }
    if self
      .preview
      .as_ref()
      .is_some_and(|preview| !preview.running(now))
    {
      self.preview = None;
    }
    if self.page == Page::Rules
      && self
        .views_read
        .is_some_and(|read| now.duration_since(read) >= VIEWS_EVERY)
    {
      self.load_views(now);
    }
    if self.page == Page::Log
      && self
        .log_read
        .is_some_and(|read| now.duration_since(read) >= VIEWS_EVERY)
    {
      self.load_log(now);
    }
    let text = self.status_text();
    if text != self.last_status {
      self.emit(json!({"event": "status", "text": text}));
      self.last_status = text;
    }
  }

  fn poll_reload(&mut self, awaiting: Awaiting, now: Instant) {
    let status = self.ipc.as_ref().map(Ipc::config_status);
    match status {
      Some(Ok(status)) if status.generation > awaiting.base => {
        self.known_generation = status.generation;
        if status.path.is_some() {
          self.shingle_file = status.path;
        }
        self.awaiting = None;
        self.status = Status::Saved(match status.error {
          Some(error) => Reload::Failed(error),
          None => Reload::Applied,
        });
        if self.monitors.trial.is_some() {
          let staged = self.monitors.staged.clone();
          self.load_outputs();
          self.monitors.staged = staged;
        }
      }
      Some(Ok(_)) if now.duration_since(awaiting.since) < RELOAD_WAIT => {
        self.awaiting = Some(Awaiting {
          polled: Some(now),
          ..awaiting
        });
      }
      Some(Ok(_)) => {
        self.awaiting = None;
        self.status = Status::Saved(Reload::NotSeen);
      }
      _ => {
        self.awaiting = None;
        self.status =
          Status::Saved(Reload::Checked(self.document.check_written()));
      }
    }
  }

  /// A new layout: scrolls to a row waiting for it. Returns whether the
  /// scroll changed.
  pub fn laid_out(&mut self, layout: Layout) -> bool {
    self.layout = layout;
    let before = self.scroll;
    if let Some(key) = self.scroll_to.take()
      && let Some((_, area)) =
        self.layout.rows.iter().find(|(row, _)| *row == key)
    {
      self.scroll = area.y - 24.0;
    }
    self.scroll = self.scroll.clamp(0.0, self.layout.max_scroll());
    self.scroll != before
  }

  /// The pointer moved to (`x`, `y`).
  pub fn pointer_moved(&mut self, x: f32, y: f32) {
    self.hover = self.layout.hit(x, y).map(|hit| hit.action.clone());
    match self.drag.clone() {
      Some(Drag::Slider { key, editor, track }) => {
        self.slide(&key, editor, &track, x);
      }
      Some(Drag::Rule { index, .. }) => {
        self.drag = Some(Drag::Rule { index, y });
      }
      Some(Drag::Monitor {
        index,
        grab,
        fit,
        canvas,
      }) => {
        let (layout_x, layout_y) =
          fit.to_layout(x - canvas.x - grab.0, y - canvas.y - grab.1);
        let (snapped_x, snapped_y) = monitors::snap(
          &self.monitors.staged,
          index,
          layout_x,
          layout_y,
          SNAP,
        );
        if let Some(monitor) = self.monitors.staged.get_mut(index) {
          monitor.x = snapped_x;
          monitor.y = snapped_y;
        }
      }
      None => {}
    }
  }

  fn slide(&mut self, key: &str, editor: Editor, track: &Area, x: f32) {
    let (min, max, step) = match editor {
      Editor::Slider { min, max, step, .. } => (min, max, step),
      Editor::Duration { max, .. } => {
        (0.0, max, if max > 2000.0 { 50.0 } else { 10.0 })
      }
      Editor::Optional { min, max, step, .. } => (min, max, step),
      _ => return,
    };
    let fraction = ((x - track.x) / track.width.max(1.0)).clamp(0.0, 1.0);
    let raw = min + f64::from(fraction) * (max - min);
    let stepped = ((raw - min) / step).round() * step + min;
    let shown = value::format_number(stepped.clamp(min, max));
    if let Ok(new) = value::set_text(&self.config, key, editor, &shown) {
      self.errors.remove(key);
      self.pending.remove(key);
      self.apply(new, &label_of(key), Some(key));
    }
  }

  /// A button went down at (`x`, `y`).
  pub fn pointer_pressed(&mut self, x: f32, y: f32) {
    self.nav = None;
    let hit = self.layout.hit(x, y).cloned();
    self.pressed = hit.as_ref().map(|hit| hit.action.clone());
    let Some(hit) = hit else {
      self.commit_focus();
      self.expanded = None;
      return;
    };
    match self.focus.clone() {
      Some(focus) if focus == "search" => {
        if hit.action != "search" && !hit.action.starts_with("result:") {
          self.focus = None;
        }
      }
      Some(focus) if focus.starts_with("field:") && focus != hit.action => {
        self.commit_focus();
      }
      _ => {}
    }
    if let Some(key) = hit.action.strip_prefix("slider:") {
      let key = key.to_owned();
      let editor = editor_for(&key);
      self.drag = Some(Drag::Slider {
        key: key.clone(),
        editor,
        track: hit.area,
      });
      self.slide(&key, editor, &hit.area, x);
    } else if let Some(index) = hit.action.strip_prefix("rule-grip:")
      && let Ok(index) = index.parse::<usize>()
    {
      self.commit_focus();
      self.drag = Some(Drag::Rule { index, y });
    } else if let Some(index) = hit.action.strip_prefix("monitor:")
      && let Ok(index) = index.parse::<usize>()
    {
      self.monitors.selected = index;
      let canvas = self.layout.find("canvas").map(|hit| hit.area);
      if let (Some(canvas), Some(monitor)) =
        (canvas, self.monitors.staged.get(index))
      {
        let fit = Fit::new(
          &self.monitors.staged,
          canvas.width,
          canvas.height,
          CANVAS_MARGIN,
        );
        let (corner_x, corner_y) = fit.to_canvas(monitor.x, monitor.y);
        self.drag = Some(Drag::Monitor {
          index,
          grab: (x - canvas.x - corner_x, y - canvas.y - corner_y),
          fit,
          canvas,
        });
      }
    }
  }

  /// The button came up at (`x`, `y`).
  pub fn pointer_released(&mut self, x: f32, y: f32) {
    let pressed = self.pressed.take();
    if let Some(drag) = self.drag.take() {
      match drag {
        Drag::Slider { .. } => {
          self.history.seal();
          self.save();
        }
        Drag::Rule { index, .. } => {
          let to = self.rule_drop(y);
          self.move_rule(index, to);
        }
        Drag::Monitor { .. } => {}
      }
      return;
    }
    let hit = self.layout.hit(x, y).map(|hit| hit.action.clone());
    if let (Some(pressed), Some(hit)) = (pressed, hit)
      && pressed == hit
    {
      self.activate(&hit);
    }
  }

  /// The wheel scrolled the content by `dy` pixels; up is positive.
  pub fn scrolled(&mut self, dy: f32) {
    self.scroll = (self.scroll - dy).clamp(0.0, self.layout.max_scroll());
  }

  /// A key went down or up.
  pub fn key(&mut self, input: &KeyInput) {
    if !input.pressed {
      return;
    }
    let control = self.modifiers.contains(&Modifier::Control);
    if self.recording.is_some() {
      self.recording_key(input);
      return;
    }
    if self.confirm.is_some() {
      match input.named {
        Named::Enter => self.activate("confirm"),
        Named::Escape => self.confirm = None,
        _ => {}
      }
      return;
    }
    if self.monitors.trial.is_some() {
      match input.named {
        Named::Enter => self.keep_monitors(),
        Named::Escape => self.revert_monitors(),
        _ => {}
      }
      return;
    }
    if self.picker.is_some() {
      self.picker_key(input);
      return;
    }
    let shift = self.modifiers.contains(&Modifier::Shift);
    match self.focus.clone().as_deref() {
      Some("search") if input.named == Named::Tab => {
        self.focus = None;
        self.nav = Some("search".into());
        self.nav_step(!shift);
      }
      Some("search") => self.search_key(input, control),
      Some(field) if field.starts_with("field:") => match input.named {
        Named::Escape => self.cancel_focus(),
        Named::Enter => self.commit_focus(),
        Named::Tab => {
          self.commit_focus();
          self.nav = Some(field.to_owned());
          self.nav_step(!shift);
        }
        _ => {
          if let Some(edit) = edit_of(input, control) {
            self.edit.apply(edit);
          }
        }
      },
      _ => self.global_key(input, control),
    }
  }

  fn recording_key(&mut self, input: &KeyInput) {
    match input.named {
      Named::Escape => {
        self.stop_recording(None);
        self.status = Status::Note("Recording cancelled".into());
      }
      Named::Backspace if self.modifiers.is_empty() => {
        self.stop_recording(Some(Binding::disabled()));
      }
      _ => {
        if let Some(binding) = input
          .code
          .and_then(|code| keys::recorded(code, &self.modifiers))
        {
          self.stop_recording(Some(binding));
        }
      }
    }
  }

  fn search_key(&mut self, input: &KeyInput, control: bool) {
    let count = self.results().len();
    match input.named {
      Named::Escape => {
        self.search = TextEdit::default();
        self.focus = None;
      }
      Named::Enter => {
        let target = self
          .results()
          .get(self.search_selected)
          .map(|item| item.target.clone());
        if let Some(target) = target {
          self.jump(&target);
        }
      }
      Named::Down if count > 0 => {
        self.search_selected = (self.search_selected + 1).min(count - 1);
      }
      Named::Up => {
        self.search_selected = self.search_selected.saturating_sub(1)
      }
      _ => {
        if let Some(edit) = edit_of(input, control)
          && self.search.apply(edit)
        {
          self.search_selected = 0;
          self.scroll = 0.0;
        }
      }
    }
  }

  fn picker_key(&mut self, input: &KeyInput) {
    let count = self.picked().len();
    let Some(picker) = &mut self.picker else {
      return;
    };
    match input.named {
      Named::Escape => {
        self.picker = None;
        self.focus = None;
      }
      Named::Enter => {
        let selected = picker.selected;
        self.choose_app(selected);
      }
      Named::Down if count > 0 => {
        picker.selected = (picker.selected + 1).min(count - 1)
      }
      Named::Up => picker.selected = picker.selected.saturating_sub(1),
      _ => {
        if let Some(edit) = edit_of(input, false)
          && picker.query.apply(edit)
        {
          picker.selected = 0;
        }
      }
    }
  }

  fn global_key(&mut self, input: &KeyInput, control: bool) {
    let shift = self.modifiers.contains(&Modifier::Shift);
    let letter = input.text.as_deref().map(str::to_lowercase);
    match (control, letter.as_deref(), input.named) {
      (true, Some("f"), _) => self.focus = Some("search".into()),
      (true, Some("z"), _) if shift => self.redo(),
      (true, Some("z"), _) => self.undo(),
      (true, Some("y"), _) => self.redo(),
      (_, _, Named::Escape) if self.expanded.is_some() => self.expanded = None,
      (_, _, Named::Escape) => self.nav = None,
      (_, _, Named::Tab) => self.nav_step(!shift),
      (_, _, Named::Enter) if self.nav.is_some() => self.nav_activate(),
      (false, Some(" "), Named::Other) if self.nav.is_some() => {
        self.nav_activate()
      }
      (_, _, Named::Up | Named::Down) if self.nav.is_some() => {
        self.nav_vertical(input.named == Named::Down)
      }
      (_, _, Named::Left | Named::Right) if self.nav.is_some() => {
        self.nav_horizontal(input.named == Named::Right)
      }
      // Enter on a binding search jumped to records it.
      (_, _, Named::Enter) if self.page == Page::Keys => {
        let flashed = self.flash.as_ref().map(|(id, _)| id.clone());
        if let Some(id) = flashed {
          self.start_recording(&id);
        }
      }
      (_, _, Named::PageDown) => {
        self.scrolled(-self.layout.viewport.height * 0.8)
      }
      (_, _, Named::PageUp) => self.scrolled(self.layout.viewport.height * 0.8),
      (_, _, Named::Down) => self.scrolled(-48.0),
      (_, _, Named::Up) => self.scrolled(48.0),
      (false, Some(text), Named::Other)
        if !text.trim().is_empty()
          && !self.modifiers.contains(&Modifier::Super)
          && !self.modifiers.contains(&Modifier::Alt) =>
      {
        // Typing anywhere searches; `/` only opens the field.
        self.focus = Some("search".into());
        if text != "/" {
          let typed = input.text.clone().unwrap_or_default();
          self.search.apply(Edit::Insert(typed));
        }
      }
      _ => {}
    }
  }
}

impl App {
  /// The targets Tab moves through, in order: those of an open prompt
  /// alone, else every target but the backdrops.
  fn navigable(&self) -> Vec<Hit> {
    let all = &self.layout.all;
    let start = all
      .iter()
      .position(|hit| hit.action == "overlay")
      .map_or(0, |overlay| overlay + 1);
    all[start..]
      .iter()
      .filter(|hit| !matches!(hit.action.as_str(), "overlay" | "canvas"))
      .cloned()
      .collect()
  }

  /// Moves the keyboard to the next target, or the previous one.
  pub fn nav_step(&mut self, forward: bool) {
    let targets = self.navigable();
    let count = targets.len();
    if count == 0 {
      return;
    }
    let current = self
      .nav
      .as_ref()
      .and_then(|nav| targets.iter().position(|hit| hit.action == *nav));
    let next = match (current, forward) {
      (Some(index), true) => (index + 1) % count,
      (Some(index), false) => (index + count - 1) % count,
      (None, true) => 0,
      (None, false) => count - 1,
    };
    self.nav_to(&targets[next]);
  }

  /// Puts the keyboard on `hit`, scrolled into view; a text field takes
  /// the keyboard for typing at once.
  fn nav_to(&mut self, hit: &Hit) {
    self.nav = Some(hit.action.clone());
    if hit.content {
      let viewport = self.layout.viewport;
      let top = hit.area.y - viewport.y + self.layout.scroll;
      let bottom = top + hit.area.height;
      if top < self.scroll + 8.0 {
        self.scroll = top - 24.0;
      } else if bottom > self.scroll + viewport.height - 8.0 {
        self.scroll = bottom - viewport.height + 24.0;
      }
      self.scroll = self.scroll.clamp(0.0, self.layout.max_scroll());
    }
    if let Some(key) = hit.action.strip_prefix("field:") {
      self.focus_field(key);
    } else if hit.action == "search" {
      self.commit_focus();
      self.focus = Some("search".into());
    }
    self.emit(json!({"event": "nav", "target": hit.action}));
  }

  /// What Enter or Space does on the keyboard's target: what a click
  /// does, and a slider gives its field the keyboard.
  pub fn nav_activate(&mut self) {
    let Some(action) = self.nav.clone() else {
      return;
    };
    if let Some(key) = action.strip_prefix("slider:") {
      self.focus_field(key);
      self.nav = Some(format!("field:{key}"));
    } else if action == "search" {
      self.focus = Some("search".into());
    } else {
      self.emit(json!({"event": "activate", "target": action}));
      self.activate(&action);
    }
  }

  /// Up or Down: the next page in the sidebar, else the first target of
  /// the row above or below.
  fn nav_vertical(&mut self, down: bool) {
    let Some(action) = self.nav.clone() else {
      return;
    };
    if let Some(name) = action.strip_prefix("page:") {
      let pages = Page::ALL;
      let index = pages.iter().position(|page| page.name() == name);
      let next = match (index, down) {
        (Some(index), true) => pages.get(index + 1),
        (Some(index), false) => index.checked_sub(1).and_then(|i| pages.get(i)),
        (None, _) => None,
      };
      if let Some(page) = next {
        self.search = TextEdit::default();
        self.show_page(*page);
        self.nav = Some(format!("page:{}", page.name()));
      }
      return;
    }
    let targets = self.navigable();
    let Some(current) = targets.iter().position(|hit| hit.action == action)
    else {
      return;
    };
    let row_of = |hit: &Hit| {
      let y = hit.area.y - self.layout.viewport.y + self.layout.scroll;
      self
        .layout
        .rows
        .iter()
        .filter(|(_, area)| area.y <= y && y < area.y + area.height)
        .map(|(row, _)| row.clone())
        .next_back()
    };
    let here = row_of(&targets[current]);
    let found = if down {
      targets[current + 1..]
        .iter()
        .find(|hit| hit.content && row_of(hit) != here)
    } else {
      // The first target of the row above.
      let above = targets[..current]
        .iter()
        .rev()
        .find(|hit| hit.content && row_of(hit) != here)
        .map(row_of);
      above.and_then(|above| {
        targets[..current]
          .iter()
          .find(|hit| hit.content && row_of(hit) == above)
      })
    };
    if let Some(hit) = found.cloned() {
      self.nav_to(&hit);
    }
  }

  /// Left or Right: a slider steps its value, anything else moves to
  /// the target beside it.
  fn nav_horizontal(&mut self, right: bool) {
    let Some(action) = self.nav.clone() else {
      return;
    };
    let Some(key) = action.strip_prefix("slider:") else {
      self.nav_step(right);
      return;
    };
    let current =
      value::read(&self.config, key).and_then(|value| value::as_f64(&value));
    let (min, max, step, unit) = match editor_for(key) {
      Editor::Slider {
        min,
        max,
        step,
        unit,
      }
      | Editor::Optional {
        min,
        max,
        step,
        unit,
        ..
      } => (min, max, step, unit),
      Editor::Duration { max, .. } => (
        0.0,
        max,
        if max > 2000.0 { 50.0 } else { 10.0 },
        schema::Unit::Ms,
      ),
      _ => return,
    };
    let Some(current) = current else {
      return;
    };
    let shown = unit.shown(current);
    let next = if right { shown + step } else { shown - step };
    let next = ((next - min) / step).round() * step + min;
    self.set_text(key, &value::format_number(next.clamp(min, max)));
  }
}

/// The top-level list `key` of `tree`, for changing it.
fn top_level<'a>(tree: &'a mut Value, key: &str) -> Option<&'a mut Value> {
  match tree {
    Value::Mapping(map) => map.get_mut(key),
    _ => None,
  }
}

/// What a key does in a text field.
fn edit_of(input: &KeyInput, control: bool) -> Option<Edit> {
  Some(match input.named {
    Named::Backspace if control => Edit::DeleteWord,
    Named::Backspace => Edit::Backspace,
    Named::Delete => Edit::Delete,
    Named::Left => Edit::Left,
    Named::Right => Edit::Right,
    Named::Home => Edit::Home,
    Named::End => Edit::End,
    _ if control => match input.text.as_deref() {
      Some("a" | "A") => Edit::SelectAll,
      _ => return None,
    },
    _ => Edit::Insert(input.text.clone()?),
  })
}

/// The desktop applications, as the launcher finds them.
fn desktop_apps() -> Vec<AppEntry> {
  use shingle_launcher::index::{EntryKind, SearchPaths, scan};
  let paths = SearchPaths::from_env(|name| std::env::var_os(name));
  scan(&paths)
    .entries
    .into_iter()
    .filter(|entry| entry.kind == EntryKind::Application)
    .map(|entry| AppEntry {
      name: entry.name,
      command: entry.command,
    })
    .collect()
}

#[cfg(test)]
mod tests;
