//! What the window mode's calendar shows and how input moves it
//! (docs/design/clock-widget.md, "Navigation"): today's month until a
//! key, the wheel or a click moves to another month or to the year view,
//! and today's month again after [`IDLE_SECONDS`] without input. The
//! desktop mode never navigates.

use crate::civil::Date;

/// How long the calendar stays away from today's month without input.
pub const IDLE_SECONDS: i64 = 60;

/// What the calendar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
  /// One month.
  Month {
    /// Its year.
    year: i32,
    /// The month, 1 to 12.
    month: u32,
  },
  /// Twelve small months.
  Year {
    /// The year.
    year: i32,
    /// The month Esc returns to.
    month: u32,
  },
}

/// What input asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
  /// The month before; the year before in the year view.
  PreviousMonth,
  /// The month after; the year after in the year view.
  NextMonth,
  /// The year before.
  PreviousYear,
  /// The year after.
  NextYear,
  /// Today's month.
  Today,
  /// The year view of the shown year.
  YearView,
  /// Month `n` of the year view's year.
  OpenMonth(u32),
  /// From the year view back to its month.
  Back,
}

/// A key, by what navigation needs of its keysym.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
  /// Left arrow.
  Left,
  /// Right arrow.
  Right,
  /// Page Up.
  PageUp,
  /// Page Down.
  PageDown,
  /// Home.
  Home,
  /// The letter t, either case.
  T,
  /// `[` (or `{`, its shifted form).
  BracketLeft,
  /// `]` (or `}`).
  BracketRight,
  /// Escape.
  Escape,
}

/// What `key` does, with Shift held or not.
pub fn key_action(key: Key, shift: bool) -> Option<Action> {
  Some(match (key, shift) {
    (Key::Left | Key::PageUp, false) => Action::PreviousMonth,
    (Key::Right | Key::PageDown, false) => Action::NextMonth,
    (Key::Left | Key::PageUp, true) | (Key::BracketLeft, _) => {
      Action::PreviousYear
    }
    (Key::Right | Key::PageDown, true) | (Key::BracketRight, _) => {
      Action::NextYear
    }
    (Key::Home | Key::T, _) => Action::Today,
    (Key::Escape, _) => Action::Back,
  })
}

/// What `steps` wheel clicks (positive down) do: months, or years with
/// Shift or on the horizontal wheel.
pub fn wheel_action(steps: i32, years: bool) -> Option<Action> {
  match (steps.signum(), years) {
    (0, _) => None,
    (-1, false) => Some(Action::PreviousMonth),
    (_, false) => Some(Action::NextMonth),
    (-1, true) => Some(Action::PreviousYear),
    (_, true) => Some(Action::NextYear),
  }
}

/// The month `delta` months after `year`-`month`.
pub fn add_months(year: i32, month: u32, delta: i32) -> (i32, u32) {
  let index = i64::from(year) * 12 + i64::from(month) - 1 + i64::from(delta);
  (index.div_euclid(12) as i32, index.rem_euclid(12) as u32 + 1)
}

/// The navigation state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Navigation {
  /// What input chose; `None` follows today.
  chosen: Option<View>,
  /// When input last moved it, in epoch seconds.
  last_input: Option<i64>,
}

impl Navigation {
  /// What is shown when today is `today`.
  pub fn view(&self, today: Date) -> View {
    self.chosen.unwrap_or(View::Month {
      year: today.year,
      month: today.month,
    })
  }

