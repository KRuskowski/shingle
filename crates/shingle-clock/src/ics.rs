//! A small iCalendar (RFC 5545) reader for the calendar's event dots,
//! made for what Google Calendar and Outlook export as well as for hand
//! written files.
//!
//! Only `VEVENT`s and `VTIMEZONE`s are read. Of an event: `UID`,
//! `DTSTART`, `DTEND`, `DURATION`, `RRULE`, `RDATE`, `EXDATE`,
//! `RECURRENCE-ID` and `STATUS`. A start with `VALUE=DATE` is an all-day
//! event, whose `DTEND` is exclusive. A time with `TZID` is in that zone
//! ([`zone`]: IANA and Windows names through the system's zoneinfo, else
//! the file's `VTIMEZONE`), a UTC time (`...Z`) in UTC, and a time
//! without either is local wall-clock time; each occurrence is moved to
//! local days when the dots are counted. Recurrence follows [`rrule`];
//! an override (`RECURRENCE-ID`) replaces its occurrence of the event
//! with the same `UID`, and `STATUS:CANCELLED` removes an event or one
//! occurrence. Only the shown month, with a margin, is ever expanded, so
//! that files with years of events stay cheap.
//!
//! Warnings name the line they come from, never an event's title: the
//! warnings of a subscription go to Shingle's log.

pub mod rrule;
pub mod zone;

use std::collections::{BTreeSet, HashMap, HashSet};

pub use rrule::{Frequency, Rule};
pub use zone::Zone;
use zone::{
  Block, Lookup, Observance, Resolver, from_wall_seconds, wall_seconds,
};

use crate::civil::{Date, days_in_month};

/// One event, or one moved occurrence of a recurring event.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
  /// Its `UID`, empty when it has none.
  pub uid: String,
  /// The first day, wall-clock in `zone`.
  pub start: Date,
  /// The start's second of the day; `None` for an all-day event.
  pub time: Option<u32>,
  /// The zone of its times.
  pub zone: Zone,
  /// How long each occurrence lasts, in seconds; whole days for an
  /// all-day event, at least one.
  pub duration: i64,
  /// How it repeats.
  pub rule: Option<Rule>,
  /// Start days, wall-clock in `zone`, of occurrences removed by
  /// `EXDATE`, by an override or by a cancelled override.
  pub excluded: HashSet<Date>,
  /// Start days added by `RDATE`.
  pub extra: Vec<Date>,
}

/// The events of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calendar {
  /// Every event read, overrides as events of their own.
  pub events: Vec<Event>,
}

/// A date and time as written: the date, the seconds into it, and
/// whether it is UTC or a date alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
  date: Date,
  seconds: u32,
  utc: bool,
  date_only: bool,
}

