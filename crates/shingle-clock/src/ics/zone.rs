//! Time zones of iCalendar times: `TZID` parameters resolved to the
//! system's zoneinfo (IANA names, Windows names as Outlook writes them,
//! and the path-prefixed names some programs write), else to the file's
//! own `VTIMEZONE` block, whose `STANDARD` and `DAYLIGHT` rules are
//! followed (Outlook's "Customized Time Zone"), else to local time.

use std::{collections::HashMap, sync::Arc};

use jiff::{
  Timestamp,
  civil::DateTime,
  tz::{Offset, TimeZone},
};

use super::rrule::{self, Rule};
use crate::civil::Date;

/// Where a wall-clock time is.
#[derive(Clone, Debug, PartialEq)]
pub enum Zone {
  /// Local time wherever the widget runs: no `TZID` and no `Z`.
  Floating,
  /// UTC (`...Z`).
  Utc,
  /// A zone of the system's zoneinfo.
  Named(TimeZone),
  /// A `VTIMEZONE` block's rules.
  Rules(Arc<Rules>),
}

/// The epoch seconds of `date` at `seconds` into it, as if it were UTC.
pub fn wall_seconds(date: Date, seconds: u32) -> i64 {
  date.days() * 86_400 + i64::from(seconds)
}

/// The date and second of the day of wall-clock epoch `seconds`.
pub fn from_wall_seconds(seconds: i64) -> (Date, u32) {
  (
    Date::from_days(seconds.div_euclid(86_400)),
    seconds.rem_euclid(86_400) as u32,
  )
}

impl Zone {
  /// The epoch second of wall-clock `date` at `seconds` into it; `None`
  /// for floating time, which has no fixed instant. A time skipped by a
  /// change to summer time is taken an hour later, as RFC 5545 says.
  pub fn to_epoch(&self, date: Date, seconds: u32) -> Option<i64> {
    match self {
      Self::Floating => None,
      Self::Utc => Some(wall_seconds(date, seconds)),
      Self::Named(zone) => {
        let (hour, minute, second) = (
          (seconds / 3600) as i8,
          (seconds / 60 % 60) as i8,
          (seconds % 60).min(59) as i8,
        );
        let wall = DateTime::new(
          i16::try_from(date.year).ok()?,
          date.month as i8,
          date.day as i8,
          hour,
          minute,
          second,
          0,
        )
        .ok()?;
        let stamp = zone.to_ambiguous_timestamp(wall).compatible().ok()?;
        Some(stamp.as_second())
      }
      Self::Rules(rules) => Some(rules.to_epoch(wall_seconds(date, seconds))),
    }
  }

  /// The wall-clock date and second of the day at epoch second `epoch`;
  /// `None` for floating time.
  pub fn wall(&self, epoch: i64) -> Option<(Date, u32)> {
    match self {
      Self::Floating => None,
      Self::Utc => Some(from_wall_seconds(epoch)),
      Self::Named(zone) => {
        let wall = zone.to_datetime(Timestamp::from_second(epoch).ok()?);
        let date = Date::new(
          i32::from(wall.year()),
          wall.month() as u32,
          wall.day() as u32,
        )?;
        let seconds = wall.hour() as u32 * 3600
          + wall.minute() as u32 * 60
          + wall.second() as u32;
        Some((date, seconds))
      }
      Self::Rules(rules) => {
        Some(from_wall_seconds(epoch + i64::from(rules.offset_at(epoch))))
      }
    }
  }
}

/// One `STANDARD` or `DAYLIGHT` part of a `VTIMEZONE`.
#[derive(Clone, Debug, PartialEq)]
pub struct Observance {
  /// When it first starts, in wall-clock time before it.
  pub start: (Date, u32),
  /// The UTC offset before it starts, in seconds.
  pub offset_from: i32,
  /// The UTC offset while it applies, in seconds.
  pub offset_to: i32,
  /// When it starts again, usually yearly.
  pub rule: Option<Rule>,
  /// Further starts (`RDATE`).
  pub dates: Vec<(Date, u32)>,
}

