//! Recurrence rules (RFC 5545 section 3.3.10) and their expansion into
//! occurrence days.
//!
//! Followed: `FREQ` `DAILY`, `WEEKLY`, `MONTHLY` and `YEARLY` with
//! `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY` (with ordinals such as `2TU` or
//! `-1FR` in monthly and yearly rules), `BYMONTHDAY` (negative counts
//! from the month's end), `BYMONTH`, `BYSETPOS` and `WKST`: everything
//! Google Calendar and Outlook write for repeating events. A rule with
//! other parts (`BYWEEKNO`, `BYYEARDAY`, `BYHOUR` and the like, or an
//! hourly frequency) is refused, and its event shows its first day only.
//!
//! Expansion walks the rule's periods (days, weeks, months or years). A
//! rule without `COUNT` starts at the period just before the asked-for
//! window, so that a daily rule from 1601, as Outlook writes for time
//! zones, costs a few steps; a rule with `COUNT` must be walked from its
//! start, at most [`MAX_STEPS`] periods.

use crate::civil::{Date, days_in_month};

/// The most periods of one rule walked for one window.
pub const MAX_STEPS: i64 = 200_000;

/// How often a recurring event repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
  /// Every `interval` days.
  Daily,
  /// Every `interval` weeks.
  Weekly,
  /// Every `interval` months.
  Monthly,
  /// Every `interval` years.
  Yearly,
}

/// A recurrence rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
  /// The frequency.
  pub frequency: Frequency,
  /// Its multiple, at least 1.
  pub interval: u32,
  /// How many occurrences there are, the first included, if limited.
  pub count: Option<u32>,
  /// The last start an occurrence may have, as a wall-clock date and
  /// second of the day in the event's own zone, if limited.
  pub until: Option<(Date, u32)>,
  /// `BYDAY`: (ordinal, ISO weekday) pairs; ordinal 0 for every such
  /// weekday of the period, 2 for the second, -1 for the last.
  pub by_day: Vec<(i32, u32)>,
  /// `BYMONTHDAY`: days of the month, negative from its end.
  pub by_month_day: Vec<i32>,
  /// `BYMONTH`: months, 1 to 12.
  pub by_month: Vec<u32>,
  /// `BYSETPOS`: which of each period's candidates are kept, negative
  /// from the end.
  pub by_set_pos: Vec<i32>,
  /// `WKST`: the ISO weekday weeks start on, Monday by default.
  pub week_start: u32,
}

fn number(text: &str) -> Option<i32> {
  let text = text.trim();
  let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
  if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
    return None;
  }
  text.parse().ok()
}

/// The ISO weekday of a two-letter code such as `MO`.
pub fn weekday_code(code: &str) -> Option<u32> {
  ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
    .iter()
    .position(|day| code.eq_ignore_ascii_case(day))
    .map(|index| index as u32 + 1)
}

/// A `BYDAY` entry such as `MO`, `2TU` or `-1SU`.
fn by_day_entry(text: &str) -> Option<(i32, u32)> {
  let text = text.trim();
  let split = text.len().checked_sub(2)?;
  let (ordinal, code) = (text.get(..split)?, text.get(split..)?);
  let weekday = weekday_code(code)?;
  let ordinal = if ordinal.is_empty() {
    0
  } else {
    number(ordinal).filter(|n| *n != 0 && n.abs() <= 53)?
  };
  Some((ordinal, weekday))
}

fn list<T>(
  value: &str,
  part: &str,
  item: impl Fn(&str) -> Option<T>,
) -> Result<Vec<T>, String> {
  value
    .split(',')
    .map(item)
    .collect::<Option<Vec<_>>>()
    .ok_or_else(|| part.to_owned())
}

