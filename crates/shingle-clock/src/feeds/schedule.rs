//! When each subscription is fetched next: right away at start, every
//! refresh interval after a success, and after a failure with an
//! exponential back-off from a minute, doubling up to the longer of the
//! interval and an hour, never sooner than a server's `Retry-After`.

/// The wait after a first failure, in seconds.
pub const FIRST_RETRY: i64 = 60;
/// The shortest longest wait between failed tries, in seconds.
pub const LONGEST_RETRY: i64 = 3600;
/// The longest `Retry-After` honoured, in seconds.
pub const MAX_RETRY_AFTER: u64 = 86_400;

/// The wait after `failures` failures in a row (at least 1), with
/// `refresh` the interval in seconds.
pub fn retry_delay(
  failures: u32,
  refresh: i64,
  retry_after: Option<u64>,
) -> i64 {
  let cap = refresh.max(LONGEST_RETRY);
  let doublings = failures.saturating_sub(1).min(20);
  let backoff = (FIRST_RETRY << doublings).min(cap);
  let asked = retry_after.map_or(0, |seconds| seconds.min(MAX_RETRY_AFTER));
  backoff.max(asked as i64)
}

/// One subscription's schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
  /// When it is fetched next, in epoch seconds.
  pub next: i64,
  /// Failures since the last success.
  pub failures: u32,
}

impl Schedule {
  /// Due at once.
  pub fn now(now: i64) -> Self {
    Self {
      next: now,
      failures: 0,
    }
  }

  /// Whether it is due at `now`.
  pub fn due(&self, now: i64) -> bool {
    self.next <= now
  }

  /// After a success at `now`.
  pub fn succeeded(&mut self, now: i64, refresh: i64) {
    self.failures = 0;
    self.next = now + refresh;
  }

  /// After a failure at `now`; returns the wait until the next try.
  pub fn failed(
    &mut self,
    now: i64,
    refresh: i64,
    retry_after: Option<u64>,
  ) -> i64 {
    self.failures = self.failures.saturating_add(1);
    let delay = retry_delay(self.failures, refresh, retry_after);
    self.next = now + delay;
    delay
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failures_back_off_exponentially_to_a_cap() {
    let refresh = 15 * 60;
    let delays: Vec<i64> = (1..=9)
      .map(|failures| retry_delay(failures, refresh, None))
      .collect();
    assert_eq!(delays, [60, 120, 240, 480, 960, 1920, 3600, 3600, 3600]);
    // A daily refresh caps the back-off at a day.
    assert_eq!(retry_delay(30, 86_400, None), 86_400);
    // Retry-After lengthens a wait, up to a day, but never shortens it.
    assert_eq!(retry_delay(1, refresh, Some(600)), 600);
    assert_eq!(retry_delay(3, refresh, Some(10)), 240);
    assert_eq!(retry_delay(1, refresh, Some(10_000_000)), 86_400);
    assert_eq!(retry_delay(u32::MAX, refresh, None), 3600);
  }

  #[test]
  fn schedules_follow_success_and_failure() {
    let mut schedule = Schedule::now(1000);
    assert!(schedule.due(1000) && !schedule.due(999));
    assert_eq!(schedule.failed(1000, 900, None), 60);
    assert_eq!(schedule.failed(1060, 900, None), 120);
    assert_eq!(
      schedule,
      Schedule {
        next: 1180,
        failures: 2
      }
    );
    schedule.succeeded(1180, 900);
    assert_eq!(
      schedule,
      Schedule {
        next: 2080,
        failures: 0
      }
    );
    assert_eq!(schedule.failed(2080, 900, None), 60);
  }
}
