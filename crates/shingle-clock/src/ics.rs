//! A small iCalendar (RFC 5545) reader for the calendar's event dots.
//!
//! Only `VEVENT`s are read, and of them `DTSTART`, `DTEND`, `DURATION`,
//! `SUMMARY`, `RRULE` and `EXDATE`. A start with `VALUE=DATE` is an
//! all-day event, whose `DTEND` is exclusive; a UTC time (`...Z`) is
//! moved to local time; a time with `TZID` or without a zone is taken
//! as local wall-clock time, which is right for events in the local
//! zone. `RRULE` is followed for `FREQ` `DAILY`, `WEEKLY` (with a plain
//! `BYDAY` list), `MONTHLY` and `YEARLY` with `INTERVAL`, `COUNT` and
//! `UNTIL`; a rule with other parts shows its first occurrence only and
//! is reported.

use std::collections::{BTreeSet, HashSet};

use crate::civil::{Date, days_in_month};

/// How often a recurring event repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
  /// Every `interval` days.
  Daily,
  /// Every `interval` weeks, on the start's weekday or `BYDAY`'s.
  Weekly,
  /// Every `interval` months on the start's day; months without that day
  /// are skipped, as RFC 5545 says.
  Monthly,
  /// Every `interval` years on the start's month and day.
  Yearly,
}

/// A recurrence rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
  /// The frequency.
  pub frequency: Frequency,
  /// Its multiple, at least 1.
  pub interval: u32,
  /// How many occurrences there are, if limited.
  pub count: Option<u32>,
  /// The last day an occurrence may start, if limited.
  pub until: Option<Date>,
  /// For a weekly rule, the ISO weekdays (1 for Monday) it falls on;
  /// empty for the start's weekday.
  pub weekdays: Vec<u32>,
}

/// One event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
  /// The first day.
  pub start: Date,
  /// How many days each occurrence covers, at least 1.
  pub span: u32,
  /// Whether it lasts whole days.
  pub all_day: bool,
  /// Its title.
  pub summary: String,
  /// How it repeats.
  pub rule: Option<Rule>,
  /// Start days of occurrences that were removed.
  pub excluded: HashSet<Date>,
}

/// The events of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Calendar {
  /// Every event read.
  pub events: Vec<Event>,
}

/// The most occurrences of one rule walked through for one month, so
/// that a daily rule from the distant past stays cheap.
const MAX_STEPS: u32 = 200_000;

/// A date and time as written: the date, the seconds into it, and
/// whether it is UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
  date: Date,
  seconds: u32,
  utc: bool,
  date_only: bool,
}

/// Unfolds lines: a line starting with a space or tab continues the one
/// before it.
fn unfold(text: &str) -> Vec<String> {
  let mut lines: Vec<String> = Vec::new();
  for line in text.split('\n') {
    let line = line.strip_suffix('\r').unwrap_or(line);
    match (line.chars().next(), lines.last_mut()) {
      (Some(' ' | '\t'), Some(last)) => last.push_str(&line[1..]),
      _ => lines.push(line.to_owned()),
    }
  }
  lines
}

/// A content line's parameters: upper-case names and their values.
type Parameters = Vec<(String, String)>;

/// Splits a content line into its upper-case name, its parameters and
/// its value.
fn content_line(line: &str) -> Option<(String, Parameters, &str)> {
  // The value starts at the first colon outside a quoted parameter.
  let mut quoted = false;
  let colon = line.char_indices().find_map(|(index, c)| match c {
    '"' => {
      quoted = !quoted;
      None
    }
    ':' if !quoted => Some(index),
    _ => None,
  })?;
  let (head, value) = (&line[..colon], &line[colon + 1..]);
  let mut parts = head.split(';');
  let name = parts.next()?.trim().to_ascii_uppercase();
  let parameters = parts
    .filter_map(|part| part.split_once('='))
    .map(|(key, value)| {
      (
        key.trim().to_ascii_uppercase(),
        value.trim_matches('"').to_owned(),
      )
    })
    .collect();
  Some((name, parameters, value))
}

