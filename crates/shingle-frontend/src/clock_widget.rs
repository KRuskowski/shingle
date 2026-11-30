//! Runs `shingle-clock`, the desktop clock and calendar widget
//! (docs/design/clock-widget.md), while `clock_widget.enabled` is set:
//! from session start, again when it crashes but at most once a minute,
//! stopped when the option is turned off and restarted when the section
//! changes, since the widget reads its options once.

use std::{
  ffi::OsString,
  io,
  process::{Child, ExitStatus},
  time::{Duration, Instant},
};

use shingle_config::ClockWidgetConfig;

/// The variable naming the widget's program instead of `shingle-clock`,
/// for tests and debug builds.
pub const CLOCK_VARIABLE: &str = "SHINGLE_CLOCK";

/// The shortest time from one start to a restart after a crash.
pub const RESTART_INTERVAL: Duration = Duration::from_secs(60);

/// The program to run: `$SHINGLE_CLOCK`, else `shingle-clock` on `PATH`.
pub fn program() -> OsString {
  std::env::var_os(CLOCK_VARIABLE)
    .filter(|value| !value.is_empty())
    .unwrap_or_else(|| "shingle-clock".into())
}

/// A started widget process.
pub trait Process {
  /// Its exit status once it has exited, reaping it.
  fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
  /// Asks it to exit (SIGTERM).
  fn terminate(&mut self);
}

impl Process for Child {
  fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
    Child::try_wait(self)
  }

  fn terminate(&mut self) {
    // Only an unreaped child of ours: its PID cannot have been reused.
    if let Ok(None) = Child::try_wait(self) {
      let pid = rustix::process::Pid::from_child(self);
      let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
  }
}

/// Starts a widget process.
pub type Spawn<'a> = dyn FnMut() -> io::Result<Box<dyn Process>> + 'a;

/// The widget's supervisor.
pub struct ClockWidget {
  config: ClockWidgetConfig,
  running: Option<Box<dyn Process>>,
  /// Processes asked to exit and not reaped yet.
  stopping: Vec<Box<dyn Process>>,
  started: Option<Instant>,
  restart_at: Option<Instant>,
}

impl ClockWidget {
  /// The supervisor for `config`; nothing runs before
  /// [`ClockWidget::start`].
  pub fn new(config: ClockWidgetConfig) -> Self {
    Self {
      config,
      running: None,
      stopping: Vec::new(),
      started: None,
      restart_at: None,
    }
  }

  /// Whether a widget process runs.
  pub fn running(&self) -> bool {
    self.running.is_some()
  }

  /// When [`ClockWidget::poll`] next has to start the widget again.
  pub fn deadline(&self) -> Option<Instant> {
    self.restart_at
  }

  fn launch(&mut self, now: Instant, spawn: &mut Spawn) {
    self.started = Some(now);
    self.restart_at = None;
    match spawn() {
      Ok(process) => self.running = Some(process),
      Err(error) => {
        shingle::report!(
          "shingle: cannot start shingle-clock ({error}); trying again in \
           a minute"
        );
        self.restart_at = Some(now + RESTART_INTERVAL);
      }
    }
  }

  /// Starts the widget at session start when it is enabled.
  pub fn start(&mut self, now: Instant, spawn: &mut Spawn) {
    if self.config.enabled && self.running.is_none() {
      self.launch(now, spawn);
    }
  }

  /// Reaps stopped processes, notices an exit and restarts after a
  /// crash once [`RESTART_INTERVAL`] has passed since the last start. An
  /// exit with status 0 is deliberate (another instance runs, say) and
  /// is not restarted.
  pub fn poll(&mut self, now: Instant, spawn: &mut Spawn) {
    self
      .stopping
      .retain_mut(|process| matches!(process.try_wait(), Ok(None)));
    if let Some(process) = self.running.as_mut() {
      match process.try_wait() {
        Ok(None) => {}
        Ok(Some(status)) if status.success() => {
          shingle::report!("shingle: shingle-clock exited");
          self.running = None;
        }
        Ok(Some(status)) => {
          let started = self.started.unwrap_or(now);
          let at = (started + RESTART_INTERVAL).max(now);
          shingle::report!(
            "shingle: shingle-clock failed ({status}); restarting it in \
             {} s",
            at.duration_since(now).as_secs()
          );
          self.running = None;
          self.restart_at = Some(at);
        }
        Err(error) => {
          shingle::report!("shingle: cannot wait for shingle-clock: {error}");
          self.running = None;
        }
      }
    }
    if self.config.enabled
      && self.running.is_none()
      && self.restart_at.is_some_and(|at| at <= now)
    {
      self.launch(now, spawn);
    }
  }

  /// Follows a reloaded config: stops the widget when it is turned off,
  /// starts it when it is turned on, and restarts it when its options
  /// changed.
  pub fn reconfigure(
    &mut self,
    config: &ClockWidgetConfig,
    now: Instant,
    spawn: &mut Spawn,
  ) {
    if *config == self.config {
      return;
    }
    self.config = config.clone();
    self.restart_at = None;
    if let Some(mut process) = self.running.take() {
      process.terminate();
      self.stopping.push(process);
    }
    if self.config.enabled {
      self.launch(now, spawn);
    }
  }
}

