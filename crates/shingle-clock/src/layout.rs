//! Where everything goes, in logical pixels from the surface's top left
//! corner (docs/design/clock-widget.md, "Layout").
//!
//! The clock's digits are `size` tall: their cap height, the ink top of
//! a capital H above the baseline, not the font size. Flat digits reach
//! it exactly; round ones overshoot it and the baseline by a few percent,
//! as in any typeface. The calendar to their right spans exactly that
//! height, from the cap height of the weekday header to the baseline of
//! the last week. Its text
//! size is fixed by a six-week month with a line pitch of 1.75 times the
//! text's height; months of four or five weeks spread their lines
//! further apart, so that the grid's height never changes. The date sits
//! small above the digits, as in tclock, and the month's title on the
//! same line above the calendar.

use std::collections::BTreeMap;

use ab_glyph::{Font, FontArc};

use crate::civil::MonthGrid;

/// The line pitch of a six-week month, in text heights.
const PITCH: f32 = 1.75;
/// The date's text height, in digit heights.
const DATE_HEIGHT: f32 = 0.13;
/// The space between the date's baseline and the digits' top, in digit
/// heights.
const DATE_GAP: f32 = 0.2;
/// The space between the clock and the calendar, in digit heights.
const COLUMN_GAP: f32 = 0.42;
/// The space between the digits and AM or PM, in digit heights.
const MERIDIEM_GAP: f32 = 0.06;
/// A calendar cell's width, in widths of `00`.
const CELL: f32 = 1.55;
/// The padding around everything without a panel, in digit heights.
const BARE_PADDING: f32 = 0.04;
/// The padding inside the frosted panel, in digit heights.
const PANEL_PADDING: f32 = 0.24;
/// The panel's corner radius, in digit heights.
const PANEL_RADIUS: f32 = 0.12;

/// How the widget's natural layout sits in a window of another size:
/// scaled by `factor` with its aspect kept, its top left corner at
/// (`x`, `y`), all in the window's logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
  /// The scale of the layout.
  pub factor: f32,
  /// The left edge of the scaled layout.
  pub x: f32,
  /// The top edge of the scaled layout.
  pub y: f32,
}

/// Fits a layout of `natural` size into `target`, both logical: as
/// large as fits whole, centred. A zero target side fits nothing.
pub fn fit(natural: (u32, u32), target: (u32, u32)) -> Fit {
  let (width, height) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
  let (target_width, target_height) = (target.0 as f32, target.1 as f32);
  let factor = (target_width / width).min(target_height / height).max(0.0);
  Fit {
    factor,
    x: (target_width - width * factor) / 2.0,
    y: (target_height - height * factor) / 2.0,
  }
}

/// Which face a text is set in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
  /// The digits' face, bold by default.
  Digits,
  /// The regular face.
  Text,
}

/// What a text is, which sets its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
  /// The clock's digits.
  Digits,
  /// AM or PM.
  Meridiem,
  /// The date above the digits.
  Date,
  /// The month's title above the calendar.
  Title,
  /// A weekday's name.
  Header,
  /// A day of the month.
  Day,
  /// An ISO week number.
  Week,
}

/// A line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
  /// What it says.
  pub text: String,
  /// Where its pen starts.
  pub x: f32,
  /// Its baseline.
  pub baseline: f32,
  /// Its ab_glyph pixel scale.
  pub px: f32,
  /// Its face.
  pub face: Face,
  /// What it is.
  pub role: Role,
}

/// An event dot below a day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
  /// The day of the month it marks.
  pub day: u32,
  /// Its centre.
  pub x: f32,
  /// Its centre.
  pub y: f32,
  /// Its radius.
  pub radius: f32,
  /// Its colour, `[r, g, b, a]`; `None` for the text colour.
  pub color: Option<[f64; 4]>,
}

/// A rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
  /// Its left edge.
  pub x: f32,
  /// Its top edge.
  pub y: f32,
  /// Its width.
  pub width: f32,
  /// Its height.
  pub height: f32,
  /// Its corner radius.
  pub radius: f32,
}

