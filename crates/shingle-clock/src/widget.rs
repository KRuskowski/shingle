//! What the widget shows, apart from Wayland: the time and month, the
//! events of the calendar file and of the subscriptions, and the layout
//! and pixels made from them.

use std::{
  collections::{BTreeMap, HashMap},
  path::{Path, PathBuf},
};

use shingle_config::{ClockPanel, ClockWidgetConfig};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

use crate::{
  civil::{Date, month_grid},
  clock::{LocalTime, local_date, month_title, short_month_name, weekday_name},
  feeds::worker::FeedCalendar,
  font::Faces,
  ics::Calendar,
  layout::{
    Content, Fit, Layout, MiniMonth, Options, Target, YearContent, fit,
    layout_with,
  },
  nav::{Action, Navigation, View},
};

/// The clock's height over the calendar's in a window, unless
/// `clock_scale` says otherwise.
pub const WINDOW_CLOCK_SCALE: f64 = 0.4;
/// The most months whose marks are kept.
const MARKS_KEPT: usize = 48;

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
  /// The days with events of the months asked for, which change only
  /// with a calendar.
  marked: HashMap<(i32, u32), Marks>,
  /// Whether it is a window, which navigates and has arrows.
  pub window: bool,
  /// What the window shows besides today's month.
  pub nav: Navigation,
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
      marked: HashMap::new(),
      window: false,
      nav: Navigation::default(),
      now: None,
      content: None,
      layout: None,
    }
  }

  /// The days of `month` of `year` with events: the calendar file's
  /// first, in the text colour, then each subscription's.
  pub fn marks(&mut self, year: i32, month: u32) -> Marks {
    if let Some(marks) = self.marked.get(&(year, month)) {
      return marks.clone();
    }
    let calendars = std::iter::once((&self.calendar, None))
      .chain(self.feeds.iter().map(|feed| (&*feed.calendar, feed.color)));
    let marks = marks(calendars, year, month, &local_date);
    if self.marked.len() >= MARKS_KEPT {
      self.marked.clear();
    }
    self.marked.insert((year, month), marks.clone());
    marks
  }

  /// What is shown at `now`: the navigation's month or year.
  pub fn content_at(&mut self, now: &LocalTime) -> Content {
    let week_start = self.config.week_start.iso_number();
    let today = now.date;
    let (year, month, year_view) = match self.nav.view(today) {
      View::Month { year, month } => (year, month, false),
      View::Year { year, month } => (year, month, true),
    };
    let grid = month_grid(year, month, week_start);
    let weekdays = grid.columns.map(weekday_name);
    let shown = (year, month) == (today.year, today.month);
    let (title, events, year_content) = if year_view {
      let months = (1..=12)
        .map(|month| MiniMonth {
          name: short_month_name(month),
          grid: month_grid(year, month, week_start),
          events: self.marks(year, month),
          current: (year, month) == (today.year, today.month),
        })
        .collect();
      (year.to_string(), Marks::new(), Some(YearContent { months }))
    } else {
      let first = Date {
        year,
        month,
        day: 1,
      };
      (month_title(first), self.marks(year, month), None)
    };
    let config = &self.config;
    Content {
      digits: now.digits(config.twelve_hour, config.seconds),
      meridiem: config.twelve_hour.then(|| now.meridiem().to_owned()),
      date: if config.show_date {
        now.format(&config.date_format)
      } else {
        String::new()
      },
      title,
      weekdays,
      today: (shown && !year_view).then_some(today.day),
      events,
      week_numbers: config.week_numbers,
      grid,
      year: year_content,
    }
  }

  /// The layout's options: the clock's ratio and arrows by mode.
  pub fn options(&self) -> Options {
    let default = if self.window { WINDOW_CLOCK_SCALE } else { 1.0 };
    Options {
      size: self.config.size as f32,
      clock_ratio: self.config.clock_scale.unwrap_or(default) as f32,
      panel: self.config.panel == ClockPanel::Frosted,
      arrows: self.window,
    }
  }

  /// Applies `action` at epoch second `epoch`; whether what is shown
  /// changed.
  pub fn navigate(&mut self, action: Action, epoch: i64) -> bool {
    let Some(now) = self.now else {
      return false;
    };
    self.nav.apply(action, now.date, epoch) && self.refresh()
  }

  /// What a click at layout point (`x`, `y`) does.
  pub fn click(&self, x: f32, y: f32) -> Option<Action> {
    let target = self.layout.as_ref()?.target_at(x, y)?;
    Some(match target {
      Target::Previous => Action::PreviousMonth,
      Target::Next => Action::NextMonth,
      Target::Header => Action::YearView,
      Target::Month(month) => Action::OpenMonth(month),
    })
  }

  /// Returns to today's month once a minute passed without input at
  /// epoch second `epoch`; whether what is shown changed.
  pub fn expire(&mut self, epoch: i64) -> bool {
    self.nav.expire(epoch) && self.refresh()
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
    self.marked.clear();
    self.refresh()
  }

  /// Shows `feeds`, the subscriptions' calendars; whether what is shown
  /// changed.
  pub fn set_feeds(&mut self, feeds: Vec<FeedCalendar>) -> bool {
    self.feeds = feeds;
    self.marked.clear();
    self.refresh()
  }

  fn refresh(&mut self) -> bool {
    let Some(now) = self.now else {
      return false;
    };
    let content = self.content_at(&now);
    if self.content.as_ref() == Some(&content) {
      return false;
    }
    self.layout = Some(layout_with(
      &content,
      &self.faces.digits,
      &self.faces.text,
      &self.options(),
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
    crate::draw::draw_with(
      self.layout.as_ref()?,
      &self.faces.digits,
      &self.faces.text,
      self.config.color,
      self.config.clock_color.unwrap_or(self.config.color),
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
    let fitted = fit(self.size()?, target, self.config.padding as f32);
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
    // The date is off by default.
    assert_eq!(content.date, "");
    assert_eq!(content.today, Some(29));
    let dated = ClockWidgetConfig {
      show_date: true,
      ..ClockWidgetConfig::default()
    };
    let mut dated = widget_with(dated);
    dated.set_time(at(day, 10, 40, 5));
    assert_eq!(dated.content.as_ref().unwrap().date, "2026-11-29");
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

  fn widget_with(config: ClockWidgetConfig) -> Widget {
    widget(config, None)
  }

  fn window() -> Widget {
    let mut widget = widget(ClockWidgetConfig::default(), None);
    widget.window = true;
    widget.set_time(at(Date::new(2026, 11, 29).unwrap(), 10, 40, 0));
    widget
  }

  /// The layout point at the middle of `target`.
  fn centre(widget: &Widget, target: Target) -> (f32, f32) {
    let (_, rect) = widget
      .layout
      .as_ref()
      .unwrap()
      .targets
      .iter()
      .find(|(found, _)| *found == target)
      .copied()
      .unwrap();
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
  }

  #[test]
  fn a_window_navigates_months_years_and_back() {
    let mut widget = window();
    let content = |widget: &Widget| widget.content.clone().unwrap();
    assert_eq!(content(&widget).grid.month, 11);
    let (x, y) = centre(&widget, Target::Next);
    let action = widget.click(x, y).unwrap();
    assert_eq!(action, Action::NextMonth);
    assert!(widget.navigate(action, 1000));
    assert_eq!(
      (content(&widget).grid.year, content(&widget).grid.month),
      (2026, 12)
    );
    // Today is not in December.
    assert_eq!(content(&widget).today, None);
    assert!(widget.navigate(Action::NextYear, 1001));
    assert_eq!(content(&widget).grid.year, 2027);
    // The header opens the year view of the shown year.
    let (x, y) = centre(&widget, Target::Header);
    assert!(widget.navigate(widget.click(x, y).unwrap(), 1002));
    let year = content(&widget).year.unwrap();
    assert_eq!(content(&widget).title, "2027");
    assert_eq!(year.months.len(), 12);
    assert!(year.months.iter().all(|month| !month.current));
    assert_eq!(widget.layout.as_ref().unwrap().targets.len(), 15);
    // A click on March opens it.
    let (x, y) = centre(&widget, Target::Month(3));
    assert_eq!(widget.click(x, y), Some(Action::OpenMonth(3)));
    assert!(widget.navigate(Action::OpenMonth(3), 1003));
    assert_eq!(
      (content(&widget).grid.year, content(&widget).grid.month),
      (2027, 3)
    );
    // A minute later it is back at today.
    assert!(!widget.expire(1062));
    assert!(widget.expire(1063));
    assert_eq!(content(&widget).grid.month, 11);
    assert_eq!(content(&widget).today, Some(29));
    // Nothing is a target outside the arrows, the title and the months.
    assert_eq!(widget.click(0.0, 0.0), None);
  }

  #[test]
  fn the_year_view_marks_this_month_and_events() {
    let mut widget = window();
    widget.set_feeds(vec![feed(4, Some([1.0, 0.0, 0.0, 1.0]))]);
    assert!(widget.navigate(Action::YearView, 0));
    let content = widget.content.clone().unwrap();
    let year = content.year.unwrap();
    let current: Vec<usize> = year
      .months
      .iter()
      .enumerate()
      .filter(|(_, month)| month.current)
      .map(|(index, _)| index + 1)
      .collect();
    assert_eq!(current, vec![11]);
    assert_eq!(year.months[10].events.len(), 1);
    let layout = widget.layout.as_ref().unwrap();
    assert_eq!(layout.highlights.len(), 1);
    assert_eq!(layout.today, None);
    assert_eq!(layout.dots.len(), 1);
    assert_eq!(layout.dots[0].color, Some([1.0, 0.0, 0.0, 1.0]));
    // Esc goes back to the month.
    assert!(widget.navigate(Action::Back, 1));
    assert!(widget.content.as_ref().unwrap().year.is_none());
  }

  #[test]
  fn a_window_makes_the_clock_smaller_than_the_calendar() {
    let widget = window();
    let layout = widget.layout.as_ref().unwrap();
    let digits = layout.digits_ink.1 - layout.digits_ink.0;
    let grid = layout.grid_ink.1 - layout.grid_ink.0;
    assert!((digits / grid - 0.4).abs() < 0.01, "{digits} {grid}");
    // Centred on the calendar.
    let middle = |(top, bottom): (f32, f32)| (top + bottom) / 2.0;
    assert!((middle(layout.digits_ink) - middle(layout.grid_ink)).abs() < 0.5);
    // clock_scale applies on the desktop too.
    let mut desktop = widget_with(ClockWidgetConfig {
      clock_scale: Some(0.5),
      ..ClockWidgetConfig::default()
    });
    desktop.set_time(at(Date::new(2026, 11, 29).unwrap(), 10, 40, 0));
    let layout = desktop.layout.as_ref().unwrap();
    let digits = layout.digits_ink.1 - layout.digits_ink.0;
    assert!((digits / 120.0 - 0.5).abs() < 0.01);
    assert!(layout.targets.is_empty());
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
    // Half as wide as the layout, less the default 12 % on each side.
    assert!((fitted.factor - 0.5 * 0.76).abs() < 0.01, "{fitted:?}");
    assert!(fitted.x >= 0.12 * target.0 as f32 - 0.01);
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