/// Parses an `RRULE` value. `until` turns the `UNTIL` value into the
/// event's wall-clock date and second. `Err` names the part that is not
/// followed.
pub fn parse(
  value: &str,
  until: &dyn Fn(&str) -> Option<(Date, u32)>,
) -> Result<Rule, String> {
  let mut frequency = None;
  let mut rule = Rule {
    frequency: Frequency::Daily,
    interval: 1,
    count: None,
    until: None,
    by_day: Vec::new(),
    by_month_day: Vec::new(),
    by_month: Vec::new(),
    by_set_pos: Vec::new(),
    week_start: 1,
  };
  for part in value.trim().split(';').filter(|part| !part.is_empty()) {
    let (key, value) = part.split_once('=').ok_or(part.to_owned())?;
    let positive = |text: &str| {
      number(text)
        .filter(|n| *n > 0)
        .map(|n| n as u32)
        .ok_or(part.to_owned())
    };
    match key.trim().to_ascii_uppercase().as_str() {
      "FREQ" => {
        frequency = Some(match value.trim().to_ascii_uppercase().as_str() {
          "DAILY" => Frequency::Daily,
          "WEEKLY" => Frequency::Weekly,
          "MONTHLY" => Frequency::Monthly,
          "YEARLY" => Frequency::Yearly,
          _ => return Err(part.to_owned()),
        })
      }
      "INTERVAL" => rule.interval = positive(value)?,
      "COUNT" => rule.count = Some(positive(value)?),
      "UNTIL" => rule.until = Some(until(value).ok_or(part.to_owned())?),
      "BYDAY" => rule.by_day = list(value, part, by_day_entry)?,
      "BYMONTHDAY" => {
        rule.by_month_day = list(value, part, |entry| {
          number(entry).filter(|n| *n != 0 && n.abs() <= 31)
        })?
      }
      "BYMONTH" => {
        rule.by_month = list(value, part, |entry| {
          number(entry)
            .filter(|n| (1..=12).contains(n))
            .map(|n| n as u32)
        })?
      }
      "BYSETPOS" => {
        rule.by_set_pos = list(value, part, |entry| {
          number(entry).filter(|n| *n != 0 && n.abs() <= 366)
        })?
      }
      "WKST" => {
        rule.week_start = weekday_code(value.trim()).ok_or(part.to_owned())?
      }
      _ => return Err(part.to_owned()),
    }
  }
  rule.frequency = frequency.ok_or("no FREQ".to_owned())?;
  if rule.frequency != Frequency::Monthly
    && rule.frequency != Frequency::Yearly
    && rule.by_day.iter().any(|(ordinal, _)| *ordinal != 0)
  {
    return Err(
      "BYDAY with an ordinal outside a monthly or yearly rule".into(),
    );
  }
  Ok(rule)
}

/// The months since year 0 of `date`'s month.
fn month_index(year: i32, month: u32) -> i64 {
  i64::from(year) * 12 + i64::from(month) - 1
}

fn from_month_index(index: i64) -> (i32, u32) {
  (index.div_euclid(12) as i32, index.rem_euclid(12) as u32 + 1)
}

/// The days of `year`-`month` that `by_month_day` and `by_day` (with
/// ordinals within the month) pick; `default_day` when neither is set.
fn month_days(
  rule: &Rule,
  year: i32,
  month: u32,
  default_day: u32,
) -> Vec<Date> {
  let length = days_in_month(year, month);
  let day = |day: u32| Date::new(year, month, day);
  if rule.by_month_day.is_empty() && rule.by_day.is_empty() {
    return day(default_day).into_iter().collect();
  }
  let resolve = |value: i32| {
    let value = if value < 0 {
      length as i32 + 1 + value
    } else {
      value
    };
    (value >= 1).then(|| day(value as u32)).flatten()
  };
  let by_month_day: Vec<Date> = rule
    .by_month_day
    .iter()
    .filter_map(|v| resolve(*v))
    .collect();
  let mut by_day = Vec::new();
  for &(ordinal, weekday) in &rule.by_day {
    let matching: Vec<Date> = (1..=length)
      .filter_map(day)
      .filter(|date| date.weekday() == weekday)
      .collect();
    pick(&matching, ordinal, &mut by_day);
  }
  if rule.by_day.is_empty() {
    by_month_day
  } else if rule.by_month_day.is_empty() {
    by_day
  } else {
    by_month_day
      .into_iter()
      .filter(|date| by_day.contains(date))
      .collect()
  }
}