/// What the widget shows now.
#[derive(Clone, Debug)]
pub struct Content {
  /// The digits, such as `10:40`.
  pub digits: String,
  /// AM or PM for a 12-hour clock.
  pub meridiem: Option<String>,
  /// The date above the digits; empty for none.
  pub date: String,
  /// The month's title.
  pub title: String,
  /// The weekdays' names in column order.
  pub weekdays: [String; 7],
  /// The month.
  pub grid: MonthGrid,
  /// Today's day, when the grid shows today's month.
  pub today: Option<u32>,
  /// The days with events, each with its dot's colour (`None` for the
  /// text colour).
  pub events: BTreeMap<u32, Option<[f64; 4]>>,
  /// Whether week numbers are shown.
  pub week_numbers: bool,
}

/// The widget laid out.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
  /// The surface's logical width.
  pub width: u32,
  /// The surface's logical height.
  pub height: u32,
  /// Every text.
  pub texts: Vec<Text>,
  /// Today's highlight.
  pub today: Option<Rect>,
  /// The event dots.
  pub dots: Vec<Dot>,
  /// The frosted panel, if any.
  pub panel: Option<Rect>,
  /// The digits' ink top and bottom.
  pub digits_ink: (f32, f32),
  /// The calendar's ink top and bottom.
  pub grid_ink: (f32, f32),
  /// The calendar's left and right edges.
  pub grid_span: (f32, f32),
}

/// The ink above (positive) and below (negative) the baseline of the
/// tallest and lowest of `chars` at a pixel scale of 1.
fn ink(font: &FontArc, chars: impl IntoIterator<Item = char>) -> (f32, f32) {
  let scale = 1.0 / font.height_unscaled();
  let mut top = f32::MIN;
  let mut bottom = f32::MAX;
  for c in chars {
    if c.is_whitespace() {
      continue;
    }
    // ab_glyph's unscaled bounds hold the top in `min.y`, y pointing up;
    // either order is accepted.
    if let Some(outline) = font.outline(font.glyph_id(c)) {
      let (y0, y1) = (outline.bounds.min.y, outline.bounds.max.y);
      top = top.max(y0.max(y1) * scale);
      bottom = bottom.min(y0.min(y1) * scale);
    }
  }
  if top < bottom {
    (0.7, 0.0)
  } else {
    (top, bottom)
  }
}

/// The advance width of `text` at pixel scale `px`.
pub fn advance(font: &FontArc, px: f32, text: &str) -> f32 {
  let scale = px / font.height_unscaled();
  text
    .chars()
    .map(|c| font.h_advance_unscaled(font.glyph_id(c)) * scale)
    .sum()
}

/// The cap height of `font` at a pixel scale of 1: the ink top of `H`,
/// which flat digits such as 1, 5 and 7 share and round ones overshoot a
/// little.
fn cap_height(font: &FontArc) -> f32 {
  ink(font, ['H']).0
}

/// The pixel scale at which the cap height of `font` is `height`, and
/// that cap height at scale 1.
fn digits_scale(font: &FontArc, height: f32) -> (f32, f32) {
  let cap = cap_height(font);
  (height / cap, cap)
}

