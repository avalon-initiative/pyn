use std::sync::Mutex;
use std::time::Instant;

use chrono::{DateTime, Duration, Utc};

use crate::sync::Locked;

/// `at` moved by `delta`, held at the ends of the representable range instead of overflowing.
pub fn saturating_add(at: DateTime<Utc>, delta: Duration) -> DateTime<Utc> {
    at.checked_add_signed(delta)
        .unwrap_or(if delta < Duration::zero() {
            DateTime::<Utc>::MIN_UTC
        } else {
            DateTime::<Utc>::MAX_UTC
        })
}

/// `n` days, held at `Duration::MIN` or `MAX` past the representable range.
pub fn days(n: i64) -> Duration {
    Duration::try_days(n).unwrap_or(if n < 0 { Duration::MIN } else { Duration::MAX })
}

/// Source of "now". Injected so lease expiry is testable without sleeping.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Real time from a start instant, run `speed` times faster; for exercising lease expiry in development.
#[derive(Debug)]
pub struct ScaledClock {
    start: DateTime<Utc>,
    began: Instant,
    speed: f64,
}

impl ScaledClock {
    pub fn new(speed: f64) -> Self {
        Self {
            start: Utc::now(),
            began: Instant::now(),
            speed,
        }
    }
}

impl Clock for ScaledClock {
    fn now(&self) -> DateTime<Utc> {
        let scaled = self.began.elapsed().as_secs_f64() * self.speed;
        std::time::Duration::try_from_secs_f64(scaled)
            .ok()
            .and_then(|d| Duration::from_std(d).ok())
            .and_then(|d| self.start.checked_add_signed(d))
            .unwrap_or(DateTime::<Utc>::MAX_UTC)
    }
}

/// A clock that only moves when told to.
#[derive(Debug)]
pub struct ManualClock(Mutex<DateTime<Utc>>);

impl ManualClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self(Mutex::new(start))
    }
    pub fn advance(&self, by: Duration) {
        let mut t = self.0.locked();
        *t += by;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.locked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_clock_runs_faster_than_real_time() {
        let clock = ScaledClock::new(1000.0);
        let first = clock.now();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let moved = clock.now() - first;
        assert!(moved >= Duration::seconds(50), "moved {moved}");
    }

    #[test]
    fn a_huge_speed_saturates_instead_of_panicking() {
        let clock = ScaledClock::new(f64::MAX);
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert_eq!(clock.now(), DateTime::<Utc>::MAX_UTC);
    }

    #[test]
    fn day_arithmetic_saturates_at_the_calendar_ends() {
        let now = Utc::now();
        assert_eq!(
            saturating_add(now, days(i64::MAX)),
            DateTime::<Utc>::MAX_UTC
        );
        assert_eq!(
            saturating_add(now, days(i64::MIN)),
            DateTime::<Utc>::MIN_UTC
        );
        assert_eq!(saturating_add(now, days(2)), now + Duration::days(2));
    }

    #[test]
    fn scaled_clock_never_runs_backwards() {
        let clock = ScaledClock::new(5.0);
        let a = clock.now();
        assert!(clock.now() >= a);
    }
}