/// Pushes the `ordinal`th of `dates` (all of them for 0) to `into`.
fn pick(dates: &[Date], ordinal: i32, into: &mut Vec<Date>) {
  match ordinal {
    0 => into.extend_from_slice(dates),
    n if n > 0 => into.extend(dates.get(n as usize - 1)),
    n => {
      let back = n.unsigned_abs() as usize;
      if back <= dates.len() {
        into.push(dates[dates.len() - back]);
      }
    }
  }
}

/// Keeps the candidates `by_set_pos` names, of a sorted, unique list.
fn set_positions(rule: &Rule, candidates: Vec<Date>) -> Vec<Date> {
  if rule.by_set_pos.is_empty() {
    return candidates;
  }
  let mut kept = Vec::new();
  for &position in &rule.by_set_pos {
    pick(&candidates, position, &mut kept);
  }
  kept.sort_unstable();
  kept.dedup();
  kept
}

/// The candidates of period `step` of `rule` from `start`: sorted,
/// unique, `BYSETPOS` applied. The second value is the period's first
/// day, which tells when the walk has passed a window.
fn period(rule: &Rule, start: Date, step: i64) -> (Vec<Date>, Date) {
  let interval = i64::from(rule.interval);
  let in_months = |date: &Date| {
    rule.by_month.is_empty() || rule.by_month.contains(&date.month)
  };
  let (mut candidates, first) = match rule.frequency {
    Frequency::Daily => {
      let date = start.add_days(step * interval);
      let month_day = rule.by_month_day.is_empty() || {
        let length = days_in_month(date.year, date.month) as i32;
        rule.by_month_day.iter().any(|&day| {
          day == date.day as i32 || length + 1 + day == date.day as i32
        })
      };
      let weekday = rule.by_day.is_empty()
        || rule.by_day.iter().any(|(_, day)| *day == date.weekday());
      let keep = in_months(&date) && month_day && weekday;
      (if keep { vec![date] } else { Vec::new() }, date)
    }
    Frequency::Weekly => {
      let offset = |weekday: u32| (weekday + 7 - rule.week_start) % 7;
      let week = start
        .add_days(-i64::from(offset(start.weekday())))
        .add_days(step * interval * 7);
      let weekdays: Vec<u32> = if rule.by_day.is_empty() {
        vec![start.weekday()]
      } else {
        rule.by_day.iter().map(|(_, day)| *day).collect()
      };
      let days = weekdays
        .into_iter()
        .map(|weekday| week.add_days(i64::from(offset(weekday))))
        .filter(in_months)
        .collect();
      (days, week)
    }
    Frequency::Monthly => {
      let (year, month) = from_month_index(
        month_index(start.year, start.month) + step * interval,
      );
      let first = Date {
        year,
        month,
        day: 1,
      };
      let days = if in_months(&first) {
        month_days(rule, year, month, start.day)
      } else {
        Vec::new()
      };
      (days, first)
    }
    Frequency::Yearly => {
      let year = start.year + (step * interval) as i32;
      let first = Date {
        year,
        month: 1,
        day: 1,
      };
      let days = if rule.by_month.is_empty()
        && rule.by_month_day.is_empty()
        && !rule.by_day.is_empty()
      {
        // BYDAY alone: its ordinals count within the year.
        let length = if crate::civil::is_leap(year) {
          366
        } else {
          365
        };
        let mut days = Vec::new();
        for &(ordinal, weekday) in &rule.by_day {
          let matching: Vec<Date> = (0..length)
            .map(|offset| first.add_days(offset))
            .filter(|date| date.weekday() == weekday)
            .collect();
          pick(&matching, ordinal, &mut days);
        }
        days
      } else {
        let months: Vec<u32> = match (
          rule.by_month.is_empty(),
          rule.by_month_day.is_empty() && rule.by_day.is_empty(),
        ) {
          (false, _) => rule.by_month.clone(),
          // BYMONTHDAY without BYMONTH: every month.
          (true, false) => (1..=12).collect(),
          (true, true) => vec![start.month],
        };
        months
          .into_iter()
          .flat_map(|month| month_days(rule, year, month, start.day))
          .collect()
      };
      (days, first)
    }
  };
  candidates.sort_unstable();
  candidates.dedup();
  (set_positions(rule, candidates), first)
}

