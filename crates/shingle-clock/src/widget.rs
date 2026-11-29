//! What the widget shows, apart from Wayland: the time and month, the
//! calendar file's events, and the layout and pixels made from them.

use std::path::{Path, PathBuf};

use shingle_config::{ClockPanel, ClockWidgetConfig};
use tiny_skia::Pixmap;

use crate::{
  civil::month_grid,
  clock::{LocalTime, local_time, month_title, weekday_name},
  font::Faces,
  ics::Calendar,
  layout::{Content, Layout, layout},
};

/// The widget's state.
pub struct Widget {
  /// Its options.
  pub config: ClockWidgetConfig,
  /// Its faces.
  pub faces: Faces,
  /// The calendar file read, if any.
  pub calendar_path: Option<PathBuf>,
  /// Its events.
  pub calendar: Calendar,
  /// The time shown.
  pub now: Option<LocalTime>,
  /// What is shown.
  pub content: Option<Content>,
  /// Where it is.
  pub layout: Option<Layout>,
}

/// Reads the calendar at `path`: empty when the file is missing, with a
/// line on standard error for an unreadable file and for what its events
/// hold that is not followed.
pub fn read_calendar(path: &Path) -> Calendar {
  let text = match std::fs::read(path) {
    Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      return Calendar::default();
    }
    Err(error) => {
      eprintln!("shingle-clock: cannot read {}: {error}", path.display());
      return Calendar::default();
    }
  };
  let (calendar, warnings) = Calendar::parse(&text);
  for warning in warnings.iter().take(5) {
    eprintln!("shingle-clock: {}: {warning}", path.display());
  }
  if warnings.len() > 5 {
    eprintln!(
      "shingle-clock: {}: {} more like these",
      path.display(),
      warnings.len() - 5
    );
  }
  calendar
}

impl Widget {
  /// The widget for `config` with `faces`, reading the calendar at
  /// `calendar_path`.
  pub fn new(
    config: ClockWidgetConfig,
    faces: Faces,
    calendar_path: Option<PathBuf>,
  ) -> Self {
    let calendar = calendar_path
      .as_deref()
      .map(read_calendar)
      .unwrap_or_default();
    Self {
      config,
      faces,
      calendar_path,
      calendar,
      now: None,
      content: None,
      layout: None,
    }
  }

  /// What is shown at `now`.
  pub fn content_at(&self, now: &LocalTime) -> Content {
    let config = &self.config;
    let grid = month_grid(
      now.date.year,
      now.date.month,
      config.week_start.iso_number(),
    );
    let weekdays = grid.columns.map(weekday_name);
    Content {
      digits: now.digits(config.twelve_hour, config.seconds),
      meridiem: config.twelve_hour.then(|| now.meridiem().to_owned()),
      date: now.format(&config.date_format),
      title: month_title(now.date),
      weekdays,
      today: Some(now.date.day),
      events: self.calendar.days_with_events(
        now.date.year,
        now.date.month,
        &|epoch| local_time(epoch).date,
      ),
      week_numbers: config.week_numbers,
      grid,
    }
  }

  /// Moves to `now`; whether what is shown changed.
  pub fn set_time(&mut self, now: LocalTime) -> bool {
    self.now = Some(now);
    self.refresh()
  }

  /// Reads the calendar again; whether what is shown changed.
  pub fn reload_calendar(&mut self) -> bool {
    if let Some(path) = &self.calendar_path {
      self.calendar = read_calendar(path);
    }
    self.refresh()
  }

  fn refresh(&mut self) -> bool {
    let Some(now) = self.now else {
      return false;
    };
    let content = self.content_at(&now);
    let same = self.content.as_ref().is_some_and(|shown| {
      shown.digits == content.digits
        && shown.meridiem == content.meridiem
        && shown.date == content.date
        && shown.title == content.title
        && shown.grid == content.grid
        && shown.today == content.today
        && shown.events == content.events
    });
    if same {
      return false;
    }
    self.layout = Some(layout(
      &content,
      &self.faces.digits,
      &self.faces.text,
      self.config.size as f32,
      self.config.panel == ClockPanel::Frosted,
    ));
    self.content = Some(content);
    true
  }