#[cfg(test)]
mod tests {
  use std::{cell::RefCell, os::unix::process::ExitStatusExt, rc::Rc};

  use super::*;

  /// The raw wait status of a fake process once it has exited.
  type Status = Rc<RefCell<Option<i32>>>;

  /// A process whose exit the test sets.
  #[derive(Default)]
  struct Fake {
    status: Status,
    terminated: Rc<RefCell<bool>>,
  }

  impl Process for Fake {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
      Ok(self.status.borrow().map(ExitStatus::from_raw))
    }

    fn terminate(&mut self) {
      *self.terminated.borrow_mut() = true;
      *self.status.borrow_mut() = Some(15);
    }
  }

  /// Spawns fakes, keeping their handles.
  #[derive(Default)]
  struct Spawner {
    started: Vec<(Status, Rc<RefCell<bool>>)>,
    fail: bool,
  }

  impl Spawner {
    fn spawn(&mut self) -> io::Result<Box<dyn Process>> {
      if self.fail {
        return Err(io::Error::new(io::ErrorKind::NotFound, "missing"));
      }
      let fake = Fake::default();
      self
        .started
        .push((fake.status.clone(), fake.terminated.clone()));
      Ok(Box::new(fake))
    }

    /// Makes the last process exit with a raw wait status.
    fn exit(&self, status: i32) {
      *self.started.last().unwrap().0.borrow_mut() = Some(status);
    }
  }

  fn enabled() -> ClockWidgetConfig {
    ClockWidgetConfig {
      enabled: true,
      ..ClockWidgetConfig::default()
    }
  }

  #[test]
  fn nothing_runs_unless_enabled() {
    let mut spawner = Spawner::default();
    let mut widget = ClockWidget::new(ClockWidgetConfig::default());
    let now = Instant::now();
    widget.start(now, &mut || spawner.spawn());
    widget.poll(now + RESTART_INTERVAL * 2, &mut || spawner.spawn());
    assert!(spawner.started.is_empty() && !widget.running());
    assert_eq!(widget.deadline(), None);
  }

  #[test]
  fn a_crash_restarts_at_most_once_a_minute() {
    let mut spawner = Spawner::default();
    let mut widget = ClockWidget::new(enabled());
    let start = Instant::now();
    widget.start(start, &mut || spawner.spawn());
    assert!(widget.running());
    // SIGSEGV after ten seconds: the restart waits for the minute.
    let crashed = start + Duration::from_secs(10);
    spawner.exit(11);
    widget.poll(crashed, &mut || spawner.spawn());
    assert!(!widget.running());
    assert_eq!(widget.deadline(), Some(start + RESTART_INTERVAL));
    widget.poll(start + Duration::from_secs(59), &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 1);
    widget.poll(start + RESTART_INTERVAL, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 2);
    assert!(widget.running() && widget.deadline().is_none());
    // A crash long after its start restarts at once.
    let late = start + RESTART_INTERVAL * 5;
    spawner.exit(1 << 8);
    widget.poll(late, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 3);
  }

  #[test]
  fn a_clean_exit_is_not_restarted() {
    let mut spawner = Spawner::default();
    let mut widget = ClockWidget::new(enabled());
    let start = Instant::now();
    widget.start(start, &mut || spawner.spawn());
    spawner.exit(0);
    widget.poll(start, &mut || spawner.spawn());
    widget.poll(start + RESTART_INTERVAL * 3, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 1);
    assert!(!widget.running());
  }

  #[test]
  fn a_failed_start_is_tried_again_a_minute_later() {
    let mut spawner = Spawner {
      fail: true,
      ..Spawner::default()
    };
    let mut widget = ClockWidget::new(enabled());
    let start = Instant::now();
    widget.start(start, &mut || spawner.spawn());
    assert_eq!(widget.deadline(), Some(start + RESTART_INTERVAL));
    spawner.fail = false;
    widget.poll(start + RESTART_INTERVAL, &mut || spawner.spawn());
    assert!(widget.running());
  }

  #[test]
  fn reloads_stop_start_and_restart_it() {
    let mut spawner = Spawner::default();
    let mut widget = ClockWidget::new(ClockWidgetConfig::default());
    let now = Instant::now();
    widget.start(now, &mut || spawner.spawn());
    widget.reconfigure(&enabled(), now, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 1);
    // The same section again changes nothing.
    widget.reconfigure(&enabled(), now, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 1);
    let mut green = enabled();
    green.color = [0.7, 0.9, 0.3, 1.0];
    widget.reconfigure(&green, now, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 2);
    assert!(*spawner.started[0].1.borrow());
    // Its SIGTERM is no crash.
    widget.poll(now, &mut || spawner.spawn());
    assert_eq!(widget.deadline(), None);
    assert!(widget.running());
    widget
      .reconfigure(&ClockWidgetConfig::default(), now, &mut || spawner.spawn());
    assert!(!widget.running());
    assert!(*spawner.started[1].1.borrow());
    widget.poll(now + RESTART_INTERVAL * 2, &mut || spawner.spawn());
    assert_eq!(spawner.started.len(), 2);
  }

  #[test]
  fn the_program_can_be_overridden() {
    // The variable is not set in the test environment.
    if std::env::var_os(CLOCK_VARIABLE).is_none() {
      assert_eq!(program(), "shingle-clock");
    }
  }
}