/// The period to start walking at for a window from `from`, when the
/// rule has no `COUNT`: the one just before the window's.
fn first_step(rule: &Rule, start: Date, from: Date) -> i64 {
  if rule.count.is_some() || from <= start {
    return 0;
  }
  let interval = i64::from(rule.interval);
  let periods = match rule.frequency {
    Frequency::Daily => from.days() - start.days(),
    Frequency::Weekly => (from.days() - start.days()) / 7,
    Frequency::Monthly => {
      month_index(from.year, from.month) - month_index(start.year, start.month)
    }
    Frequency::Yearly => i64::from(from.year - start.year),
  };
  (periods / interval - 1).max(0)
}

/// The start days of the occurrences of an event starting on `start`
/// at second `seconds` of the day (both wall-clock, in its own zone)
/// under `rule`, from `from` through `through`, in order. The start
/// itself is always the first occurrence, as RFC 5545 says.
pub fn occurrences(
  rule: &Rule,
  start: Date,
  seconds: u32,
  from: Date,
  through: Date,
) -> Vec<Date> {
  let mut found = Vec::new();
  if through < from || through < start {
    return found;
  }
  let until =
    |date: Date| rule.until.is_some_and(|limit| (date, seconds) > limit);
  if until(start) {
    return found;
  }
  if start >= from {
    found.push(start);
  }
  let mut counted = 1_u32;
  let mut step = first_step(rule, start, from);
  let last = step + MAX_STEPS;
  while step < last {
    let (candidates, first) = period(rule, start, step);
    if first > through {
      break;
    }
    for date in candidates {
      if date <= start {
        continue;
      }
      if until(date) || rule.count.is_some_and(|count| counted >= count) {
        return found;
      }
      counted += 1;
      if date > through {
        return found;
      }
      if date >= from {
        found.push(date);
      }
    }
    step += 1;
  }
  found
}

#[cfg(test)]
mod tests {
  use super::*;

  fn date(year: i32, month: u32, day: u32) -> Date {
    Date::new(year, month, day).unwrap()
  }

  /// `UNTIL` values as `YYYYMMDD[THHMMSS[Z]]`, read as written.
  fn until(value: &str) -> Option<(Date, u32)> {
    let date = date(
      value.get(0..4)?.parse().ok()?,
      value.get(4..6)?.parse().ok()?,
      value.get(6..8)?.parse().ok()?,
    );
    let seconds = match value.get(9..15) {
      Some(time) => {
        let n: u32 = time.parse().ok()?;
        n / 10_000 * 3600 + n / 100 % 100 * 60 + n % 100
      }
      None => 86_399,
    };
    Some((date, seconds))
  }

  fn rule(text: &str) -> Rule {
    parse(text, &until).unwrap()
  }

  fn days_of(
    text: &str,
    start: Date,
    from: Date,
    through: Date,
  ) -> Vec<String> {
    occurrences(&rule(text), start, 36_000, from, through)
      .into_iter()
      .map(|d| format!("{:04}-{:02}-{:02}", d.year, d.month, d.day))
      .collect()
  }