/// A `VTIMEZONE` block's observances.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
  /// Its parts.
  pub observances: Vec<Observance>,
}

impl Rules {
  /// Each observance's starts in the years around `year`, as (epoch
  /// second, offset after), sorted.
  fn onsets(&self, year: i32) -> Vec<(i64, i32)> {
    let from = Date {
      year: year - 1,
      month: 1,
      day: 1,
    };
    let through = Date {
      year: year + 1,
      month: 12,
      day: 31,
    };
    let mut onsets = Vec::new();
    for observance in &self.observances {
      let (start, seconds) = observance.start;
      let days = match &observance.rule {
        Some(rule) => rrule::occurrences(rule, start, seconds, from, through),
        None if start >= from && start <= through => vec![start],
        None => Vec::new(),
      };
      let starts = days
        .into_iter()
        .map(|day| (day, seconds))
        .chain(observance.dates.iter().copied());
      for (day, seconds) in starts {
        let utc =
          wall_seconds(day, seconds) - i64::from(observance.offset_from);
        onsets.push((utc, observance.offset_to));
      }
    }
    onsets.sort_unstable();
    onsets
  }

  /// The offset before every start: the earliest observance's
  /// `TZOFFSETFROM`.
  fn earliest(&self) -> i32 {
    self
      .observances
      .iter()
      .min_by_key(|observance| observance.start)
      .map_or(0, |observance| observance.offset_from)
  }

  /// The UTC offset at epoch second `epoch`.
  pub fn offset_at(&self, epoch: i64) -> i32 {
    let year = from_wall_seconds(epoch).0.year;
    let onsets = self.onsets(year);
    let before = onsets.iter().rev().find(|(onset, _)| *onset <= epoch);
    before.map_or_else(|| self.earliest(), |(_, offset)| *offset)
  }

  /// The epoch second of wall-clock epoch second `wall`.
  pub fn to_epoch(&self, wall: i64) -> i64 {
    // The offsets a day before and after; a wall time is valid under
    // one of them when it is the offset at the instant it gives. In a
    // fold the earlier instant is taken, in a gap the offset before,
    // which moves the time forward, as zoneinfo's "compatible" does.
    let before = self.offset_at(wall - 86_400);
    let after = self.offset_at(wall + 86_400);
    let (first, second) = (wall - i64::from(before), wall - i64::from(after));
    let valid = |epoch: i64, offset: i32| self.offset_at(epoch) == offset;
    match (valid(first, before), valid(second, after)) {
      (true, true) => first.min(second),
      (false, true) => second,
      _ => first,
    }
  }
}

/// `+HHMM`, `-HHMM` or `+HHMMSS` in seconds.
pub fn utc_offset(value: &str) -> Option<i32> {
  let value = value.trim();
  let (sign, digits) = match value.split_at_checked(1)? {
    ("+", rest) => (1, rest),
    ("-", rest) => (-1, rest),
    _ => return None,
  };
  if !(digits.len() == 4 || digits.len() == 6)
    || !digits.bytes().all(|byte| byte.is_ascii_digit())
  {
    return None;
  }
  let hours: i32 = digits[0..2].parse().ok()?;
  let minutes: i32 = digits[2..4].parse().ok()?;
  let seconds: i32 = digits.get(4..6).map_or(Some(0), |s| s.parse().ok())?;
  (hours < 24 && minutes < 60 && seconds < 60)
    .then_some(sign * (hours * 3600 + minutes * 60 + seconds))
}