  /// Applies `action` at epoch second `now`; whether the view changed.
  pub fn apply(&mut self, action: Action, today: Date, now: i64) -> bool {
    let before = self.view(today);
    let after = match (action, before) {
      (Action::Today, _) => None,
      (Action::PreviousMonth, View::Month { year, month }) => {
        Some(month_view(add_months(year, month, -1)))
      }
      (Action::NextMonth, View::Month { year, month }) => {
        Some(month_view(add_months(year, month, 1)))
      }
      (Action::PreviousYear, View::Month { year, month }) => {
        Some(month_view((year - 1, month)))
      }
      (Action::NextYear, View::Month { year, month }) => {
        Some(month_view((year + 1, month)))
      }
      (Action::YearView, View::Month { year, month }) => {
        Some(View::Year { year, month })
      }
      (
        Action::PreviousMonth | Action::PreviousYear,
        View::Year { year, month },
      ) => Some(View::Year {
        year: year - 1,
        month,
      }),
      (Action::NextMonth | Action::NextYear, View::Year { year, month }) => {
        Some(View::Year {
          year: year + 1,
          month,
        })
      }
      (Action::OpenMonth(month), View::Year { year, .. })
        if (1..=12).contains(&month) =>
      {
        Some(View::Month { year, month })
      }
      (Action::Back, View::Year { year, month }) => {
        Some(View::Month { year, month })
      }
      // Esc in a month, a month click outside the year view and the
      // year view's header do nothing.
      (Action::Back | Action::OpenMonth(_) | Action::YearView, _) => {
        self.chosen
      }
    };
    // Today's month chosen is today's month followed.
    let today_month = View::Month {
      year: today.year,
      month: today.month,
    };
    self.chosen = after.filter(|view| *view != today_month);
    self.last_input = self.chosen.map(|_| now);
    self.view(today) != before
  }

  /// When the view goes back to today's month, if it shows another.
  pub fn deadline(&self) -> Option<i64> {
    self.last_input.map(|input| input + IDLE_SECONDS)
  }

  /// Goes back to today's month once the deadline passed at `now`;
  /// whether it did.
  pub fn expire(&mut self, now: i64) -> bool {
    if self.deadline().is_some_and(|deadline| now >= deadline) {
      *self = Self::default();
      return true;
    }
    false
  }
}

/// The scroll distance of one step of smooth scrolling, as a wheel
/// click's `wl_pointer.axis` value.
pub const SMOOTH_STEP: f64 = 15.0;

/// Turns one `wl_pointer.frame`'s axis events into steps: wheel clicks
/// as they are, smooth scrolling in steps of [`SMOOTH_STEP`], the rest
/// carried to the next frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wheel {
  discrete: [i32; 2],
  seen_discrete: bool,
  smooth: [f64; 2],
}

impl Wheel {
  /// `steps` wheel clicks on the vertical (`false`) or horizontal axis.
  pub fn discrete(&mut self, horizontal: bool, steps: i32) {
    self.discrete[usize::from(horizontal)] += steps;
    self.seen_discrete = true;
  }

  /// A scroll of `value` on an axis.
  pub fn smooth(&mut self, horizontal: bool, value: f64) {
    self.smooth[usize::from(horizontal)] += value;
  }

  /// The frame's (vertical, horizontal) steps.
  pub fn frame(&mut self) -> (i32, i32) {
    if self.seen_discrete {
      let steps = (self.discrete[0], self.discrete[1]);
      *self = Self::default();
      return steps;
    }
    let mut steps = [0; 2];
    for (axis, step) in steps.iter_mut().enumerate() {
      *step = (self.smooth[axis] / SMOOTH_STEP).trunc() as i32;
      self.smooth[axis] -= f64::from(*step) * SMOOTH_STEP;
    }
    (steps[0], steps[1])
  }
}

