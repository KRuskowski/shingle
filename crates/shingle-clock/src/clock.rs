//! Local time from the C library, so that `TZ`, `/etc/localtime` and the
//! locale's `LC_TIME` apply as in any other clock; the texts the widget
//! shows; and when it next has to wake.

use std::ffi::CString;

use crate::civil::Date;

unsafe extern "C" {
  /// POSIX `tzset(3)`, which the `libc` crate does not declare on Linux.
  fn tzset();
}

/// A broken-down local time.
#[derive(Clone, Copy, Debug)]
pub struct LocalTime {
  /// The date.
  pub date: Date,
  /// The hour, 0 to 23.
  pub hour: u32,
  /// The minute.
  pub minute: u32,
  /// The second, 0 to 60.
  pub second: u32,
  tm: libc::tm,
}

impl PartialEq for LocalTime {
  fn eq(&self, other: &Self) -> bool {
    (self.date, self.hour, self.minute, self.second)
      == (other.date, other.hour, other.minute, other.second)
  }
}

/// Makes the C library's time formatting follow the locale's `LC_TIME`,
/// for month and day names. Called once at start.
pub fn use_locale() {
  // SAFETY: called before any other thread exists; the empty string
  // selects the environment's locale.
  unsafe {
    libc::setlocale(libc::LC_TIME, c"".as_ptr());
  }
}

/// The local time at `epoch` seconds, after re-reading the time zone, so
/// that a change of `/etc/localtime` applies at the next wake.
pub fn local_time(epoch: i64) -> LocalTime {
  // SAFETY: tzset and localtime_r only read the time zone files and
  // write the `tm` given; the widget has no other threads calling them.
  let tm = unsafe {
    tzset();
    let mut tm: libc::tm = std::mem::zeroed();
    let time = epoch as libc::time_t;
    libc::localtime_r(&time, &mut tm);
    tm
  };
  LocalTime {
    date: Date {
      year: tm.tm_year + 1900,
      month: (tm.tm_mon + 1) as u32,
      day: tm.tm_mday as u32,
    },
    hour: tm.tm_hour as u32,
    minute: tm.tm_min as u32,
    second: tm.tm_sec as u32,
    tm,
  }
}

/// The local date at `epoch` seconds, without re-reading the time zone:
/// for the many conversions of one calendar update, after a
/// [`local_time`] has read it. Safe from any thread.
pub fn local_date(epoch: i64) -> Date {
  // SAFETY: localtime_r writes only the `tm` given; glibc guards its
  // time zone state with a lock.
  let tm = unsafe {
    let mut tm: libc::tm = std::mem::zeroed();
    let time = epoch as libc::time_t;
    libc::localtime_r(&time, &mut tm);
    tm
  };
  Date {
    year: tm.tm_year + 1900,
    month: (tm.tm_mon + 1) as u32,
    day: tm.tm_mday as u32,
  }
}

/// The seconds since the epoch of local `date` at `hour`:`minute`:`second`,
/// as `mktime(3)` resolves it, or `None` when it cannot.
pub fn epoch_of(
  date: Date,
  hour: u32,
  minute: u32,
  second: u32,
) -> Option<i64> {
  // SAFETY: mktime reads and normalizes the `tm` given.
  let time = unsafe {
    tzset();
    let mut tm: libc::tm = std::mem::zeroed();
    tm.tm_year = date.year - 1900;
    tm.tm_mon = date.month as i32 - 1;
    tm.tm_mday = date.day as i32;
    tm.tm_hour = hour as i32;
    tm.tm_min = minute as i32;
    tm.tm_sec = second as i32;
    tm.tm_isdst = -1;
    libc::mktime(&mut tm)
  };
  (time != -1).then_some(time)
}

/// `format` in strftime's notation for `tm`, or an empty string when it
/// is empty or holds a NUL.
fn strftime(format: &str, tm: &libc::tm) -> String {
  let Ok(format) = CString::new(format) else {
    return String::new();
  };
  if format.as_bytes().is_empty() {
    return String::new();
  }
  let mut buffer = vec![0_u8; 256];
  // SAFETY: the buffer's length is passed; strftime writes at most that
  // many bytes, NUL included, and returns how many it wrote before it.
  let written = unsafe {
    libc::strftime(
      buffer.as_mut_ptr().cast(),
      buffer.len(),
      format.as_ptr(),
      tm,
    )
  };
  buffer.truncate(written);
  String::from_utf8_lossy(&buffer).into_owned()
}

impl LocalTime {
  /// `format` in strftime's notation, in the locale's names.
  pub fn format(&self, format: &str) -> String {
    strftime(format, &self.tm)
  }

  /// The clock's digits: `HH:MM`, or `HH:MM:SS` with `seconds`; with
  /// `twelve_hour` the hour runs 01 to 12. Hours keep two digits so that
  /// the width never changes.
  pub fn digits(&self, twelve_hour: bool, seconds: bool) -> String {
    let hour = if twelve_hour {
      (self.hour + 11) % 12 + 1
    } else {
      self.hour
    };
    if seconds {
      format!("{hour:02}:{:02}:{:02}", self.minute, self.second)
    } else {
      format!("{hour:02}:{:02}", self.minute)
    }
  }