/// Windows' time zone names, as Outlook and Exchange write them in
/// `TZID`, and the IANA zone of each: CLDR's windowsZones.xml, its
/// territory "001" entry, with today's canonical IANA names.
const WINDOWS_ZONES: &[(&str, &str)] = &[
  ("Dateline Standard Time", "Etc/GMT+12"),
  ("UTC-11", "Etc/GMT+11"),
  ("Aleutian Standard Time", "America/Adak"),
  ("Hawaiian Standard Time", "Pacific/Honolulu"),
  ("Marquesas Standard Time", "Pacific/Marquesas"),
  ("Alaskan Standard Time", "America/Anchorage"),
  ("UTC-09", "Etc/GMT+9"),
  ("Pacific Standard Time (Mexico)", "America/Tijuana"),
  ("UTC-08", "Etc/GMT+8"),
  ("Pacific Standard Time", "America/Los_Angeles"),
  ("US Mountain Standard Time", "America/Phoenix"),
  ("Mountain Standard Time (Mexico)", "America/Mazatlan"),
  ("Mountain Standard Time", "America/Denver"),
  ("Yukon Standard Time", "America/Whitehorse"),
  ("Central America Standard Time", "America/Guatemala"),
  ("Central Standard Time", "America/Chicago"),
  ("Easter Island Standard Time", "Pacific/Easter"),
  ("Central Standard Time (Mexico)", "America/Mexico_City"),
  ("Canada Central Standard Time", "America/Regina"),
  ("SA Pacific Standard Time", "America/Bogota"),
  ("Eastern Standard Time (Mexico)", "America/Cancun"),
  ("Eastern Standard Time", "America/New_York"),
  ("Haiti Standard Time", "America/Port-au-Prince"),
  ("Cuba Standard Time", "America/Havana"),
  ("US Eastern Standard Time", "America/Indiana/Indianapolis"),
  ("Turks And Caicos Standard Time", "America/Grand_Turk"),
  ("Paraguay Standard Time", "America/Asuncion"),
  ("Atlantic Standard Time", "America/Halifax"),
  ("Venezuela Standard Time", "America/Caracas"),
  ("Central Brazilian Standard Time", "America/Cuiaba"),
  ("SA Western Standard Time", "America/La_Paz"),
  ("Pacific SA Standard Time", "America/Santiago"),
  ("Newfoundland Standard Time", "America/St_Johns"),
  ("Tocantins Standard Time", "America/Araguaina"),
  ("E. South America Standard Time", "America/Sao_Paulo"),
  ("SA Eastern Standard Time", "America/Cayenne"),
  ("Argentina Standard Time", "America/Argentina/Buenos_Aires"),
  ("Greenland Standard Time", "America/Nuuk"),
  ("Montevideo Standard Time", "America/Montevideo"),
  ("Magallanes Standard Time", "America/Punta_Arenas"),
  ("Saint Pierre Standard Time", "America/Miquelon"),
  ("Bahia Standard Time", "America/Bahia"),
  ("UTC-02", "Etc/GMT+2"),
  ("Mid-Atlantic Standard Time", "Etc/GMT+2"),
  ("Azores Standard Time", "Atlantic/Azores"),
  ("Cape Verde Standard Time", "Atlantic/Cape_Verde"),
  ("UTC", "Etc/UTC"),
  ("Coordinated Universal Time", "Etc/UTC"),
  ("GMT Standard Time", "Europe/London"),
  ("Greenwich Standard Time", "Atlantic/Reykjavik"),
  ("Sao Tome Standard Time", "Africa/Sao_Tome"),
  ("Morocco Standard Time", "Africa/Casablanca"),
  ("W. Europe Standard Time", "Europe/Berlin"),
  ("Central Europe Standard Time", "Europe/Budapest"),
  ("Romance Standard Time", "Europe/Paris"),
  ("Central European Standard Time", "Europe/Warsaw"),
  ("W. Central Africa Standard Time", "Africa/Lagos"),
  ("Jordan Standard Time", "Asia/Amman"),
  ("GTB Standard Time", "Europe/Bucharest"),
  ("Middle East Standard Time", "Asia/Beirut"),
  ("Egypt Standard Time", "Africa/Cairo"),
  ("E. Europe Standard Time", "Europe/Chisinau"),
  ("Syria Standard Time", "Asia/Damascus"),
  ("West Bank Standard Time", "Asia/Hebron"),
  ("South Africa Standard Time", "Africa/Johannesburg"),
  ("FLE Standard Time", "Europe/Kyiv"),
  ("Israel Standard Time", "Asia/Jerusalem"),
  ("South Sudan Standard Time", "Africa/Juba"),
  ("Kaliningrad Standard Time", "Europe/Kaliningrad"),
  ("Sudan Standard Time", "Africa/Khartoum"),
  ("Libya Standard Time", "Africa/Tripoli"),
  ("Namibia Standard Time", "Africa/Windhoek"),
  ("Arabic Standard Time", "Asia/Baghdad"),
  ("Turkey Standard Time", "Europe/Istanbul"),
  ("Arab Standard Time", "Asia/Riyadh"),
  ("Belarus Standard Time", "Europe/Minsk"),
  ("Russian Standard Time", "Europe/Moscow"),
  ("E. Africa Standard Time", "Africa/Nairobi"),
  ("Volgograd Standard Time", "Europe/Volgograd"),
  ("Iran Standard Time", "Asia/Tehran"),
  ("Arabian Standard Time", "Asia/Dubai"),
  ("Astrakhan Standard Time", "Europe/Astrakhan"),
  ("Azerbaijan Standard Time", "Asia/Baku"),
  ("Russia Time Zone 3", "Europe/Samara"),
  ("Mauritius Standard Time", "Indian/Mauritius"),
  ("Saratov Standard Time", "Europe/Saratov"),
  ("Georgian Standard Time", "Asia/Tbilisi"),
  ("Caucasus Standard Time", "Asia/Yerevan"),
  ("Afghanistan Standard Time", "Asia/Kabul"),
  ("West Asia Standard Time", "Asia/Tashkent"),
  ("Ekaterinburg Standard Time", "Asia/Yekaterinburg"),
  ("Pakistan Standard Time", "Asia/Karachi"),
  ("Qyzylorda Standard Time", "Asia/Qyzylorda"),
  ("India Standard Time", "Asia/Kolkata"),
  ("Sri Lanka Standard Time", "Asia/Colombo"),
  ("Nepal Standard Time", "Asia/Kathmandu"),
  ("Central Asia Standard Time", "Asia/Almaty"),
  ("Bangladesh Standard Time", "Asia/Dhaka"),
  ("Omsk Standard Time", "Asia/Omsk"),
  ("Myanmar Standard Time", "Asia/Yangon"),
  ("SE Asia Standard Time", "Asia/Bangkok"),
  ("Altai Standard Time", "Asia/Barnaul"),
  ("W. Mongolia Standard Time", "Asia/Hovd"),
  ("North Asia Standard Time", "Asia/Krasnoyarsk"),
  ("N. Central Asia Standard Time", "Asia/Novosibirsk"),
  ("Tomsk Standard Time", "Asia/Tomsk"),
  ("China Standard Time", "Asia/Shanghai"),
  ("North Asia East Standard Time", "Asia/Irkutsk"),
  ("Singapore Standard Time", "Asia/Singapore"),
  ("W. Australia Standard Time", "Australia/Perth"),
  ("Taipei Standard Time", "Asia/Taipei"),
  ("Ulaanbaatar Standard Time", "Asia/Ulaanbaatar"),
  ("Aus Central W. Standard Time", "Australia/Eucla"),
  ("Transbaikal Standard Time", "Asia/Chita"),
  ("Tokyo Standard Time", "Asia/Tokyo"),
  ("North Korea Standard Time", "Asia/Pyongyang"),
  ("Korea Standard Time", "Asia/Seoul"),
  ("Yakutsk Standard Time", "Asia/Yakutsk"),
  ("Cen. Australia Standard Time", "Australia/Adelaide"),
  ("AUS Central Standard Time", "Australia/Darwin"),
  ("E. Australia Standard Time", "Australia/Brisbane"),
  ("AUS Eastern Standard Time", "Australia/Sydney"),
  ("West Pacific Standard Time", "Pacific/Port_Moresby"),
  ("Tasmania Standard Time", "Australia/Hobart"),
  ("Vladivostok Standard Time", "Asia/Vladivostok"),
  ("Lord Howe Standard Time", "Australia/Lord_Howe"),
  ("Bougainville Standard Time", "Pacific/Bougainville"),
  ("Russia Time Zone 10", "Asia/Srednekolymsk"),
  ("Magadan Standard Time", "Asia/Magadan"),
  ("Norfolk Standard Time", "Pacific/Norfolk"),
  ("Sakhalin Standard Time", "Asia/Sakhalin"),
  ("Central Pacific Standard Time", "Pacific/Guadalcanal"),
  ("Russia Time Zone 11", "Asia/Kamchatka"),
  ("New Zealand Standard Time", "Pacific/Auckland"),
  ("UTC+12", "Etc/GMT-12"),
  ("Fiji Standard Time", "Pacific/Fiji"),
  ("Kamchatka Standard Time", "Asia/Kamchatka"),
  ("Chatham Islands Standard Time", "Pacific/Chatham"),
  ("UTC+13", "Etc/GMT-13"),
  ("Tonga Standard Time", "Pacific/Tongatapu"),
  ("Samoa Standard Time", "Pacific/Apia"),
  ("Line Islands Standard Time", "Pacific/Kiritimati"),
];