  /// The logical size of the surface, once a time is set.
  pub fn size(&self) -> Option<(u32, u32)> {
    self
      .layout
      .as_ref()
      .map(|layout| (layout.width, layout.height))
  }

  /// The pixels at `scale`, over `background`.
  pub fn draw(&self, scale: f32, background: [f32; 4]) -> Option<Pixmap> {
    crate::draw::draw(
      self.layout.as_ref()?,
      &self.faces.digits,
      &self.faces.text,
      self.config.color,
      scale,
      background,
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{civil::Date, clock::epoch_of};

  fn widget(config: ClockWidgetConfig, calendar: Option<PathBuf>) -> Widget {
    Widget::new(config, crate::font::bundled(), calendar)
  }

  fn at(date: Date, hour: u32, minute: u32, second: u32) -> LocalTime {
    local_time(epoch_of(date, hour, minute, second).unwrap())
  }

  #[test]
  fn only_a_new_minute_changes_what_is_shown() {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    let day = Date::new(2026, 11, 29).unwrap();
    assert!(widget.size().is_none());
    assert!(widget.set_time(at(day, 10, 40, 5)));
    assert!(!widget.set_time(at(day, 10, 40, 59)));
    assert!(widget.set_time(at(day, 10, 41, 0)));
    let content = widget.content.as_ref().unwrap();
    assert_eq!(content.digits, "10:41");
    assert_eq!(content.date, "2026-11-29");
    assert_eq!(content.today, Some(29));
    let mut seconds = widget.config.clone();
    seconds.seconds = true;
    let mut widget = self::widget(seconds, None);
    assert!(widget.set_time(at(day, 10, 40, 5)));
    assert!(widget.set_time(at(day, 10, 40, 6)));
  }

  #[test]
  fn midnight_moves_today_and_the_month() {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    let last = Date::new(2026, 11, 30).unwrap();
    widget.set_time(at(last, 23, 59, 0));
    assert_eq!(widget.content.as_ref().unwrap().grid.month, 11);
    widget.set_time(at(Date::new(2026, 12, 1).unwrap(), 0, 0, 0));
    let content = widget.content.as_ref().unwrap();
    assert_eq!((content.grid.month, content.today), (12, Some(1)));
    assert_eq!(content.digits, "00:00");
  }

  #[test]
  fn the_calendar_file_marks_days_and_is_read_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("calendar.ics");
    let mut widget = widget(ClockWidgetConfig::default(), Some(path.clone()));
    let day = Date::new(2026, 11, 29).unwrap();
    widget.set_time(at(day, 9, 0, 0));
    assert!(widget.content.as_ref().unwrap().events.is_empty());
    std::fs::write(
      &path,
      "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20261103\n\
       SUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n",
    )
    .unwrap();
    assert!(widget.reload_calendar());
    assert_eq!(
      widget.content.as_ref().unwrap().events,
      [3].into_iter().collect()
    );
    assert!(!widget.reload_calendar());
    std::fs::remove_file(&path).unwrap();
    assert!(widget.reload_calendar());
  }

  #[test]
  fn options_reach_the_content() {
    let config = ClockWidgetConfig {
      twelve_hour: true,
      week_numbers: true,
      week_start: shingle_config::WeekStart::Sunday,
      date_format: String::new(),
      ..ClockWidgetConfig::default()
    };
    let mut widget = widget(config, None);
    widget.set_time(at(Date::new(2026, 11, 29).unwrap(), 15, 7, 0));
    let content = widget.content.as_ref().unwrap();
    assert_eq!(content.digits, "03:07");
    assert_eq!(content.meridiem.as_deref(), Some("PM"));
    assert_eq!(content.date, "");
    assert_eq!(content.grid.columns[0], 7);
    assert!(content.week_numbers);
    let pixmap = widget.draw(1.5, [0.0; 4]).unwrap();
    let (width, height) = widget.size().unwrap();
    assert_eq!(pixmap.width(), (width as f32 * 1.5).round() as u32);
    assert_eq!(pixmap.height(), (height as f32 * 1.5).round() as u32);
  }
}