fn digits(text: &str) -> Option<u32> {
  (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
    .then(|| text.parse().ok())
    .flatten()
}

/// `YYYYMMDD` or `YYYYMMDDTHHMMSS[Z]`.
fn stamp(value: &str) -> Option<Stamp> {
  let value = value.trim();
  let date = Date::new(
    digits(value.get(0..4)?)? as i32,
    digits(value.get(4..6)?)?,
    digits(value.get(6..8)?)?,
  )?;
  let rest = &value[8..];
  if rest.is_empty() {
    return Some(Stamp {
      date,
      seconds: 0,
      utc: false,
      date_only: true,
    });
  }
  let time = rest.strip_prefix(['T', 't'])?;
  let (time, utc) = match time.strip_suffix(['Z', 'z']) {
    Some(time) => (time, true),
    None => (time, false),
  };
  if time.len() != 6 {
    return None;
  }
  let (hour, minute, second) = (
    digits(&time[0..2])?,
    digits(&time[2..4])?,
    digits(&time[4..6])?,
  );
  if hour > 23 || minute > 59 || second > 60 {
    return None;
  }
  Some(Stamp {
    date,
    seconds: hour * 3600 + minute * 60 + second,
    utc,
    date_only: false,
  })
}

/// A `DURATION` in seconds, such as `P1D`, `PT1H30M` or `P2W`.
fn duration(value: &str) -> Option<i64> {
  let value = value.trim();
  let (sign, value) = match value.strip_prefix('-') {
    Some(rest) => (-1, rest),
    None => (1, value.strip_prefix('+').unwrap_or(value)),
  };
  let value = value.strip_prefix('P')?;
  let mut total = 0_i64;
  let mut number = String::new();
  let mut in_time = false;
  let mut any = false;
  for c in value.chars() {
    match c {
      '0'..='9' => number.push(c),
      'T' => in_time = true,
      unit => {
        let amount: i64 = number.parse().ok()?;
        number.clear();
        any = true;
        total += amount
          * match (unit, in_time) {
            ('W', false) => 7 * 86_400,
            ('D', false) => 86_400,
            ('H', true) => 3600,
            ('M', true) => 60,
            ('S', true) => 1,
            _ => return None,
          };
      }
    }
  }
  (any && number.is_empty()).then_some(sign * total)
}

fn weekday_code(code: &str) -> Option<u32> {
  ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
    .iter()
    .position(|day| *day == code)
    .map(|index| index as u32 + 1)
}

/// Parses an `RRULE` value; `Err` names what is not followed.
fn rule(value: &str, to_local: &dyn Fn(i64) -> Date) -> Result<Rule, String> {
  let mut frequency = None;
  let mut rule = Rule {
    frequency: Frequency::Daily,
    interval: 1,
    count: None,
    until: None,
    weekdays: Vec::new(),
  };
  for part in value.split(';').filter(|part| !part.is_empty()) {
    let (key, value) = part.split_once('=').ok_or(part.to_owned())?;
    match key.to_ascii_uppercase().as_str() {
      "FREQ" => {
        frequency = Some(match value.to_ascii_uppercase().as_str() {
          "DAILY" => Frequency::Daily,
          "WEEKLY" => Frequency::Weekly,
          "MONTHLY" => Frequency::Monthly,
          "YEARLY" => Frequency::Yearly,
          other => return Err(format!("FREQ={other}")),
        })
      }
      "INTERVAL" => {
        rule.interval = digits(value)
          .filter(|interval| *interval > 0)
          .ok_or(part.to_owned())?
      }
      "COUNT" => rule.count = Some(digits(value).ok_or(part.to_owned())?),
      "UNTIL" => {
        let until = stamp(value).ok_or(part.to_owned())?;
        rule.until = Some(local_date(until, to_local));
      }
      "BYDAY" => {
        rule.weekdays = value
          .split(',')
          .map(|code| weekday_code(&code.trim().to_ascii_uppercase()))
          .collect::<Option<Vec<_>>>()
          .ok_or(part.to_owned())?
      }
      "WKST" => {}
      _ => return Err(part.to_owned()),
    }
  }
  rule.frequency = frequency.ok_or("no FREQ".to_owned())?;
  if !rule.weekdays.is_empty() && rule.frequency != Frequency::Weekly {
    return Err("BYDAY outside a weekly rule".into());
  }
  Ok(rule)
}

/// The local date of a stamp: UTC times through `to_local`, others as
/// written.
fn local_date(stamp: Stamp, to_local: &dyn Fn(i64) -> Date) -> Date {
  if stamp.utc {
    to_local(stamp.date.days() * 86_400 + i64::from(stamp.seconds))
  } else {
    stamp.date
  }
}

/// What one `VEVENT` held so far.
#[derive(Default)]
struct Pending {
  start: Option<Stamp>,
  end: Option<Stamp>,
  duration: Option<i64>,
  summary: String,
  rule: Option<String>,
  excluded: Vec<Stamp>,
}

impl Pending {
  fn finish(
    self,
    to_local: &dyn Fn(i64) -> Date,
    warnings: &mut Vec<String>,
  ) -> Option<Event> {
    let Some(start) = self.start else {
      warnings.push(format!("event {:?} has no DTSTART", self.summary));
      return None;
    };
    let first = local_date(start, to_local);
    // The last day the event covers, from DTEND (exclusive at midnight
    // and for dates) or DURATION.
    let last = match (self.end, self.duration) {
      (Some(end), _) => {
        let end_date = local_date(end, to_local);
        let at_midnight = end.date_only
          || (end.seconds == 0 && {
            let start_seconds =
              start.date.days() * 86_400 + i64::from(start.seconds);
            end.date.days() * 86_400 > start_seconds
          });
        if at_midnight {
          end_date.add_days(-1)
        } else {
          end_date
        }
      }
      (None, Some(seconds)) if seconds > 0 => {
        let from = start.date.days() * 86_400 + i64::from(start.seconds);
        // An end exactly at midnight belongs to the day before.
        let to = from + seconds - 1;
        let end = Date::from_days(to.div_euclid(86_400));
        if start.utc { to_local(to) } else { end }
      }
      _ => first,
    };
    let span = (last.days() - first.days() + 1).max(1) as u32;
    let rule = match self.rule.as_deref().map(|text| rule(text, to_local)) {
      Some(Ok(rule)) => Some(rule),
      Some(Err(part)) => {
        warnings.push(format!(
          "event {:?} repeats with {part}, which is not followed; only \
           its first day is marked",
          self.summary
        ));
        None
      }
      None => None,
    };
    Some(Event {
      start: first,
      span,
      all_day: start.date_only,
      summary: self.summary,
      rule,
      excluded: self
        .excluded
        .into_iter()
        .map(|stamp| local_date(stamp, to_local))
        .collect(),
    })
  }
}

/// Unescapes a TEXT value: `\n`, `\,`, `\;` and `\\`.
fn text_value(value: &str) -> String {
  let mut text = String::new();
  let mut chars = value.chars();
  while let Some(c) = chars.next() {
    if c != '\\' {
      text.push(c);
      continue;
    }
    match chars.next() {
      Some('n' | 'N') => text.push('\n'),
      Some(other) => text.push(other),
      None => {}
    }
  }
  text
}

impl Calendar {
  /// Reads `text`; UTC times become local dates through `to_local`,
  /// which takes epoch seconds. Returns the calendar and what it could
  /// not follow.
  pub fn parse(
    text: &str,
    to_local: &dyn Fn(i64) -> Date,
  ) -> (Self, Vec<String>) {
    let mut calendar = Self::default();
    let mut warnings = Vec::new();
    let mut pending: Option<Pending> = None;
    let mut depth = 0_u32;
    for line in unfold(text) {
      let Some((name, parameters, value)) = content_line(&line) else {
        continue;
      };
      let upper = value.trim().to_ascii_uppercase();
      match name.as_str() {
        "BEGIN" if upper == "VEVENT" && pending.is_none() => {
          pending = Some(Pending::default());
          depth = 0;
          continue;
        }
        "BEGIN" if pending.is_some() => {
          // A VALARM inside the event; its properties are not the
          // event's.
          depth += 1;
          continue;
        }
        "END" if pending.is_some() && depth > 0 => {
          depth -= 1;
          continue;
        }
        "END" if upper == "VEVENT" => {
          if let Some(event) = pending
            .take()
            .and_then(|event| event.finish(to_local, &mut warnings))
          {
            calendar.events.push(event);
          }
          continue;
        }
        _ => {}
      }
      let Some(event) = pending.as_mut().filter(|_| depth == 0) else {
        continue;
      };
      let date_value = parameters.iter().any(|(key, value)| {
        key == "VALUE" && value.eq_ignore_ascii_case("DATE")
      });
      let parsed = || {
        stamp(value).map(|mut stamp| {
          if date_value {
            stamp.date_only = true;
            stamp.seconds = 0;
          }
          stamp
        })
      };
      match name.as_str() {
        "DTSTART" => match parsed() {
          Some(stamp) => event.start = Some(stamp),
          None => warnings.push(format!("unreadable DTSTART {value:?}")),
        },
        "DTEND" => event.end = parsed(),
        "DURATION" => event.duration = duration(value),
        "SUMMARY" => event.summary = text_value(value),
        "RRULE" => event.rule = Some(value.trim().to_owned()),
        "EXDATE" => {
          event.excluded.extend(value.split(',').filter_map(|part| {
            stamp(part).map(|mut stamp| {
              stamp.date_only |= date_value;
              stamp
            })
          }))
        }
        _ => {}
      }
    }
    (calendar, warnings)
  }

  /// The days of `month` of `year` that an event covers.
  pub fn days_with_events(&self, year: i32, month: u32) -> BTreeSet<u32> {
    let Some(first) = Date::new(year, month, 1) else {
      return BTreeSet::new();
    };
    let last = Date {
      year,
      month,
      day: days_in_month(year, month),
    };
    let mut days = BTreeSet::new();
    for event in &self.events {
      let mut mark = |start: Date| {
        for offset in 0..i64::from(event.span) {
          let day = start.add_days(offset);
          if day >= first && day <= last {
            days.insert(day.day);
          }
        }
      };
      match &event.rule {
        None => mark(event.start),
        Some(rule) => {
          for start in occurrences(event, rule, last) {
            if start.add_days(i64::from(event.span) - 1) < first {
              continue;
            }
            if !event.excluded.contains(&start) {
              mark(start);
            }
          }
        }
      }
    }
    days
  }
}

/// The start days of `event`'s occurrences under `rule`, in order, up to
/// `through`.
fn occurrences(event: &Event, rule: &Rule, through: Date) -> Vec<Date> {
  let mut found = Vec::new();
  let mut counted = 0_u32;
  let start = event.start;
  let interval = i64::from(rule.interval);
  let limit = rule.until.map_or(through, |until| until.min(through));
  let mut take = |date: Date, found: &mut Vec<Date>| -> bool {
    if date > limit || rule.count.is_some_and(|count| counted >= count) {
      return false;
    }
    counted += 1;
    found.push(date);
    true
  };
  let mut step = 0_i64;
  while step < i64::from(MAX_STEPS) {
    let more = match rule.frequency {
      Frequency::Daily => take(start.add_days(step * interval), &mut found),
      Frequency::Weekly if rule.weekdays.is_empty() => {
        take(start.add_days(step * interval * 7), &mut found)
      }
      Frequency::Weekly => {
        // The week of the start, from its Monday.
        let monday = start
          .add_days(1 - i64::from(start.weekday()))
          .add_days(step * interval * 7);
        let mut weekdays = rule.weekdays.clone();
        weekdays.sort_unstable();
        weekdays.dedup();
        let mut more = true;
        for weekday in weekdays {
          let day = monday.add_days(i64::from(weekday) - 1);
          if day < start {
            continue;
          }
          if !take(day, &mut found) {
            more = false;
            break;
          }
        }
        more
      }
      Frequency::Monthly => {
        let months = i64::from(start.month) - 1 + step * interval;
        let year = start.year + months.div_euclid(12) as i32;
        let month = months.rem_euclid(12) as u32 + 1;
        match Date::new(year, month, start.day) {
          Some(date) => take(date, &mut found),
          None => Date::new(year, month, 1).is_some_and(|date| date <= limit),
        }
      }
      Frequency::Yearly => {
        let year = start.year + (step * interval) as i32;
        match Date::new(year, start.month, start.day) {
          Some(date) => take(date, &mut found),
          None => {
            Date::new(year, start.month, 1).is_some_and(|date| date <= limit)
          }
        }
      }
    };
    if !more {
      break;
    }
    step += 1;
  }
  found
}

#[cfg(test)]
mod tests {
  use super::*;

  /// UTC+1, as Berlin in winter.
  fn berlin(epoch: i64) -> Date {
    Date::from_days((epoch + 3600).div_euclid(86_400))
  }

  fn parse(text: &str) -> (Calendar, Vec<String>) {
    Calendar::parse(text, &berlin)
  }

  fn days(calendar: &Calendar, year: i32, month: u32) -> Vec<u32> {
    calendar.days_with_events(year, month).into_iter().collect()
  }

  fn wrap(events: &str) -> String {
    format!(
      "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\n{events}\
       END:VCALENDAR\r\n"
    )
  }

  #[test]
  fn all_day_and_timed_events_mark_their_days() {
    let (calendar, warnings) = parse(&wrap(
      "BEGIN:VEVENT\r\nUID:1\r\nDTSTART;VALUE=DATE:20261203\r\n\
       DTEND;VALUE=DATE:20261204\r\nSUMMARY:Dentist\r\nEND:VEVENT\r\n\
       BEGIN:VEVENT\r\nDTSTART:20261210T090000\r\nDTEND:20261210T100000\r\n\
       SUMMARY:Standup\r\nEND:VEVENT\r\n",
    ));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(calendar.events.len(), 2);
    assert!(calendar.events[0].all_day);
    assert_eq!(calendar.events[0].summary, "Dentist");
    assert!(!calendar.events[1].all_day);
    assert_eq!(days(&calendar, 2026, 12), vec![3, 10]);
    assert!(days(&calendar, 2026, 11).is_empty());
  }

  #[test]
  fn ends_are_exclusive_for_dates_and_midnight() {
    let (calendar, _) = parse(&wrap(
      "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261130\nDTEND;VALUE=DATE:20261203\n\
       SUMMARY:Trip\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART:20261215T220000\nDTEND:20261216T000000\n\
       SUMMARY:Late\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART:20261220T220000\nDTEND:20261221T020000\n\
       SUMMARY:Night\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261224\nDURATION:P2D\n\
       SUMMARY:Holidays\nEND:VEVENT\n",
    ));
    assert_eq!(days(&calendar, 2026, 11), vec![30]);
    assert_eq!(days(&calendar, 2026, 12), vec![1, 2, 15, 20, 21, 24, 25]);
  }

  #[test]
  fn utc_times_move_to_local_dates() {
    // 23:30 UTC on the 5th is 00:30 on the 6th in Berlin.
    let (calendar, _) = parse(&wrap(
      "BEGIN:VEVENT\nDTSTART:20261205T233000Z\nSUMMARY:Call\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART;TZID=Europe/Berlin:20261207T233000\n\
       SUMMARY:Local\nEND:VEVENT\n",
    ));
    assert_eq!(days(&calendar, 2026, 12), vec![6, 7]);
  }

  #[test]
  fn folded_lines_escapes_and_alarms_are_read() {
    let (calendar, _) = parse(&wrap(
      "BEGIN:VEVENT\r\nSUMMARY:A long\r\n  title\\, with a comma\r\n\
       DTSTART;VALUE=DATE:20261201\r\nBEGIN:VALARM\r\n\
       DTSTART:20990101T000000\r\nSUMMARY:alarm\r\nEND:VALARM\r\n\
       END:VEVENT\r\n",
    ));
    assert_eq!(calendar.events.len(), 1);
    assert_eq!(calendar.events[0].summary, "A long title, with a comma");
    assert_eq!(days(&calendar, 2026, 12), vec![1]);
  }

  #[test]
  fn broken_events_are_reported_and_skipped() {
    let (calendar, warnings) = parse(&wrap(
      "BEGIN:VEVENT\nSUMMARY:No start\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART:2026-12-01\nSUMMARY:Dashes\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART:20261301\nSUMMARY:Month 13\nEND:VEVENT\n\
       garbage without a colon\n",
    ));
    assert!(calendar.events.is_empty());
    assert_eq!(warnings.len(), 5, "{warnings:?}");
    assert_eq!(parse("").0, Calendar::default());
  }

  #[test]
  fn recurring_events_repeat_as_their_rule_says() {
    let (calendar, warnings) = parse(&wrap(
      "BEGIN:VEVENT\nDTSTART;VALUE=DATE:19900314\nRRULE:FREQ=YEARLY\n\
       SUMMARY:Birthday\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART:20261102T100000\n\
       RRULE:FREQ=WEEKLY;BYDAY=MO,TH;UNTIL=20261112T235959Z\n\
       EXDATE:20261105T100000\nSUMMARY:Gym\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260131\n\
       RRULE:FREQ=MONTHLY;COUNT=4\nSUMMARY:Rent\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261128\n\
       RRULE:FREQ=DAILY;INTERVAL=2;COUNT=3\nSUMMARY:Pills\nEND:VEVENT\n",
    ));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(days(&calendar, 2027, 3), vec![14]);
    assert_eq!(days(&calendar, 2026, 3), vec![14, 31]);
    // Gym on Mondays and Thursdays until the 12th, not on the 5th; pills
    // on the 28th, 30th and 2 December.
    assert_eq!(days(&calendar, 2026, 11), vec![2, 9, 12, 28, 30]);
    assert_eq!(days(&calendar, 2026, 12), vec![2]);
    // Rent on the 31st: January, March, May, July (months without a
    // 31st are skipped, and COUNT counts only real occurrences).
    assert_eq!(days(&calendar, 2026, 1), vec![31]);
    assert!(days(&calendar, 2026, 2).is_empty());
    assert_eq!(days(&calendar, 2026, 5), vec![31]);
    assert_eq!(days(&calendar, 2026, 7), vec![31]);
    assert!(days(&calendar, 2026, 8).is_empty());
  }

  #[test]
  fn leap_day_birthdays_show_in_leap_years_only() {
    let (calendar, _) = parse(&wrap(
      "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20000229\nRRULE:FREQ=YEARLY\n\
       END:VEVENT\n",
    ));
    assert_eq!(days(&calendar, 2028, 2), vec![29]);
    assert!(days(&calendar, 2027, 2).is_empty());
  }

  #[test]
  fn unsupported_rules_keep_the_first_day() {
    let (calendar, warnings) = parse(&wrap(
      "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261201\n\
       RRULE:FREQ=MONTHLY;BYMONTHDAY=-1\nSUMMARY:Odd\nEND:VEVENT\n",
    ));
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("BYMONTHDAY=-1"), "{warnings:?}");
    assert_eq!(days(&calendar, 2026, 12), vec![1]);
    assert!(days(&calendar, 2027, 1).is_empty());
  }

  #[test]
  fn durations_parse() {
    assert_eq!(duration("P1D"), Some(86_400));
    assert_eq!(duration("PT1H30M"), Some(5400));
    assert_eq!(duration("P2W"), Some(14 * 86_400));
    assert_eq!(duration("-PT15M"), Some(-900));
    assert_eq!(duration("P1DT12H"), Some(129_600));
    assert_eq!(duration("P"), None);
    assert_eq!(duration("PT5"), None);
    assert_eq!(duration("P1H"), None);
  }
}