/// The IANA zone of a Windows zone name, in any case.
pub fn windows_zone(name: &str) -> Option<&'static str> {
  let name = name.trim();
  WINDOWS_ZONES
    .iter()
    .find(|(windows, _)| windows.eq_ignore_ascii_case(name))
    .map(|(_, iana)| *iana)
}

/// Looks a zone up in the system's zoneinfo.
pub type Lookup = dyn Fn(&str) -> Option<TimeZone>;

/// The system's zoneinfo.
pub fn system_lookup(name: &str) -> Option<TimeZone> {
  TimeZone::get(name).ok()
}

/// The IANA names a `TZID` may stand for, most likely first: itself,
/// the Windows table's, and the last two or three parts of a path such
/// as `/mozilla.org/20050126_1/Europe/Berlin`.
fn candidates(tzid: &str) -> Vec<String> {
  let tzid = tzid.trim();
  let mut names = vec![tzid.to_owned()];
  if let Some(iana) = windows_zone(tzid) {
    names.push(iana.to_owned());
  }
  if tzid.contains('/') {
    let parts: Vec<&str> =
      tzid.split('/').filter(|part| !part.is_empty()).collect();
    for take in [3, 2] {
      if parts.len() > take {
        names.push(parts[parts.len() - take..].join("/"));
      }
    }
  }
  names
}