  /// `AM` or `PM`, for a 12-hour clock.
  pub fn meridiem(&self) -> &'static str {
    if self.hour < 12 { "AM" } else { "PM" }
  }
}

/// The calendar's title for the month of `date`, such as `November 2026`
/// in the locale's month names.
pub fn month_title(date: Date) -> String {
  strftime("%B %Y", &date_tm(date))
}

/// The abbreviated name of `month` (1 to 12) in the locale's names,
/// such as `Nov`.
pub fn short_month_name(month: u32) -> String {
  let date = Date {
    year: 2024,
    month: month.clamp(1, 12),
    day: 1,
  };
  strftime("%b", &date_tm(date))
}

/// The two-letter name of ISO `weekday` (1 for Monday), from the
/// locale's abbreviated names.
pub fn weekday_name(weekday: u32) -> String {
  // 2024-01-01 was a Monday.
  let date = Date {
    year: 2024,
    month: 1,
    day: weekday.clamp(1, 7),
  };
  strftime("%a", &date_tm(date)).chars().take(2).collect()
}

/// A `tm` holding `date` at midnight, with its weekday and day of the
/// year, for strftime.
fn date_tm(date: Date) -> libc::tm {
  // SAFETY: a zeroed `tm` is a valid value; only fields are written.
  let mut tm: libc::tm = unsafe { std::mem::zeroed() };
  tm.tm_year = date.year - 1900;
  tm.tm_mon = date.month as i32 - 1;
  tm.tm_mday = date.day as i32;
  tm.tm_wday = (date.weekday() % 7) as i32;
  let january = Date {
    year: date.year,
    month: 1,
    day: 1,
  };
  tm.tm_yday = (date.days() - january.days()) as i32;
  tm
}

/// The epoch second at which the shown time next changes after `now`:
/// the next whole minute, or the next whole second with `seconds`. Every
/// time zone in use is offset from UTC by whole minutes, so local minutes
/// start on epoch minutes, midnight among them.
pub fn next_wake(now: i64, seconds: bool) -> i64 {
  let step = if seconds { 1 } else { 60 };
  (now.div_euclid(step) + 1) * step
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn wakes_fall_on_the_next_minute_or_second() {
    assert_eq!(next_wake(0, false), 60);
    assert_eq!(next_wake(59, false), 60);
    assert_eq!(next_wake(60, false), 120);
    assert_eq!(next_wake(1_795_996_799, false), 1_795_996_800);
    assert_eq!(next_wake(1_795_996_799, true), 1_795_996_800);
    assert_eq!(next_wake(1_795_996_800, true), 1_795_996_801);
    assert_eq!(next_wake(-1, false), 0);
    // Midnight UTC is a minute boundary like any other.
    let midnight = Date::new(2026, 11, 30).unwrap().days() * 86_400;
    assert_eq!(next_wake(midnight - 30, false), midnight);
  }

  fn at(hour: u32, minute: u32, second: u32) -> LocalTime {
    let mut time = local_time(0);
    time.hour = hour;
    time.minute = minute;
    time.second = second;
    time
  }

  #[test]
  fn digits_keep_their_width() {
    assert_eq!(at(9, 5, 7).digits(false, false), "09:05");
    assert_eq!(at(9, 5, 7).digits(false, true), "09:05:07");
    assert_eq!(at(0, 0, 0).digits(true, false), "12:00");
    assert_eq!(at(0, 0, 0).meridiem(), "AM");
    assert_eq!(at(12, 30, 0).digits(true, false), "12:30");
    assert_eq!(at(12, 30, 0).meridiem(), "PM");
    assert_eq!(at(23, 59, 59).digits(true, true), "11:59:59");
    assert_eq!(at(13, 1, 0).digits(false, false), "13:01");
  }

  #[test]
  fn numeric_formats_and_names_come_from_strftime() {
    let date = Date::new(2026, 11, 29).unwrap();
    let tm = date_tm(date);
    assert_eq!(strftime("%Y-%m-%d", &tm), "2026-11-29");
    assert_eq!(strftime("%j %u", &tm), "333 7");
    assert_eq!(strftime("", &tm), "");
    assert_eq!(strftime("a\0b", &tm), "");
    // The C locale unless LC_TIME was taken from the environment.
    assert_eq!(weekday_name(1).chars().count(), 2);
    assert!(month_title(date).ends_with("2026"));
    assert!(!short_month_name(11).is_empty());
    assert_ne!(short_month_name(1), short_month_name(2));
  }

  #[test]
  fn local_time_and_mktime_agree() {
    let date = Date::new(2026, 11, 29).unwrap();
    let epoch = epoch_of(date, 10, 40, 18).unwrap();
    let time = local_time(epoch);
    assert_eq!(time.date, date);
    assert_eq!((time.hour, time.minute, time.second), (10, 40, 18));
    assert_eq!(time, local_time(epoch));
    assert_ne!(time, local_time(epoch + 1));
    assert_eq!(local_date(epoch), date);
  }
}