fn month_view((year, month): (i32, u32)) -> View {
  View::Month { year, month }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn today() -> Date {
    Date::new(2026, 11, 29).unwrap()
  }

  fn month(year: i32, month: u32) -> View {
    View::Month { year, month }
  }

  #[test]
  fn keys_and_the_wheel_map_to_actions() {
    assert_eq!(key_action(Key::Left, false), Some(Action::PreviousMonth));
    assert_eq!(key_action(Key::PageDown, false), Some(Action::NextMonth));
    assert_eq!(key_action(Key::Left, true), Some(Action::PreviousYear));
    assert_eq!(key_action(Key::PageDown, true), Some(Action::NextYear));
    assert_eq!(
      key_action(Key::BracketLeft, false),
      Some(Action::PreviousYear)
    );
    assert_eq!(key_action(Key::BracketRight, true), Some(Action::NextYear));
    assert_eq!(key_action(Key::Home, false), Some(Action::Today));
    assert_eq!(key_action(Key::T, true), Some(Action::Today));
    assert_eq!(key_action(Key::Escape, false), Some(Action::Back));
    assert_eq!(wheel_action(1, false), Some(Action::NextMonth));
    assert_eq!(wheel_action(-2, false), Some(Action::PreviousMonth));
    assert_eq!(wheel_action(-1, true), Some(Action::PreviousYear));
    assert_eq!(wheel_action(3, true), Some(Action::NextYear));
    assert_eq!(wheel_action(0, true), None);
  }

  #[test]
  fn months_and_years_step_across_year_ends() {
    assert_eq!(add_months(2026, 12, 1), (2027, 1));
    assert_eq!(add_months(2026, 1, -1), (2025, 12));
    assert_eq!(add_months(2026, 5, -17), (2024, 12));
    let mut nav = Navigation::default();
    assert_eq!(nav.view(today()), month(2026, 11));
    assert!(nav.apply(Action::NextMonth, today(), 100));
    assert!(nav.apply(Action::NextMonth, today(), 101));
    assert_eq!(nav.view(today()), month(2027, 1));
    assert!(nav.apply(Action::PreviousYear, today(), 102));
    assert_eq!(nav.view(today()), month(2026, 1));
    assert!(nav.apply(Action::Today, today(), 103));
    assert_eq!(nav, Navigation::default());
    // Back at today's month by steps is today's month followed.
    nav.apply(Action::NextMonth, today(), 104);
    nav.apply(Action::PreviousMonth, today(), 105);
    assert_eq!(nav, Navigation::default());
    assert!(!nav.apply(Action::Today, today(), 106));
  }

  #[test]
  fn the_year_view_opens_steps_and_goes_back() {
    let mut nav = Navigation::default();
    nav.apply(Action::NextMonth, today(), 0);
    assert!(nav.apply(Action::YearView, today(), 1));
    assert_eq!(
      nav.view(today()),
      View::Year {
        year: 2026,
        month: 12
      }
    );
    // Months and years both step years there.
    assert!(nav.apply(Action::NextMonth, today(), 2));
    assert!(nav.apply(Action::PreviousYear, today(), 3));
    assert!(nav.apply(Action::PreviousYear, today(), 4));
    assert_eq!(
      nav.view(today()),
      View::Year {
        year: 2025,
        month: 12
      }
    );
    // Esc returns to the month, in the year shown.
    assert!(nav.apply(Action::Back, today(), 5));
    assert_eq!(nav.view(today()), month(2025, 12));
    assert!(!nav.apply(Action::Back, today(), 6));
    // A month clicked opens it.
    nav.apply(Action::YearView, today(), 7);
    assert!(nav.apply(Action::OpenMonth(3), today(), 8));
    assert_eq!(nav.view(today()), month(2025, 3));
    assert!(!nav.apply(Action::OpenMonth(4), today(), 9));
    // The year view of today's year is not today's month.
    let mut nav = Navigation::default();
    assert!(nav.apply(Action::YearView, today(), 10));
    assert!(nav.deadline().is_some());
    assert!(nav.apply(Action::OpenMonth(11), today(), 11));
    assert_eq!(nav, Navigation::default());
  }

  #[test]
  fn wheel_frames_become_steps() {
    let mut wheel = Wheel::default();
    assert_eq!(wheel.frame(), (0, 0));
    // A click comes with its value; the click counts.
    wheel.smooth(false, 15.0);
    wheel.discrete(false, 1);
    assert_eq!(wheel.frame(), (1, 0));
    wheel.discrete(true, -2);
    assert_eq!(wheel.frame(), (0, -2));
    // Smooth scrolling adds up across frames.
    wheel.smooth(false, 10.0);
    assert_eq!(wheel.frame(), (0, 0));
    wheel.smooth(false, 25.0);
    assert_eq!(wheel.frame(), (2, 0));
    wheel.smooth(false, -20.0);
    assert_eq!(wheel.frame(), (-1, 0));
  }

  #[test]
  fn a_minute_without_input_returns_to_today() {
    let mut nav = Navigation::default();
    assert_eq!(nav.deadline(), None);
    assert!(!nav.expire(1_000_000));
    nav.apply(Action::NextYear, today(), 1000);
    assert_eq!(nav.deadline(), Some(1060));
    nav.apply(Action::NextMonth, today(), 1030);
    assert_eq!(nav.deadline(), Some(1090));
    assert!(!nav.expire(1089));
    assert_eq!(nav.view(today()), month(2027, 12));
    assert!(nav.expire(1090));
    assert_eq!(nav.view(today()), month(2026, 11));
    assert_eq!(nav.deadline(), None);
  }
}