/// A `VTIMEZONE` as read: its rules and its `X-LIC-LOCATION`.
#[derive(Clone, Debug, Default)]
pub struct Block {
  /// Its observances.
  pub rules: Rules,
  /// The IANA name some exporters (Google among them) add.
  pub location: Option<String>,
}

/// Resolves the `TZID`s of one file, each once.
pub struct Resolver<'a> {
  blocks: HashMap<String, Block>,
  lookup: &'a Lookup,
  resolved: HashMap<String, Zone>,
  /// The `TZID`s taken as local time, for a warning each.
  pub unknown: Vec<String>,
}

impl<'a> Resolver<'a> {
  /// A resolver with the file's `VTIMEZONE` blocks by `TZID`.
  pub fn new(blocks: HashMap<String, Block>, lookup: &'a Lookup) -> Self {
    Self {
      blocks,
      lookup,
      resolved: HashMap::new(),
      unknown: Vec::new(),
    }
  }

  /// The zone `tzid` names.
  pub fn zone(&mut self, tzid: &str) -> Zone {
    if let Some(zone) = self.resolved.get(tzid) {
      return zone.clone();
    }
    let zone = self.find(tzid);
    if zone == Zone::Floating {
      self.unknown.push(tzid.to_owned());
    }
    self.resolved.insert(tzid.to_owned(), zone.clone());
    zone
  }