/// Unfolds lines: a line starting with a space or tab continues the one
/// before it. Each line comes with its number, from 1, in the file.
fn unfold(text: &str) -> Vec<(usize, String)> {
  let mut lines: Vec<(usize, String)> = Vec::new();
  for (index, line) in text.split('\n').enumerate() {
    let line = line.strip_suffix('\r').unwrap_or(line);
    match (line.chars().next(), lines.last_mut()) {
      (Some(' ' | '\t'), Some((_, last))) => last.push_str(&line[1..]),
      _ => lines.push((index + 1, line.to_owned())),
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
        value.trim().trim_matches('"').to_owned(),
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
    seconds: hour * 3600 + minute * 60 + second.min(59),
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

/// One content line of a component.
#[derive(Clone, Debug)]
struct Property {
  line: usize,
  name: String,
  parameters: Parameters,
  value: String,
}

impl Property {
  fn parameter(&self, key: &str) -> Option<&str> {
    self
      .parameters
      .iter()
      .find(|(name, _)| name == key)
      .map(|(_, value)| value.as_str())
  }

  fn date_value(&self) -> bool {
    self
      .parameter("VALUE")
      .is_some_and(|value| value.eq_ignore_ascii_case("DATE"))
  }
}

/// The parts of a file: its events' and time zones' lines.
#[derive(Default)]
struct Components {
  events: Vec<Vec<Property>>,
  timezones: HashMap<String, Block>,
}

/// Splits `text` into components; lines outside events and time zones,
/// and those of alarms inside events, are dropped.
fn components(text: &str, warnings: &mut Vec<String>) -> Components {
  let mut found = Components::default();
  let mut stack: Vec<String> = Vec::new();
  let mut event: Vec<Property> = Vec::new();
  let mut timezone: (Option<String>, Block) = (None, Block::default());
  let mut observance: Vec<Property> = Vec::new();
  for (line, text) in unfold(text) {
    let Some((name, parameters, value)) = content_line(&text) else {
      if !text.trim().is_empty() {
        warnings.push(format!("line {line}: not a content line"));
      }
      continue;
    };
    let upper = value.trim().to_ascii_uppercase();
    match name.as_str() {
      "BEGIN" => {
        match upper.as_str() {
          "VEVENT" => event.clear(),
          "VTIMEZONE" => timezone = (None, Block::default()),
          "STANDARD" | "DAYLIGHT" => observance.clear(),
          _ => {}
        }
        stack.push(upper);
        continue;
      }
      "END" => {
        let Some(depth) = stack.iter().rposition(|open| *open == upper) else {
          continue;
        };
        stack.truncate(depth);
        let parent = stack.last().map(String::as_str);
        match upper.as_str() {
          "VEVENT" if !stack.contains(&"VEVENT".to_owned()) => {
            found.events.push(std::mem::take(&mut event))
          }
          "STANDARD" | "DAYLIGHT" if parent == Some("VTIMEZONE") => {
            match read_observance(&observance) {
              Some(read) => timezone.1.rules.observances.push(read),
              None => warnings
                .push(format!("line {line}: a time zone part is unreadable")),
            }
          }
          "VTIMEZONE" => {
            if let (Some(tzid), block) = std::mem::take(&mut timezone) {
              found.timezones.insert(tzid, block);
            }
          }
          _ => {}
        }
        continue;
      }
      _ => {}
    }
    let property = Property {
      line,
      name,
      parameters,
      value: value.to_owned(),
    };
    match stack.last().map(String::as_str) {
      Some("VEVENT") => event.push(property),
      Some("VTIMEZONE") => match property.name.as_str() {
        "TZID" => timezone.0 = Some(property.value.trim().to_owned()),
        "X-LIC-LOCATION" => {
          timezone.1.location = Some(property.value.trim().to_owned())
        }
        _ => {}
      },
      Some("STANDARD" | "DAYLIGHT") => observance.push(property),
      _ => {}
    }
  }
  found
}

/// A `STANDARD` or `DAYLIGHT` part from its lines.
fn read_observance(properties: &[Property]) -> Option<Observance> {
  let mut start = None;
  let mut offset_from = None;
  let mut offset_to = None;
  let mut rule = None;
  let mut dates = Vec::new();
  for property in properties {
    match property.name.as_str() {
      "DTSTART" => {
        start = stamp(&property.value).map(|stamp| (stamp.date, stamp.seconds))
      }
      "TZOFFSETFROM" => offset_from = zone::utc_offset(&property.value),
      "TZOFFSETTO" => offset_to = zone::utc_offset(&property.value),
      "RRULE" => rule = Some(property.value.clone()),
      "RDATE" => dates.extend(
        property
          .value
          .split(',')
          .filter_map(stamp)
          .map(|stamp| (stamp.date, stamp.seconds)),
      ),
      _ => {}
    }
  }
  let (offset_from, offset_to) = (offset_from?, offset_to?);
  // UNTIL is in UTC; as wall time before the change it is near enough
  // for a yearly rule.
  let until = |value: &str| {
    stamp(value).map(|stamp| {
      let wall = wall_seconds(stamp.date, stamp.seconds)
        + if stamp.utc { i64::from(offset_from) } else { 0 };
      from_wall_seconds(wall)
    })
  };
  let rule = match rule {
    Some(text) => Some(rrule::parse(&text, &until).ok()?),
    None => None,
  };
  Some(Observance {
    start: start?,
    offset_from,
    offset_to,
    rule,
    dates,
  })
}

/// A time with its zone.
#[derive(Clone, Debug, PartialEq)]
struct Moment {
  date: Date,
  seconds: u32,
  date_only: bool,
  zone: Zone,
}

impl Moment {
  /// The epoch second; `None` for a date or floating time.
  fn epoch(&self) -> Option<i64> {
    if self.date_only {
      return None;
    }
    self.zone.to_epoch(self.date, self.seconds)
  }

  /// The wall-clock date and second in `zone`: through the epoch when
  /// both have one, else as written.
  fn wall_in(&self, zone: &Zone) -> (Date, u32) {
    self
      .epoch()
      .and_then(|epoch| zone.wall(epoch))
      .unwrap_or((self.date, self.seconds))
  }
}

/// What an event's lines say.
struct Read {
  uid: String,
  start: Moment,
  end: Option<Moment>,
  duration: Option<i64>,
  rule: Option<String>,
  rule_line: usize,
  exdates: Vec<Moment>,
  rdates: Vec<Moment>,
  recurrence_id: Option<Moment>,
  cancelled: bool,
}

/// Reads times and zones out of one event's lines.
struct Reader<'a, 'b> {
  resolver: Resolver<'a>,
  warnings: &'b mut Vec<String>,
}

impl Reader<'_, '_> {
  fn moments(&mut self, property: &Property) -> Vec<Moment> {
    let date_value = property.date_value();
    let zone = property.parameter("TZID").map(|tzid| tzid.to_owned());
    let mut found = Vec::new();
    for part in property.value.split(',') {
      // A PERIOD's start is enough for a day.
      let part = part.split('/').next().unwrap_or(part);
      let Some(stamp) = stamp(part) else {
        self.warnings.push(format!(
          "line {}: unreadable {} value",
          property.line, property.name
        ));
        continue;
      };
      let date_only = date_value || stamp.date_only;
      let zone = match (&zone, stamp.utc) {
        _ if date_only => Zone::Floating,
        (_, true) => Zone::Utc,
        (Some(tzid), false) => self.resolver.zone(tzid),
        (None, false) => Zone::Floating,
      };
      found.push(Moment {
        date: stamp.date,
        seconds: if date_only { 0 } else { stamp.seconds },
        date_only,
        zone,
      });
    }
    found
  }

  fn read(&mut self, properties: &[Property]) -> Option<Read> {
    let mut start = None;
    let mut read = Read {
      uid: String::new(),
      start: Moment {
        date: Date {
          year: 1970,
          month: 1,
          day: 1,
        },
        seconds: 0,
        date_only: true,
        zone: Zone::Floating,
      },
      end: None,
      duration: None,
      rule: None,
      rule_line: 0,
      exdates: Vec::new(),
      rdates: Vec::new(),
      recurrence_id: None,
      cancelled: false,
    };
    let first_line = properties.first().map_or(0, |property| property.line);
    for property in properties {
      match property.name.as_str() {
        "UID" => read.uid = property.value.trim().to_owned(),
        "DTSTART" => start = self.moments(property).into_iter().next(),
        "DTEND" => read.end = self.moments(property).into_iter().next(),
        "DURATION" => read.duration = duration(&property.value),
        "RRULE" => {
          read.rule = Some(property.value.clone());
          read.rule_line = property.line;
        }
        "EXDATE" => read.exdates.extend(self.moments(property)),
        "RDATE" => read.rdates.extend(self.moments(property)),
        "RECURRENCE-ID" => {
          read.recurrence_id = self.moments(property).into_iter().next()
        }
        "STATUS" => {
          read.cancelled =
            property.value.trim().eq_ignore_ascii_case("CANCELLED")
        }
        _ => {}
      }
    }
    match start {
      Some(start) => {
        read.start = start;
        Some(read)
      }
      None => {
        self
          .warnings
          .push(format!("line {first_line}: an event has no DTSTART"));
        None
      }
    }
  }

  /// The event `read` describes.
  fn event(&mut self, read: &Read) -> Event {
    let start = &read.start;
    let all_day = start.date_only;
    let duration = if all_day {
      let days = match (&read.end, read.duration) {
        (Some(end), _) => end.date.days() - start.date.days(),
        (None, Some(seconds)) => seconds.div_euclid(86_400),
        (None, None) => 1,
      };
      days.max(1) * 86_400
    } else {
      let seconds = match (&read.end, read.duration) {
        (Some(end), _) => match (start.epoch(), end.epoch()) {
          (Some(from), Some(to)) => to - from,
          _ => {
            wall_seconds(end.date, end.seconds)
              - wall_seconds(start.date, start.seconds)
          }
        },
        (None, Some(seconds)) => seconds,
        (None, None) => 0,
      };
      seconds.max(0)
    };
    let zone = start.zone.clone();
    let rule = match read.rule.as_deref() {
      Some(text) => {
        let until = |value: &str| {
          let stamp = stamp(value)?;
          let moment = Moment {
            date: stamp.date,
            seconds: if stamp.date_only {
              86_399
            } else {
              stamp.seconds
            },
            date_only: stamp.date_only,
            zone: if stamp.utc { Zone::Utc } else { zone.clone() },
          };
          Some(if all_day {
            (moment.date, moment.seconds)
          } else {
            moment.wall_in(&zone)
          })
        };
        match rrule::parse(text, &until) {
          Ok(rule) => Some(rule),
          Err(part) => {
            self.warnings.push(format!(
              "line {}: a rule with {part} is not followed; only the \
               event's first day is marked",
              read.rule_line
            ));
            None
          }
        }
      }
      None => None,
    };
    let wall_date = |moment: &Moment| {
      if all_day {
        moment.date
      } else {
        moment.wall_in(&zone).0
      }
    };
    Event {
      uid: read.uid.clone(),
      start: start.date,
      time: (!all_day).then_some(start.seconds),
      zone: zone.clone(),
      duration,
      rule,
      excluded: read.exdates.iter().map(wall_date).collect(),
      extra: read.rdates.iter().map(wall_date).collect(),
    }
  }
}

impl Calendar {
  /// Reads `text`, resolving `TZID`s in the system's zoneinfo. Returns
  /// the calendar and what it could not follow.
  pub fn parse(text: &str) -> (Self, Vec<String>) {
    Self::parse_with(text, &zone::system_lookup)
  }

  /// Reads `text`, resolving `TZID`s through `lookup`.
  pub fn parse_with(text: &str, lookup: &Lookup) -> (Self, Vec<String>) {
    let mut warnings = Vec::new();
    let found = components(text, &mut warnings);
    let mut reader = Reader {
      resolver: Resolver::new(found.timezones, lookup),
      warnings: &mut warnings,
    };
    let reads: Vec<Read> = found
      .events
      .iter()
      .filter_map(|properties| reader.read(properties))
      .collect();
    let mut calendar = Self::default();
    // Masters first, by UID, so that overrides find theirs.
    let mut masters: HashMap<&str, usize> = HashMap::new();
    let mut cancelled: HashSet<&str> = HashSet::new();
    for read in reads.iter().filter(|read| read.recurrence_id.is_none()) {
      if read.cancelled {
        cancelled.insert(&read.uid);
        continue;
      }
      if !read.uid.is_empty() {
        masters.insert(&read.uid, calendar.events.len());
      }
      let event = reader.event(read);
      calendar.events.push(event);
    }
    for read in reads.iter() {
      let Some(recurrence) = &read.recurrence_id else {
        continue;
      };
      if cancelled.contains(read.uid.as_str()) {
        continue;
      }
      if let Some(&index) = masters.get(read.uid.as_str()) {
        let master = &mut calendar.events[index];
        let day = if master.time.is_none() {
          recurrence.date
        } else {
          recurrence.wall_in(&master.zone).0
        };
        master.excluded.insert(day);
      }
      if !read.cancelled {
        let mut event = reader.event(read);
        // An override is one occurrence, whatever it repeats.
        event.rule = None;
        event.extra.clear();
        calendar.events.push(event);
      }
    }
    for tzid in std::mem::take(&mut reader.resolver.unknown) {
      warnings.push(format!(
        "time zone {tzid:?} is unknown; its times are taken as local time"
      ));
    }
    (calendar, warnings)
  }

  /// The days of `month` of `year` that an event covers in local time;
  /// `to_local` gives the local date of an epoch second.
  pub fn days_with_events(
    &self,
    year: i32,
    month: u32,
    to_local: &dyn Fn(i64) -> Date,
  ) -> BTreeSet<u32> {
    let mut days = BTreeSet::new();
    let Some(first) = Date::new(year, month, 1) else {
      return days;
    };
    let last = Date {
      year,
      month,
      day: days_in_month(year, month),
    };
    for event in &self.events {
      let span = event.duration.div_euclid(86_400) + 1;
      // Zones move days by at most one, and an occurrence that starts
      // before the month may last into it.
      let from = first.add_days(-span - 2);
      let through = last.add_days(2);
      let mut starts = match &event.rule {
        Some(rule) => rrule::occurrences(
          rule,
          event.start,
          event.time.unwrap_or(0),
          from,
          through,
        ),
        None if event.start >= from && event.start <= through => {
          vec![event.start]
        }
        None => Vec::new(),
      };
      starts.extend(
        event
          .extra
          .iter()
          .filter(|day| **day >= from && **day <= through),
      );
      for start in starts {
        if event.excluded.contains(&start) {
          continue;
        }
        let (begin, end) = event.local_days(start, to_local);
        let mut day = begin.max(first);
        while day <= end.min(last) {
          days.insert(day.day);
          day = day.add_days(1);
        }
      }
    }
    days
  }
}

impl Event {
  /// The first and last local day of the occurrence starting on `day`.
  fn local_days(
    &self,
    day: Date,
    to_local: &dyn Fn(i64) -> Date,
  ) -> (Date, Date) {
    let Some(time) = self.time else {
      let days = (self.duration / 86_400).max(1);
      return (day, day.add_days(days - 1));
    };
    // An end exactly at midnight belongs to the day before.
    let length = (self.duration - 1).max(0);
    match self.zone.to_epoch(day, time) {
      Some(epoch) => (to_local(epoch), to_local(epoch + length)),
      None => {
        let wall = wall_seconds(day, time);
        (
          from_wall_seconds(wall).0,
          from_wall_seconds(wall + length).0,
        )
      }
    }
  }
}

#[cfg(test)]
mod tests;
