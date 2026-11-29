use jiff::tz::{Offset, TimeZone};

use super::*;

/// UTC+1, as Berlin in winter.
fn berlin_winter(epoch: i64) -> Date {
  Date::from_days((epoch + 3600).div_euclid(86_400))
}

/// Europe/Berlin from the system's zoneinfo, as the widget runs there.
fn berlin(epoch: i64) -> Date {
  let zone = Zone::Named(
    TimeZone::get("Europe/Berlin").expect("the system has zoneinfo"),
  );
  zone.wall(epoch).unwrap().0
}

fn parse(text: &str) -> (Calendar, Vec<String>) {
  Calendar::parse(text)
}

fn days(calendar: &Calendar, year: i32, month: u32) -> Vec<u32> {
  calendar
    .days_with_events(year, month, &berlin_winter)
    .into_iter()
    .collect()
}

fn days_in_berlin(calendar: &Calendar, year: i32, month: u32) -> Vec<u32> {
  calendar
    .days_with_events(year, month, &berlin)
    .into_iter()
    .collect()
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
  assert_eq!(calendar.events[0].time, None);
  assert_eq!(calendar.events[0].uid, "1");
  assert_eq!(calendar.events[1].time, Some(9 * 3600));
  assert_eq!(calendar.events[1].duration, 3600);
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
fn utc_and_zoned_times_move_to_local_dates() {
  // 23:30 UTC on the 5th is 00:30 on the 6th in Berlin; 23:30 in New
  // York is 05:30 the next day in Berlin, and 07:59:59 in Tokyo is
  // 23:59:59 the day before in Berlin.
  let (calendar, warnings) = parse(&wrap(
    "BEGIN:VEVENT\nDTSTART:20261205T233000Z\nSUMMARY:Call\nEND:VEVENT\n\
     BEGIN:VEVENT\nDTSTART;TZID=Europe/Berlin:20261207T233000\n\
     SUMMARY:Local\nEND:VEVENT\n\
     BEGIN:VEVENT\nDTSTART;TZID=America/New_York:20261210T233000\n\
     END:VEVENT\n\
     BEGIN:VEVENT\nDTSTART;TZID=Asia/Tokyo:20261215T075959\n\
     END:VEVENT\n",
  ));
  assert!(warnings.is_empty(), "{warnings:?}");
  assert_eq!(days(&calendar, 2026, 12), vec![6, 7, 11, 14]);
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
  assert_eq!(days(&calendar, 2026, 12), vec![1]);
}

#[test]
fn broken_events_are_reported_by_line_and_skipped() {
  let (calendar, warnings) = parse(&wrap(
    "BEGIN:VEVENT\nSUMMARY:No start\nEND:VEVENT\n\
     BEGIN:VEVENT\nDTSTART:2026-12-01\nSUMMARY:Dashes\nEND:VEVENT\n\
     BEGIN:VEVENT\nDTSTART:20261301\nSUMMARY:Month 13\nEND:VEVENT\n\
     garbage without a colon\n",
  ));
  assert!(calendar.events.is_empty());
  assert_eq!(warnings.len(), 6, "{warnings:?}");
  assert_eq!(warnings[0], "line 15: not a content line");
  assert!(warnings.contains(&"line 5: an event has no DTSTART".to_owned()));
  // No title is ever in a warning.
  assert!(
    warnings
      .iter()
      .all(|warning| !warning.contains("Dashes") && !warning.contains("start"))
  );
  assert_eq!(parse("").0, Calendar::default());
}

#[test]
fn recurring_events_repeat_as_their_rule_says() {
  let (calendar, warnings) = parse(&wrap(
    "BEGIN:VEVENT\nDTSTART;VALUE=DATE:19900314\nRRULE:FREQ=YEARLY\n\
     SUMMARY:Birthday\nEND:VEVENT\n\
     BEGIN:VEVENT\nDTSTART:20261102T100000\n\
     RRULE:FREQ=WEEKLY;BYDAY=MO,TH;UNTIL=20261112T235959\n\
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
     RRULE:FREQ=YEARLY;BYWEEKNO=20\nSUMMARY:Odd\nEND:VEVENT\n",
  ));
  assert_eq!(warnings.len(), 1);
  assert!(warnings[0].contains("BYWEEKNO=20"), "{warnings:?}");
  assert!(warnings[0].starts_with("line 6:"), "{warnings:?}");
  assert_eq!(days(&calendar, 2026, 12), vec![1]);
  assert!(days(&calendar, 2027, 1).is_empty());
}

#[test]
fn overrides_and_cancellations_replace_their_occurrences() {
  let (calendar, warnings) = parse(&wrap(
    "BEGIN:VEVENT\nUID:w\nDTSTART:20261102T100000\nRRULE:FREQ=WEEKLY\n\
     END:VEVENT\n\
     BEGIN:VEVENT\nUID:w\nRECURRENCE-ID:20261109T100000\n\
     DTSTART:20261111T100000\nEND:VEVENT\n\
     BEGIN:VEVENT\nUID:w\nRECURRENCE-ID:20261116T100000\n\
     DTSTART:20261116T100000\nSTATUS:CANCELLED\nEND:VEVENT\n\
     BEGIN:VEVENT\nUID:gone\nDTSTART;VALUE=DATE:20261103\n\
     STATUS:CANCELLED\nEND:VEVENT\n\
     BEGIN:VEVENT\nUID:gone\nRECURRENCE-ID;VALUE=DATE:20261103\n\
     DTSTART;VALUE=DATE:20261104\nEND:VEVENT\n\
     BEGIN:VEVENT\nUID:orphan\nRECURRENCE-ID:20261120T100000\n\
     DTSTART:20261120T100000\nEND:VEVENT\n",
  ));
  assert!(warnings.is_empty(), "{warnings:?}");
  // The 9th moved to the 11th, the 16th cancelled; an override without
  // its event still shows.
  assert_eq!(days(&calendar, 2026, 11), vec![2, 11, 20, 23, 30]);
}

#[test]
fn rdates_add_occurrences() {
  let (calendar, _) = parse(&wrap(
    "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261102\nRRULE:FREQ=WEEKLY;COUNT=2\n\
     RDATE;VALUE=DATE:20261120,20261125\nEND:VEVENT\n",
  ));
  assert_eq!(days(&calendar, 2026, 11), vec![2, 9, 20, 25]);
}

#[test]
fn a_google_export_marks_the_right_days() {
  let (calendar, warnings) = parse(include_str!("../../testdata/google.ics"));
  assert!(warnings.is_empty(), "{warnings:?}");
  // Standup on Mondays but the 2nd (EXDATE), the 16th (moved to the
  // 17th) and the 23rd (cancelled); the trip from the 26th to the 28th;
  // the late call at 00:30 on the 10th in Berlin; the New York book
  // club on the second Wednesday, the 11th, at 01:00 on the 12th in
  // Berlin; the course on Tuesdays until the 3rd; no cancelled party.
  assert_eq!(
    days_in_berlin(&calendar, 2026, 11),
    vec![3, 9, 10, 12, 17, 26, 27, 28, 30]
  );
  assert_eq!(
    days_in_berlin(&calendar, 2026, 10),
    vec![5, 6, 12, 13, 15, 19, 20, 26, 27]
  );
  // Before New York's summer time the book club is at 01:00 the next
  // day too; Anna's birthday on the 14th.
  assert_eq!(
    days_in_berlin(&calendar, 2027, 3),
    vec![1, 8, 11, 14, 15, 22, 29]
  );
}

#[test]
fn an_outlook_export_marks_the_right_days() {
  let (calendar, warnings) = parse(include_str!("../../testdata/outlook.ics"));
  assert!(warnings.is_empty(), "{warnings:?}");
  // Every Windows-named zone resolved through the system's zoneinfo,
  // and the customized zone through its VTIMEZONE.
  assert!(
    calendar
      .events
      .iter()
      .filter(|event| event.time.is_some())
      .all(|event| matches!(event.zone, Zone::Named(_) | Zone::Rules(_)))
  );
  assert!(
    calendar
      .events
      .iter()
      .any(|event| matches!(event.zone, Zone::Rules(_)))
  );
  // The daily sync on the 2nd and 4th (the 3rd excluded); the 1:1 on
  // the 5th and the 20th (moved from the 19th); the Pacific team
  // meeting on the second Tuesday at 16:00, the 11th in Berlin; the
  // holiday on the 24th; the Bangalore call at 03:00 on the 27th, the
  // evening before in Berlin; no cancelled review.
  assert_eq!(
    days_in_berlin(&calendar, 2026, 11),
    vec![2, 4, 5, 11, 20, 24, 26]
  );
  assert_eq!(days_in_berlin(&calendar, 2026, 10), vec![8, 14, 22]);
  assert_eq!(days_in_berlin(&calendar, 2026, 12), vec![3, 9, 17, 24, 31]);
  // The team meeting's twelve: January to December 2026, none after.
  assert_eq!(days_in_berlin(&calendar, 2027, 1), vec![14, 28]);
}

#[test]
fn unknown_zones_are_local_time_with_a_warning() {
  let lookup = |_: &str| None;
  let (calendar, warnings) = Calendar::parse_with(
    &wrap(
      "BEGIN:VEVENT\nDTSTART;TZID=Mars/Olympus:20261201T233000\nEND:VEVENT\n\
       BEGIN:VEVENT\nDTSTART;TZID=Mars/Olympus:20261202T233000\nEND:VEVENT\n",
    ),
    &lookup,
  );
  assert_eq!(warnings.len(), 1, "{warnings:?}");
  assert!(warnings[0].contains("Mars/Olympus"));
  assert_eq!(calendar.events[0].zone, Zone::Floating);
  assert_eq!(days(&calendar, 2026, 12), vec![1, 2]);
}

#[test]
fn a_vtimezone_alone_still_places_the_times() {
  // No zoneinfo at all: the VTIMEZONE's rules place 23:30 in New York
  // (UTC-5 in December) at 05:30 the next day in Berlin's winter.
  let lookup = |_: &str| None;
  let text = include_str!("../../testdata/google.ics").replace(
    "END:VCALENDAR",
    "BEGIN:VEVENT\r\nDTSTART;TZID=America/New_York:20261210T233000\r\n\
     END:VEVENT\r\nEND:VCALENDAR",
  );
  let (calendar, warnings) = Calendar::parse_with(&text, &lookup);
  assert!(warnings.is_empty(), "{warnings:?}");
  assert!(days(&calendar, 2026, 12).contains(&11));
}

#[test]
fn fixed_offset_zones_work() {
  let lookup = |name: &str| {
    (name == "Fixed").then(|| TimeZone::fixed(Offset::constant(-10)))
  };
  let (calendar, _) = Calendar::parse_with(
    &wrap("BEGIN:VEVENT\nDTSTART;TZID=Fixed:20261201T200000\nEND:VEVENT\n"),
    &lookup,
  );
  // 20:00 at UTC-10 is 07:00 the next day at UTC+1.
  assert_eq!(days(&calendar, 2026, 12), vec![2]);
}

#[test]
fn years_of_events_stay_cheap() {
  // Ten years of daily events plus an old daily rule, as a large export.
  let mut events = String::new();
  let start = Date::new(2017, 1, 1).unwrap();
  for offset in 0..3650 {
    let day = start.add_days(offset);
    events.push_str(&format!(
      "BEGIN:VEVENT\nUID:e{offset}\nDTSTART;TZID=Europe/Berlin:\
       {:04}{:02}{:02}T120000\nDURATION:PT1H\nEND:VEVENT\n",
      day.year, day.month, day.day
    ));
  }
  events.push_str(
    "BEGIN:VEVENT\nUID:old\nDTSTART;TZID=Europe/Berlin:16010101T120000\n\
     RRULE:FREQ=DAILY\nEND:VEVENT\n",
  );
  let started = std::time::Instant::now();
  let (calendar, warnings) = parse(&wrap(&events));
  assert!(warnings.is_empty(), "{warnings:?}");
  assert_eq!(calendar.events.len(), 3651);
  assert_eq!(days_in_berlin(&calendar, 2026, 11).len(), 30);
  // Generous for debug builds on a loaded machine.
  assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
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