  fn find(&self, tzid: &str) -> Zone {
    let block = self.blocks.get(tzid);
    let location = block.and_then(|block| block.location.as_deref());
    let names = candidates(tzid)
      .into_iter()
      .chain(location.map(str::to_owned));
    for name in names {
      if let Some(zone) = (self.lookup)(&name) {
        return Zone::Named(zone);
      }
    }
    match block {
      Some(block) if !block.rules.observances.is_empty() => {
        // One observance without rules is a fixed offset.
        if let [only] = &block.rules.observances[..]
          && only.rule.is_none()
          && only.dates.is_empty()
          && let Ok(offset) = Offset::from_seconds(only.offset_to)
        {
          return Zone::Named(TimeZone::fixed(offset));
        }
        Zone::Rules(Arc::new(block.rules.clone()))
      }
      _ => Zone::Floating,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn date(year: i32, month: u32, day: u32) -> Date {
    Date::new(year, month, day).unwrap()
  }

  fn until(_: &str) -> Option<(Date, u32)> {
    None
  }

  /// Central Europe as Outlook's VTIMEZONE writes it.
  fn central_europe() -> Rules {
    let rule = |text: &str| rrule::parse(text, &until).unwrap();
    Rules {
      observances: vec![
        Observance {
          start: (date(1601, 10, 28), 3 * 3600),
          offset_from: 7200,
          offset_to: 3600,
          rule: Some(rule("FREQ=YEARLY;BYDAY=-1SU;BYMONTH=10")),
          dates: Vec::new(),
        },
        Observance {
          start: (date(1601, 3, 25), 2 * 3600),
          offset_from: 3600,
          offset_to: 7200,
          rule: Some(rule("FREQ=YEARLY;BYDAY=-1SU;BYMONTH=3")),
          dates: Vec::new(),
        },
      ],
    }
  }

  #[test]
  fn vtimezone_rules_switch_on_their_days() {
    let zone = Zone::Rules(Arc::new(central_europe()));
    let epoch =
      |date: Date, seconds: u32| zone.to_epoch(date, seconds).unwrap();
    // Winter: UTC+1; summer: UTC+2.
    let winter = epoch(date(2026, 1, 15), 9 * 3600);
    assert_eq!(winter, wall_seconds(date(2026, 1, 15), 8 * 3600));
    let summer = epoch(date(2026, 7, 15), 9 * 3600);
    assert_eq!(summer, wall_seconds(date(2026, 7, 15), 7 * 3600));
    // 29 March 2026 02:00 becomes 03:00; 01:59 is still winter.
    let before = epoch(date(2026, 3, 29), 3600 + 59 * 60);
    assert_eq!(before, wall_seconds(date(2026, 3, 29), 59 * 60));
    let after = epoch(date(2026, 3, 29), 3 * 3600);
    assert_eq!(after, wall_seconds(date(2026, 3, 29), 3600));
    // 25 October 2026 at 03:00 summer time goes back to 02:00.
    let late = epoch(date(2026, 10, 25), 4 * 3600);
    assert_eq!(late, wall_seconds(date(2026, 10, 25), 3 * 3600));
    // A time in the spring gap moves forward; one in the autumn fold
    // is the earlier.
    let gap = epoch(date(2026, 3, 29), 2 * 3600 + 1800);
    assert_eq!(gap, wall_seconds(date(2026, 3, 29), 3600 + 1800));
    let fold = epoch(date(2026, 10, 25), 2 * 3600 + 1800);
    assert_eq!(fold, wall_seconds(date(2026, 10, 25), 1800));
    // And back from epochs to wall times.
    assert_eq!(zone.wall(summer), Some((date(2026, 7, 15), 9 * 3600)));
    assert_eq!(zone.wall(winter), Some((date(2026, 1, 15), 9 * 3600)));
  }

  #[test]
  fn named_zones_agree_with_the_rules() {
    let Some(berlin) = system_lookup("Europe/Berlin") else {
      // No zoneinfo on this machine.
      return;
    };
    let named = Zone::Named(berlin);
    let rules = Zone::Rules(Arc::new(central_europe()));
    for (month, day, hour) in [(1, 15, 9), (3, 29, 1), (3, 29, 3), (7, 1, 23)] {
      let wall = (date(2026, month, day), hour * 3600);
      assert_eq!(
        named.to_epoch(wall.0, wall.1),
        rules.to_epoch(wall.0, wall.1),
        "{wall:?}"
      );
    }
    let instant = named.to_epoch(date(2026, 7, 1), 23 * 3600).unwrap();
    assert_eq!(named.wall(instant), rules.wall(instant));
    assert_eq!(Zone::Floating.to_epoch(date(2026, 1, 1), 0), None);
    assert_eq!(
      Zone::Utc.wall(wall_seconds(date(2026, 1, 1), 61)),
      Some((date(2026, 1, 1), 61))
    );
  }

  #[test]
  fn tzids_resolve_by_iana_windows_and_path_names() {
    let known = |name: &str| {
      ["Europe/Berlin", "America/New_York", "Asia/Kolkata"]
        .contains(&name)
        .then(|| TimeZone::fixed(Offset::constant(1)))
    };
    let mut blocks = HashMap::new();
    blocks.insert(
      "Customized Time Zone".to_owned(),
      Block {
        rules: central_europe(),
        location: None,
      },
    );
    blocks.insert(
      "Google's".to_owned(),
      Block {
        rules: Rules::default(),
        location: Some("Asia/Kolkata".into()),
      },
    );
    let mut resolver = Resolver::new(blocks, &known);
    for tzid in [
      "Europe/Berlin",
      "W. Europe Standard Time",
      "eastern standard time",
      "/mozilla.org/20050126_1/Europe/Berlin",
      "/citadel.org/20190914_1/America/New_York",
      "Google's",
    ] {
      assert!(matches!(resolver.zone(tzid), Zone::Named(_)), "{tzid}");
    }
    assert!(matches!(
      resolver.zone("Customized Time Zone"),
      Zone::Rules(_)
    ));
    assert_eq!(resolver.zone("Mars/Olympus"), Zone::Floating);
    assert_eq!(resolver.zone("Mars/Olympus"), Zone::Floating);
    assert_eq!(resolver.unknown, vec!["Mars/Olympus".to_owned()]);
    assert_eq!(windows_zone("FLE Standard Time"), Some("Europe/Kyiv"));
  }

  #[test]
  fn every_windows_zone_is_in_the_system_zoneinfo() {
    if system_lookup("Europe/Berlin").is_none() {
      return;
    }
    let missing: Vec<&str> = WINDOWS_ZONES
      .iter()
      .filter(|(_, iana)| system_lookup(iana).is_none())
      .map(|(_, iana)| *iana)
      .collect();
    assert!(missing.is_empty(), "{missing:?}");
  }

  #[test]
  fn utc_offsets_parse() {
    assert_eq!(utc_offset("+0100"), Some(3600));
    assert_eq!(utc_offset("-0530"), Some(-19_800));
    assert_eq!(utc_offset("+013015"), Some(5415));
    assert_eq!(utc_offset("0100"), None);
    assert_eq!(utc_offset("+1"), None);
    assert_eq!(utc_offset("+2460"), None);
  }
}
