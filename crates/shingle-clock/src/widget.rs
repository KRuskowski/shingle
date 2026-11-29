//! What the widget shows, apart from Wayland: the time and month, the
//! events of the calendar file and of the subscriptions, and the layout
//! and pixels made from them.

use std::{
  collections::BTreeMap,
  path::{Path, PathBuf},
};

use shingle_config::{ClockPanel, ClockWidgetConfig};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

use crate::{
  civil::month_grid,
  clock::{LocalTime, local_date, month_title, weekday_name},
  feeds::worker::FeedCalendar,
  font::Faces,
  ics::Calendar,
  layout::{Content, Fit, Layout, fit, layout},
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
  /// The subscriptions' calendars, in the subscriptions file's order.
  pub feeds: Vec<FeedCalendar>,
  /// The days with events of the month last asked for, which changes
  /// only with the month or a calendar.
  marked: Option<((i32, u32), Marks)>,
  /// The time shown.
  pub now: Option<LocalTime>,
  /// What is shown.
  pub content: Option<Content>,
  /// Where it is.
  pub layout: Option<Layout>,
}

/// Days of a month with events, each with its dot's colour.
pub type Marks = BTreeMap<u32, Option<[f64; 4]>>;

/// The days of `month` of `year` with events in `calendars`, each with
/// the colour of the first calendar, in order, that has an event on it.
pub fn marks<'a>(
  calendars: impl IntoIterator<Item = (&'a Calendar, Option<[f64; 4]>)>,
  year: i32,
  month: u32,
  to_local: &dyn Fn(i64) -> crate::civil::Date,
) -> Marks {
  let mut marks = Marks::new();
  for (calendar, color) in calendars {
    for day in calendar.days_with_events(year, month, to_local) {
      marks.entry(day).or_insert(color);
    }
  }
  marks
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
      feeds: Vec::new(),
      marked: None,
      now: None,
      content: None,
      layout: None,
    }
  }

  /// The days of `month` of `year` with events: the calendar file's
  /// first, in the text colour, then each subscription's.
  pub fn marks(&mut self, year: i32, month: u32) -> Marks {
    if let Some((shown, marks)) = &self.marked
      && *shown == (year, month)
    {
      return marks.clone();
    }
    let calendars = std::iter::once((&self.calendar, None))
      .chain(self.feeds.iter().map(|feed| (&*feed.calendar, feed.color)));
    let marks = marks(calendars, year, month, &local_date);
    self.marked = Some(((year, month), marks.clone()));
    marks
  }

  /// What is shown at `now`, with `events` marked.
  pub fn content_at(&self, now: &LocalTime, events: Marks) -> Content {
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
      events,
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
    self.marked = None;
    self.refresh()
  }

  /// Shows `feeds`, the subscriptions' calendars; whether what is shown
  /// changed.
  pub fn set_feeds(&mut self, feeds: Vec<FeedCalendar>) -> bool {
    self.feeds = feeds;
    self.marked = None;
    self.refresh()
  }

  fn refresh(&mut self) -> bool {
    let Some(now) = self.now else {
      return false;
    };
    let events = self.marks(now.date.year, now.date.month);
    let content = self.content_at(&now, events);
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

impl Widget {
  /// The pixels of a window of logical size `target` at `scale`: the
  /// layout fitted and centred with its aspect kept, over `background`
  /// (straight RGBA). `None` without a time or for an empty target.
  pub fn draw_window(
    &self,
    target: (u32, u32),
    scale: f32,
    background: [f64; 4],
  ) -> Option<(Pixmap, Fit)> {
    let fitted = fit(self.size()?, target);
    let width = (target.0 as f32 * scale).round() as u32;
    let height = (target.1 as f32 * scale).round() as u32;
    let mut pixmap = Pixmap::new(width, height)?;
    let [r, g, b, a] = background.map(|component| component as f32);
    pixmap.fill(Color::from_rgba(r, g, b, a).unwrap_or(Color::BLACK));
    // Too small a factor draws nothing but the background.
    if let Some(inner) = self.draw(scale * fitted.factor, [0.0; 4]) {
      pixmap.draw_pixmap(
        (fitted.x * scale).round() as i32,
        (fitted.y * scale).round() as i32,
        inner.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
      );
    }
    Some((pixmap, fitted))
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;
  use crate::{
    civil::Date,
    clock::{epoch_of, local_time},
  };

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
      [(3, None)].into_iter().collect()
    );
    assert!(!widget.reload_calendar());
    std::fs::remove_file(&path).unwrap();
    assert!(widget.reload_calendar());
  }

  fn feed(day: u32, color: Option<[f64; 4]>) -> FeedCalendar {
    let text = format!(
      "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:202611{day:02}\n\
       END:VEVENT\nEND:VCALENDAR\n"
    );
    FeedCalendar {
      name: format!("feed {day}"),
      color,
      calendar: Arc::new(Calendar::parse(&text).0),
    }
  }

  #[test]
  fn subscriptions_add_dots_in_their_colours() {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    let day = Date::new(2026, 11, 29).unwrap();
    widget.set_time(at(day, 9, 0, 0));
    let blue = Some([0.0, 0.0, 1.0, 1.0]);
    let red = Some([1.0, 0.0, 0.0, 1.0]);
    assert!(widget.set_feeds(vec![feed(4, blue), feed(9, None), feed(4, red)]));
    // The first calendar with an event on a day colours its dot.
    assert_eq!(
      widget.content.as_ref().unwrap().events,
      [(4, blue), (9, None)].into_iter().collect()
    );
    let layout = widget.layout.as_ref().unwrap();
    assert_eq!(layout.dots.len(), 2);
    assert_eq!(layout.dots[0].color, blue);
    // The same feeds again change nothing; none clear the dots.
    assert!(!widget.set_feeds(vec![feed(4, blue), feed(9, None)]));
    assert!(widget.set_feeds(Vec::new()));
    assert!(widget.content.as_ref().unwrap().events.is_empty());
  }

  #[test]
  fn marks_are_kept_for_the_month() {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    widget.feeds = vec![feed(4, None)];
    assert_eq!(widget.marks(2026, 11).len(), 1);
    // Changed behind its back, the month's marks stay until a reload.
    widget.feeds.clear();
    assert_eq!(widget.marks(2026, 11).len(), 1);
    assert!(widget.marks(2026, 12).is_empty());
    widget.feeds = vec![feed(4, None)];
    assert!(widget.marks(2026, 12).is_empty());
    widget.reload_calendar();
    assert_eq!(widget.marks(2026, 11).len(), 1);
  }

  #[test]
  fn a_window_fits_the_layout_over_its_background() {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    assert!(widget.draw_window((400, 300), 1.0, [0.0; 4]).is_none());
    widget.set_time(at(Date::new(2026, 11, 29).unwrap(), 10, 40, 0));
    let (width, height) = widget.size().unwrap();
    let background = [17.0 / 255.0, 17.0 / 255.0, 17.0 / 255.0, 1.0];
    // A tall tile at scale 1.5: the device size of the tile, the layout
    // as wide as it and centred, the corners the background.
    let target = (width / 2, height * 3);
    let (pixmap, fitted) = widget.draw_window(target, 1.5, background).unwrap();
    assert_eq!(pixmap.width(), (target.0 as f32 * 1.5).round() as u32);
    assert_eq!(pixmap.height(), (target.1 as f32 * 1.5).round() as u32);
    assert!((fitted.factor - 0.5).abs() < 0.01, "{fitted:?}");
    assert!(fitted.y > height as f32);
    let corner = pixmap.pixel(0, 0).unwrap();
    assert_eq!((corner.red(), corner.alpha()), (17, 255));
    // The digits' white is inside the fitted rectangle only.
    let white = |x0: u32, y0: u32, x1: u32, y1: u32| {
      (y0..y1).any(|y| {
        (x0..x1).any(|x| pixmap.pixel(x, y).is_some_and(|p| p.red() > 200))
      })
    };
    let top = (fitted.y * 1.5) as u32;
    let bottom = ((fitted.y + height as f32 * fitted.factor) * 1.5) as u32;
    assert!(white(0, top, pixmap.width(), bottom));
    assert!(!white(0, 0, pixmap.width(), top.saturating_sub(1)));
    assert!(!white(0, bottom + 1, pixmap.width(), pixmap.height()));
    assert!(widget.draw_window((0, 10), 1.0, background).is_none());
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