  #[test]
  fn parts_parse_and_unknown_ones_are_named() {
    let parsed = rule(
      "FREQ=MONTHLY;INTERVAL=2;COUNT=10;BYDAY=2TU,-1FR;BYMONTHDAY=1,-1;\
       BYMONTH=1,12;BYSETPOS=-1;WKST=SU",
    );
    assert_eq!(parsed.frequency, Frequency::Monthly);
    assert_eq!(parsed.interval, 2);
    assert_eq!(parsed.count, Some(10));
    assert_eq!(parsed.by_day, vec![(2, 2), (-1, 5)]);
    assert_eq!(parsed.by_month_day, vec![1, -1]);
    assert_eq!(parsed.by_month, vec![1, 12]);
    assert_eq!(parsed.by_set_pos, vec![-1]);
    assert_eq!(parsed.week_start, 7);
    for (text, part) in [
      ("FREQ=HOURLY", "FREQ=HOURLY"),
      ("FREQ=YEARLY;BYWEEKNO=20", "BYWEEKNO=20"),
      ("FREQ=DAILY;BYHOUR=9", "BYHOUR=9"),
      ("FREQ=DAILY;INTERVAL=0", "INTERVAL=0"),
      ("FREQ=MONTHLY;BYDAY=5XX", "BYDAY=5XX"),
      ("INTERVAL=2", "no FREQ"),
    ] {
      assert_eq!(parse(text, &until).unwrap_err(), part);
    }
    assert!(parse("FREQ=WEEKLY;BYDAY=2MO", &until).is_err());
  }

