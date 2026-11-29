//! Proleptic Gregorian dates: leap years, weekdays, ISO weeks and the
//! month grid the calendar draws. Days are counted from 1970-01-01 with
//! Howard Hinnant's `days_from_civil` and `civil_from_days`.

/// A calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
  /// The year, such as 2026.
  pub year: i32,
  /// The month, 1 to 12.
  pub month: u32,
  /// The day of the month, 1 to 31.
  pub day: u32,
}

/// Whether `year` has a 29 February.
pub fn is_leap(year: i32) -> bool {
  (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The number of days in `month` (1 to 12) of `year`.
pub fn days_in_month(year: i32, month: u32) -> u32 {
  match month {
    1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
    4 | 6 | 9 | 11 => 30,
    2 if is_leap(year) => 29,
    2 => 28,
    _ => 0,
  }
}

impl Date {
  /// The date, or `None` when the day does not exist.
  pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
    (day >= 1 && day <= days_in_month(year, month)).then_some(Self {
      year,
      month,
      day,
    })
  }

  /// Days since 1970-01-01, negative before.
  pub fn days(self) -> i64 {
    let year = i64::from(self.year) - i64::from(self.month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(self.month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5
      + i64::from(self.day)
      - 1;
    let day_of_era =
      year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
  }

  /// The date `days` days after 1970-01-01.
  pub fn from_days(days: i64) -> Self {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
      - day_of_era / 146_096)
      / 365;
    let day_of_year =
      day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
      shifted_month + 3
    } else {
      shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Self {
      year: year as i32,
      month,
      day,
    }
  }

  /// The date `count` days later (earlier when negative).
  pub fn add_days(self, count: i64) -> Self {
    Self::from_days(self.days() + count)
  }

  /// The ISO weekday: 1 for Monday to 7 for Sunday.
  pub fn weekday(self) -> u32 {
    // 1970-01-01 was a Thursday.
    ((self.days() + 3).rem_euclid(7) + 1) as u32
  }

  /// The ISO 8601 week-numbering year and week, 1 to 53: the week
  /// holding the year's first Thursday is week 1.
  pub fn iso_week(self) -> (i32, u32) {
    let thursday = self.add_days(4 - i64::from(self.weekday()));
    let first = Self {
      year: thursday.year,
      month: 1,
      day: 1,
    };
    let week = (thursday.days() - first.days()) / 7 + 1;
    (thursday.year, week as u32)
  }

  /// The first day of the month after this date's.
  pub fn next_month(self) -> Self {
    if self.month == 12 {
      Self {
        year: self.year + 1,
        month: 1,
        day: 1,
      }
    } else {
      Self {
        year: self.year,
        month: self.month + 1,
        day: 1,
      }
    }
  }
}

/// One month laid out in weeks for the calendar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonthGrid {
  /// The month's year.
  pub year: i32,
  /// The month, 1 to 12.
  pub month: u32,
  /// The ISO weekdays of the columns, from the configured first day.
  pub columns: [u32; 7],
  /// The weeks, each the day of the month in each column or `None` for
  /// a day of the month before or after.
  pub weeks: Vec<[Option<u32>; 7]>,
  /// The ISO week number of each week: the week of its fourth column,
  /// which holds most of its days (the Thursday when weeks start on
  /// Monday).
  pub week_numbers: Vec<u32>,
}

/// The grid of `month` of `year` with weeks starting on `first_weekday`
/// (1 for Monday to 7 for Sunday): four to six weeks.
pub fn month_grid(year: i32, month: u32, first_weekday: u32) -> MonthGrid {
  let first_weekday = first_weekday.clamp(1, 7);
  let mut columns = [0; 7];
  for (index, column) in columns.iter_mut().enumerate() {
    *column = (first_weekday - 1 + index as u32) % 7 + 1;
  }
  let first = Date {
    year,
    month,
    day: 1,
  };
  let lead = (first.weekday() + 7 - first_weekday) % 7;
  let length = days_in_month(year, month);
  let rows = (lead + length).div_ceil(7);
  let start = first.days() - i64::from(lead);
  let mut weeks = Vec::new();
  let mut week_numbers = Vec::new();
  for row in 0..rows {
    let mut week = [None; 7];
    for (column, cell) in week.iter_mut().enumerate() {
      let date = Date::from_days(start + i64::from(row * 7) + column as i64);
      if date.month == month && date.year == year {
        *cell = Some(date.day);
      }
    }
    weeks.push(week);
    let middle = Date::from_days(start + i64::from(row * 7) + 3);
    week_numbers.push(middle.iso_week().1);
  }
  MonthGrid {
    year,
    month,
    columns,
    weeks,
    week_numbers,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn date(year: i32, month: u32, day: u32) -> Date {
    Date::new(year, month, day).unwrap()
  }

  #[test]
  fn leap_years_follow_the_gregorian_rules() {
    assert!(is_leap(2024) && is_leap(2000) && is_leap(2400));
    assert!(!is_leap(2026) && !is_leap(1900) && !is_leap(2100));
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2026, 2), 28);
    assert_eq!(days_in_month(2000, 2), 29);
    assert_eq!(days_in_month(1900, 2), 28);
    assert_eq!(days_in_month(2026, 4), 30);
    assert_eq!(days_in_month(2026, 12), 31);
    assert_eq!(Date::new(2026, 2, 29), None);
    assert!(Date::new(2028, 2, 29).is_some());
    assert_eq!(Date::new(2026, 13, 1), None);
    assert_eq!(Date::new(2026, 1, 0), None);
  }

  #[test]
  fn days_round_trip_and_count_from_1970() {
    assert_eq!(date(1970, 1, 1).days(), 0);
    assert_eq!(date(2000, 3, 1).days(), 11_017);
    assert_eq!(date(1969, 12, 31).days(), -1);
    for days in -800_000..800_000 {
      if days % 997 != 0 {
        continue;
      }
      assert_eq!(Date::from_days(days).days(), days);
    }
    assert_eq!(date(2024, 2, 28).add_days(1), date(2024, 2, 29));
    assert_eq!(date(2026, 2, 28).add_days(1), date(2026, 3, 1));
    assert_eq!(date(2026, 12, 31).add_days(1), date(2027, 1, 1));
    assert_eq!(date(2026, 12, 9).next_month(), date(2027, 1, 1));
  }

  #[test]
  fn weekdays_and_iso_weeks_match_known_dates() {
    // 2026-11-29 is a Sunday in ISO week 48.
    assert_eq!(date(2026, 11, 29).weekday(), 7);
    assert_eq!(date(2026, 11, 29).iso_week(), (2026, 48));
    assert_eq!(date(1970, 1, 1).weekday(), 4);
    // 2021-01-03 belongs to 2020's week 53; 2024-12-30 to 2025's week 1.
    assert_eq!(date(2021, 1, 3).iso_week(), (2020, 53));
    assert_eq!(date(2021, 1, 4).iso_week(), (2021, 1));
    assert_eq!(date(2024, 12, 30).iso_week(), (2025, 1));
    assert_eq!(date(2026, 12, 31).iso_week(), (2026, 53));
  }

  #[test]
  fn november_2026_starts_on_a_sunday() {
    let grid = month_grid(2026, 11, 1);
    assert_eq!(grid.columns, [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(grid.weeks.len(), 6);
    assert_eq!(grid.weeks[0], [None, None, None, None, None, None, Some(1)]);
    assert_eq!(grid.weeks[5][0], Some(30));
    assert_eq!(grid.weeks[5][1], None);
    assert_eq!(grid.week_numbers, vec![44, 45, 46, 47, 48, 49]);
    let sunday = month_grid(2026, 11, 7);
    assert_eq!(sunday.columns, [7, 1, 2, 3, 4, 5, 6]);
    assert_eq!(sunday.weeks.len(), 5);
    assert_eq!(sunday.weeks[0][0], Some(1));
    assert_eq!(sunday.weeks[4][1], Some(30));
    let saturday = month_grid(2026, 11, 6);
    assert_eq!(saturday.columns[0], 6);
    assert_eq!(saturday.weeks[0][1], Some(1));
  }

  #[test]
  fn months_take_four_to_six_weeks() {
    // February 2027 starts on a Monday: exactly four weeks.
    assert_eq!(month_grid(2027, 2, 1).weeks.len(), 4);
    // February 2024 has 29 days from a Thursday: five.
    let leap = month_grid(2024, 2, 1);
    assert_eq!(leap.weeks.len(), 5);
    assert_eq!(leap.weeks[4][3], Some(29));
    for year in 2000..2040 {
      for month in 1..=12 {
        for first in 1..=7 {
          let grid = month_grid(year, month, first);
          let days: Vec<u32> =
            grid.weeks.iter().flatten().flatten().copied().collect();
          assert_eq!(
            days,
            (1..=days_in_month(year, month)).collect::<Vec<_>>()
          );
          assert!((4..=6).contains(&grid.weeks.len()));
          assert!(grid.weeks[0].iter().any(Option::is_some));
          assert!(grid.weeks.last().unwrap().iter().any(Option::is_some));
        }
      }
    }
  }
}