/// Lays out `content` with digits `size` logical pixels tall, on a
/// frosted panel with `panel`.
pub fn layout(
  content: &Content,
  digits_face: &FontArc,
  text_face: &FontArc,
  size: f32,
  panel: bool,
) -> Layout {
  let (digits_px, digits_top) = digits_scale(digits_face, size);
  let (date_px, date_top) = digits_scale(text_face, size * DATE_HEIGHT);
  let date_shown = !content.date.is_empty() || !content.title.is_empty();
  let cal_top = cap_height(text_face);
  // The grid ends at the last week's baseline, as the digits end at
  // theirs.
  let cal_bottom = 0.0;
  // A six-week month fills the height with seven lines.
  let cal_px = size / (cal_top * (1.0 + 6.0 * PITCH) - cal_bottom);
  let lines = content.grid.weeks.len() + 1;
  let pitch = (size - (cal_top - cal_bottom) * cal_px) / (lines - 1) as f32;
  let cal_ascent = cal_top * cal_px;
  let padding = size * if panel { PANEL_PADDING } else { BARE_PADDING };
  // Dots below the last week reach this far under the grid.
  let dot_radius = 0.11 * cal_ascent;
  let dot_drop = 0.42 * cal_ascent;
  let bottom_padding = padding.max(dot_drop + dot_radius + 1.0);

  let left = padding;
  let date_ascent = date_top * date_px;
  let digits_y = padding
    + if date_shown {
      date_ascent + size * DATE_GAP
    } else {
      0.0
    };
  let digits_baseline = digits_y + digits_top * digits_px;
  let digits_width = advance(digits_face, digits_px, &content.digits);
  let mut clock_width = digits_width;
  let mut texts = Vec::new();
  texts.push(Text {
    text: content.digits.clone(),
    x: left,
    baseline: digits_baseline,
    px: digits_px,
    face: Face::Digits,
    role: Role::Digits,
  });
  if let Some(meridiem) = &content.meridiem {
    let x = left + digits_width + size * MERIDIEM_GAP;
    texts.push(Text {
      text: meridiem.clone(),
      x,
      baseline: digits_baseline,
      px: date_px,
      face: Face::Text,
      role: Role::Meridiem,
    });
    clock_width = x + advance(text_face, date_px, meridiem) - left;
  }
  let date_width = advance(text_face, date_px, &content.date);
  clock_width = clock_width.max(date_width);
  let date_baseline = padding + date_ascent;
  if !content.date.is_empty() {
    texts.push(Text {
      text: content.date.clone(),
      x: left + (clock_width - date_width) / 2.0,
      baseline: date_baseline,
      px: date_px,
      face: Face::Text,
      role: Role::Date,
    });
  }

  // The calendar.
  let widest = ('0'..='9')
    .map(|digit| advance(text_face, cal_px, &format!("{digit}{digit}")))
    .chain(
      content
        .weekdays
        .iter()
        .map(|name| advance(text_face, cal_px, name)),
    )
    .fold(0.0_f32, f32::max);
  let cell = widest * CELL;
  let columns = 7 + usize::from(content.week_numbers);
  let grid_width = cell * columns as f32;
  let title_width = advance(text_face, date_px, &content.title);
  let calendar_width = grid_width.max(title_width);
  let grid_left = left
    + clock_width
    + size * COLUMN_GAP
    + (calendar_width - grid_width) / 2.0;
  if !content.title.is_empty() {
    texts.push(Text {
      text: content.title.clone(),
      x: grid_left + (grid_width - title_width) / 2.0,
      baseline: date_baseline,
      px: date_px,
      face: Face::Text,
      role: Role::Title,
    });
  }
  let grid_top = digits_y;
  let first_baseline = grid_top + cal_ascent;
  let centred = |column: usize, text: &str, baseline: f32, role: Role| Text {
    text: text.to_owned(),
    x: grid_left
      + cell * (column as f32 + 0.5)
      + -advance(text_face, cal_px, text) / 2.0,
    baseline,
    px: cal_px,
    face: Face::Text,
    role,
  };
  let first_day_column = usize::from(content.week_numbers);
  for (index, name) in content.weekdays.iter().enumerate() {
    texts.push(centred(
      first_day_column + index,
      name,
      first_baseline,
      Role::Header,
    ));
  }
  let mut today = None;
  let mut dots = Vec::new();
  for (row, week) in content.grid.weeks.iter().enumerate() {
    let baseline = first_baseline + pitch * (row + 1) as f32;
    if content.week_numbers {
      let number = content.grid.week_numbers[row].to_string();
      texts.push(centred(0, &number, baseline, Role::Week));
    }
    for (index, day) in week.iter().enumerate() {
      let Some(day) = day else {
        continue;
      };
      let column = first_day_column + index;
      texts.push(centred(column, &day.to_string(), baseline, Role::Day));
      let centre = grid_left + cell * (column as f32 + 0.5);
      if content.today == Some(*day) {
        let height = 1.6 * cal_ascent;
        let width = cell * 0.92;
        today = Some(Rect {
          x: centre - width / 2.0,
          y: baseline - cal_ascent / 2.0 - height / 2.0,
          width,
          height,
          radius: 0.35 * cal_ascent,
        });
      }
      if let Some(color) = content.events.get(day) {
        dots.push(Dot {
          day: *day,
          x: centre,
          y: baseline + dot_drop,
          radius: dot_radius,
          color: *color,
        });
      }
    }
  }
  let last_baseline = first_baseline + pitch * (lines - 1) as f32;
  let grid_ink = (grid_top, last_baseline - cal_bottom * cal_px);
  let content_width = clock_width + size * COLUMN_GAP + calendar_width;
  let width = (padding * 2.0 + content_width).ceil();
  let height = (digits_y + size + bottom_padding).ceil();
  let panel = panel.then_some(Rect {
    x: 0.5,
    y: 0.5,
    width: width - 1.0,
    height: height - 1.0,
    radius: size * PANEL_RADIUS,
  });
  Layout {
    width: width as u32,
    height: height as u32,
    texts,
    today,
    dots,
    panel,
    digits_ink: (digits_y, digits_y + size),
    grid_ink,
    grid_span: (grid_left, grid_left + grid_width),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::civil::month_grid;

  fn content(year: i32, month: u32, week_numbers: bool) -> Content {
    Content {
      digits: "10:40".into(),
      meridiem: None,
      date: "2026-11-29".into(),
      title: "November 2026".into(),
      weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(str::to_owned),
      grid: month_grid(year, month, 1),
      today: Some(29),
      events: [(3, None), (30, Some([0.0, 0.5, 1.0, 1.0]))]
        .into_iter()
        .collect(),
      week_numbers,
    }
  }

  /// The ink top and bottom of `text` as laid out.
  fn drawn_ink(text: &Text, font: &FontArc) -> (f32, f32) {
    let (top, bottom) = ink(font, text.text.chars());
    (
      text.baseline - top * text.px,
      text.baseline - bottom * text.px,
    )
  }

  fn faces() -> (FontArc, FontArc) {
    let faces = crate::font::bundled();
    (faces.digits, faces.text)
  }

  #[test]
  fn the_calendar_is_as_tall_as_the_digits() {
    let (digits, text) = faces();
    // November 2026 takes six weeks, February 2027 four, March 2026 six
    // and April 2026 five (Monday first).
    for (year, month) in [(2026, 11), (2027, 2), (2026, 4), (2026, 3)] {
      for size in [48.0, 120.0, 333.0] {
        let laid =
          layout(&content(year, month, true), &digits, &text, size, false);
        let (top, bottom) = laid.digits_ink;
        assert!((bottom - top - size).abs() < 1e-3);
        let (grid_top, grid_bottom) = laid.grid_ink;
        assert!((grid_top - top).abs() < 1e-3, "{year}-{month} {size}");
        assert!((grid_bottom - bottom).abs() < 1e-3, "{year}-{month} {size}");
        // The digits' drawn ink spans the size, and round digits
        // overshoot the baseline a little.
        let drawn = drawn_ink(&laid.texts[0], &digits);
        assert!((drawn.0 - top).abs() < size * 0.03, "{drawn:?} {top}");
        assert!(drawn.1 >= bottom - 1e-3 && drawn.1 - bottom < size * 0.03);
        // The header's ink starts at the top, and the last week's ends
        // at the bottom.
        let headers: Vec<&Text> = laid
          .texts
          .iter()
          .filter(|text| text.role == Role::Header)
          .collect();
        let header_top = headers
          .iter()
          .map(|header| drawn_ink(header, &text).0)
          .fold(f32::MAX, f32::min);
        // Ascenders such as Th's h rise a little above the cap height.
        assert!((header_top - top).abs() < size * 0.02, "{header_top} {top}");
        let last = laid
          .texts
          .iter()
          .filter(|text| text.role == Role::Day)
          .map(|day| day.baseline)
          .fold(f32::MIN, f32::max);
        let weeks = content(year, month, true).grid.weeks.len();
        let rows: std::collections::BTreeSet<i64> = laid
          .texts
          .iter()
          .filter(|text| text.role == Role::Day)
          .map(|day| (day.baseline * 1000.0) as i64)
          .collect();
        assert_eq!(rows.len(), weeks);
        assert!((last - bottom).abs() < 1e-3);
      }
    }
  }

  #[test]
  fn the_text_size_does_not_change_with_the_month() {
    let (digits, text) = faces();
    let px = |month| {
      layout(&content(2026, month, false), &digits, &text, 120.0, false)
        .texts
        .iter()
        .find(|text| text.role == Role::Day)
        .unwrap()
        .px
    };
    assert_eq!(px(11), px(4));
    let four = layout(&content(2027, 2, false), &digits, &text, 120.0, false);
    let six = layout(&content(2026, 11, false), &digits, &text, 120.0, false);
    assert_eq!(four.height, six.height);
  }

  #[test]
  fn the_calendar_sits_right_of_the_clock() {
    let (digits, text) = faces();
    let laid = layout(&content(2026, 11, false), &digits, &text, 120.0, false);
    let clock_right =
      laid.texts[0].x + advance(&digits, laid.texts[0].px, "10:40");
    assert!(laid.grid_span.0 > clock_right + 40.0);
    assert!(laid.grid_span.1 <= laid.width as f32);
    let date = laid
      .texts
      .iter()
      .find(|text| text.role == Role::Date)
      .unwrap();
    let title = laid
      .texts
      .iter()
      .find(|text| text.role == Role::Title)
      .unwrap();
    assert_eq!(date.baseline, title.baseline);
    assert!(date.baseline < laid.digits_ink.0);
    assert!(title.x > clock_right);
    let wide = layout(&content(2026, 11, true), &digits, &text, 120.0, false);
    assert!(wide.width > laid.width);
    assert_eq!(
      wide
        .texts
        .iter()
        .filter(|text| text.role == Role::Week)
        .count(),
      6
    );
  }

  #[test]
  fn layouts_fit_into_any_size_keeping_their_aspect() {
    // Natural size in its own window: as it is.
    assert_eq!(
      fit((777, 171), (777, 171)),
      Fit {
        factor: 1.0,
        x: 0.0,
        y: 0.0
      }
    );
    // A tall tile: as wide as the tile, centred vertically.
    let tall = fit((800, 200), (400, 1000));
    assert_eq!(tall.factor, 0.5);
    assert_eq!((tall.x, tall.y), (0.0, 450.0));
    // A wide tile: as tall as the tile, centred horizontally.
    let wide = fit((800, 200), (2000, 400));
    assert_eq!(wide.factor, 2.0);
    assert_eq!((wide.x, wide.y), (200.0, 0.0));
    // The scaled layout never leaves the target.
    for target in [(1, 1), (37, 900), (1920, 1080), (640, 161)] {
      let fitted = fit((777, 171), target);
      assert!(fitted.x >= 0.0 && fitted.y >= 0.0, "{target:?}");
      assert!(fitted.x * 2.0 + 777.0 * fitted.factor <= target.0 as f32 + 0.01);
      assert!(fitted.y * 2.0 + 171.0 * fitted.factor <= target.1 as f32 + 0.01);
    }
    assert_eq!(fit((777, 171), (0, 500)).factor, 0.0);
  }

  #[test]
  fn today_and_events_are_marked() {
    let (digits, text) = faces();
    let laid = layout(&content(2026, 11, false), &digits, &text, 120.0, false);
    let today = laid.today.unwrap();
    let day = laid
      .texts
      .iter()
      .find(|text| text.role == Role::Day && text.text == "29")
      .unwrap();
    let width = advance(&text, day.px, "29");
    assert!(today.x < day.x && today.x + today.width > day.x + width);
    assert!(today.y < day.baseline && today.y + today.height > day.baseline);
    assert_eq!(laid.dots.len(), 2);
    // Every dot is inside the surface.
    for dot in &laid.dots {
      assert!(dot.y + dot.radius < laid.height as f32);
      assert!(dot.x < laid.width as f32);
    }
    assert_eq!(laid.dots[0].day, 3);
    assert_eq!(laid.dots[0].color, None);
    assert_eq!(laid.dots[1].color, Some([0.0, 0.5, 1.0, 1.0]));
    let mut other = content(2026, 10, false);
    other.today = None;
    other.events.clear();
    let laid = layout(&other, &digits, &text, 120.0, false);
    assert!(laid.today.is_none() && laid.dots.is_empty());
  }

  #[test]
  fn a_panel_pads_and_a_meridiem_widens() {
    let (digits, text) = faces();
    let bare = layout(&content(2026, 11, false), &digits, &text, 120.0, false);
    let framed = layout(&content(2026, 11, false), &digits, &text, 120.0, true);
    assert!(framed.panel.is_some() && bare.panel.is_none());
    assert!(framed.width > bare.width && framed.height > bare.height);
    let mut twelve = content(2026, 11, false);
    twelve.meridiem = Some("PM".into());
    let laid = layout(&twelve, &digits, &text, 120.0, false);
    assert!(laid.width > bare.width);
    let meridiem = laid
      .texts
      .iter()
      .find(|text| text.role == Role::Meridiem)
      .unwrap();
    assert_eq!(meridiem.baseline, laid.texts[0].baseline);
    let mut dateless = content(2026, 11, false);
    dateless.date.clear();
    dateless.title.clear();
    let laid = layout(&dateless, &digits, &text, 120.0, false);
    assert!(laid.height < bare.height);
  }
}
