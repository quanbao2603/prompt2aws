//! Pure runtime-agnostic monotonic and wall-clock ports (`ADR-022`).
//!
//! Zero OS, Tokio, or `std::time::Instant` / `SystemTime` dependencies:
//! pure core crates read time only through [`ClockPort`], while tests and
//! pure fallbacks use [`FixedClock`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Pure outbound port for monotonic elapsed milliseconds and Unix epoch seconds (`ADR-022`).
pub trait ClockPort: Send + Sync {
    /// Returns monotonically non-decreasing milliseconds from a process- or test-local epoch.
    fn now_monotonic_ms(&self) -> u64;

    /// Returns current Unix epoch timestamp in whole seconds.
    fn now_unix_secs(&self) -> u64;
}

impl<T: ClockPort + ?Sized> ClockPort for Arc<T> {
    fn now_monotonic_ms(&self) -> u64 {
        (**self).now_monotonic_ms()
    }

    fn now_unix_secs(&self) -> u64 {
        (**self).now_unix_secs()
    }
}

/// Deterministic, thread-safe clock for tests and pure-core defaults without OS clocks.
#[derive(Debug, Default)]
pub struct FixedClock {
    monotonic_ms: AtomicU64,
    unix_secs: AtomicU64,
}

impl FixedClock {
    /// Creates a deterministic clock initialized at `(monotonic_ms, unix_secs)`.
    pub fn new(monotonic_ms: u64, unix_secs: u64) -> Self {
        Self {
            monotonic_ms: AtomicU64::new(monotonic_ms),
            unix_secs: AtomicU64::new(unix_secs),
        }
    }

    /// Creates a deterministic clock initialized at `monotonic_ms = 0` and `unix_secs`.
    pub fn at_epoch_secs(unix_secs: u64) -> Self {
        Self::new(0, unix_secs)
    }

    /// Creates a deterministic clock initialized at `(0, 0)`.
    pub fn zero() -> Self {
        Self::new(0, 0)
    }

    /// Sets the monotonic millisecond counter to `ms`.
    pub fn set_monotonic_ms(&self, ms: u64) {
        self.monotonic_ms.store(ms, Ordering::SeqCst);
    }

    /// Advances the monotonic millisecond counter by `delta_ms` (saturating on overflow)
    /// and returns the updated timestamp in milliseconds.
    pub fn advance_ms(&self, delta_ms: u64) -> u64 {
        let mut current = self.monotonic_ms.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(delta_ms);
            match self.monotonic_ms.compare_exchange(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    /// Sets the Unix epoch seconds value.
    pub fn set_unix_secs(&self, secs: u64) {
        self.unix_secs.store(secs, Ordering::SeqCst);
    }

    /// Advances the Unix epoch seconds counter by `delta_secs` (saturating on overflow)
    /// and returns the updated timestamp in seconds.
    pub fn advance_secs(&self, delta_secs: u64) -> u64 {
        let mut current = self.unix_secs.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(delta_secs);
            match self
                .unix_secs
                .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }
}

impl ClockPort for FixedClock {
    fn now_monotonic_ms(&self) -> u64 {
        self.monotonic_ms.load(Ordering::SeqCst)
    }

    fn now_unix_secs(&self) -> u64 {
        self.unix_secs.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ClockPort, FixedClock};

    #[test]
    fn fixed_clock_tracks_deterministic_monotonic_and_unix_time() {
        let clock = FixedClock::new(100, 1_700_000_000);
        let dyn_clock: Arc<dyn ClockPort> = Arc::new(clock);
        assert_eq!(dyn_clock.now_monotonic_ms(), 100);
        assert_eq!(dyn_clock.now_unix_secs(), 1_700_000_000);

        let concrete = FixedClock::at_epoch_secs(42);
        assert_eq!(concrete.now_monotonic_ms(), 0);
        assert_eq!(concrete.now_unix_secs(), 42);
        assert_eq!(concrete.advance_ms(250), 250);
        assert_eq!(concrete.now_monotonic_ms(), 250);
        assert_eq!(concrete.advance_secs(8), 50);
        concrete.set_monotonic_ms(u64::MAX - 5);
        assert_eq!(concrete.advance_ms(100), u64::MAX);
        concrete.set_unix_secs(u64::MAX - 2);
        assert_eq!(concrete.advance_secs(10), u64::MAX);

        let zero = FixedClock::zero();
        assert_eq!(zero.now_monotonic_ms(), 0);
        assert_eq!(zero.now_unix_secs(), 0);
    }
}