  #[test]
  fn weekly_rules_follow_byday_interval_and_wkst() {
    // Every other week on Monday and Wednesday from Wednesday 4 Nov.
    assert_eq!(
      days_of(
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE",
        date(2026, 11, 4),
        date(2026, 11, 1),
        date(2026, 11, 30)
      ),
      ["2026-11-04", "2026-11-16", "2026-11-18", "2026-11-30"]
    );
    // RFC 5545's WKST example: with WKST=SU the pairs differ.
    let start = date(1997, 8, 5);
    let through = date(1997, 8, 31);
    assert_eq!(
      days_of(
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
        start,
        start,
        through
      ),
      ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]
    );
    assert_eq!(
      days_of(
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
        start,
        start,
        through
      ),
      ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]
    );
  }

  #[test]
  fn monthly_rules_take_ordinals_month_days_and_set_positions() {
    let start = date(2026, 1, 13);
    let year = (date(2026, 1, 1), date(2026, 6, 30));
    // The second Tuesday, as Google and Outlook write it.
    assert_eq!(
      days_of("FREQ=MONTHLY;BYDAY=2TU", start, year.0, year.1),
      [
        "2026-01-13",
        "2026-02-10",
        "2026-03-10",
        "2026-04-14",
        "2026-05-12",
        "2026-06-09"
      ]
    );
    // The same as Outlook's older BYSETPOS form.
    assert_eq!(
      days_of("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2", start, year.0, year.1),
      days_of("FREQ=MONTHLY;BYDAY=2TU", start, year.0, year.1)
    );
    // The last day and the last weekday of the month.
    let start = date(2026, 1, 31);
    assert_eq!(
      days_of("FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3", start, year.0, year.1),
      ["2026-01-31", "2026-02-28", "2026-03-31"]
    );
    let start = date(2026, 1, 30);
    assert_eq!(
      days_of(
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3",
        start,
        year.0,
        year.1
      ),
      ["2026-01-30", "2026-02-27", "2026-03-31"]
    );
    // Friday the 13th.
    assert_eq!(
      days_of(
        "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
        date(2026, 2, 13),
        date(2026, 1, 1),
        date(2026, 12, 31)
      ),
      ["2026-02-13", "2026-03-13", "2026-11-13"]
    );
    // A plain monthly rule on the 31st skips shorter months.
    assert_eq!(
      days_of("FREQ=MONTHLY;COUNT=3", start.add_days(1), year.0, year.1),
      ["2026-01-31", "2026-03-31", "2026-05-31"]
    );
  }

  #[test]
  fn yearly_rules_take_months_and_ordinals() {
    let from = date(2026, 1, 1);
    let through = date(2028, 12, 31);
    // Thanksgiving: the fourth Thursday of November.
    assert_eq!(
      days_of(
        "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
        date(2026, 11, 26),
        from,
        through
      ),
      ["2026-11-26", "2027-11-25", "2028-11-23"]
    );
    // Outlook's yearly form with BYMONTH and BYMONTHDAY.
    assert_eq!(
      days_of(
        "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=14",
        date(1990, 3, 14),
        from,
        through
      ),
      ["2026-03-14", "2027-03-14", "2028-03-14"]
    );
    // The last Sunday of October, as a VTIMEZONE's STANDARD.
    assert_eq!(
      days_of(
        "FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU",
        date(1601, 10, 28),
        from,
        through
      ),
      ["2026-10-25", "2027-10-31", "2028-10-29"]
    );
    // The 20th Monday of the year (RFC 5545).
    assert_eq!(
      days_of(
        "FREQ=YEARLY;BYDAY=20MO",
        date(1997, 5, 19),
        date(1997, 1, 1),
        date(1999, 12, 31)
      ),
      ["1997-05-19", "1998-05-18", "1999-05-17"]
    );
  }

  #[test]
  fn daily_rules_filter_and_the_start_always_counts() {
    // Weekdays only.
    assert_eq!(
      days_of(
        "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;COUNT=4",
        date(2026, 11, 27),
        date(2026, 11, 1),
        date(2026, 12, 31)
      ),
      ["2026-11-27", "2026-11-30", "2026-12-01", "2026-12-02"]
    );
    // A start that does not match the rule is still the first.
    assert_eq!(
      days_of(
        "FREQ=WEEKLY;BYDAY=MO;COUNT=2",
        date(2026, 11, 29),
        date(2026, 11, 1),
        date(2026, 12, 31)
      ),
      ["2026-11-29", "2026-11-30"]
    );
  }

  #[test]
  fn until_is_inclusive_and_compares_the_time_of_day() {
    let start = date(2026, 11, 2);
    let window = (date(2026, 11, 1), date(2026, 11, 30));
    assert_eq!(
      days_of(
        "FREQ=DAILY;UNTIL=20261104T100000",
        start,
        window.0,
        window.1
      ),
      ["2026-11-02", "2026-11-03", "2026-11-04"]
    );
    assert_eq!(
      days_of(
        "FREQ=DAILY;UNTIL=20261104T095959",
        start,
        window.0,
        window.1
      ),
      ["2026-11-02", "2026-11-03"]
    );
    assert!(
      days_of("FREQ=DAILY;UNTIL=20261101", start, window.0, window.1)
        .is_empty()
    );
  }

  #[test]
  fn old_rules_without_count_skip_to_the_window() {
    // A daily rule from 1601 reaches 2026 without walking 155,000 days.
    let found = days_of(
      "FREQ=DAILY",
      date(1601, 1, 1),
      date(2026, 11, 29),
      date(2026, 11, 30),
    );
    assert_eq!(found, ["2026-11-29", "2026-11-30"]);
    let found = days_of(
      "FREQ=DAILY;INTERVAL=7",
      date(1601, 1, 1),
      date(2026, 11, 1),
      date(2026, 11, 30),
    );
    // 1601-01-01 was a Monday, as are five days of November 2026.
    assert_eq!(found.len(), 5);
    // With COUNT the walk starts at the beginning, and ends with it.
    assert!(
      days_of(
        "FREQ=DAILY;COUNT=10",
        date(2020, 1, 1),
        date(2026, 1, 1),
        date(2026, 1, 31)
      )
      .is_empty()
    );
  }
}
