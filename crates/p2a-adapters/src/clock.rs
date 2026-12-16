//! OS-backed [`ClockPort`] adapter (`ADR-022`).

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::ClockPort;

/// Production clock adapter backed by `std::time::Instant` and `std::time::SystemTime`.
#[derive(Debug, Clone)]
pub struct OsClock {
    started_at: Instant,
}

impl Default for OsClock {
    fn default() -> Self {
        Self::new()
    }
}

impl OsClock {
    /// Captures the current monotonic anchor instant.
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
        }
    }
}

impl ClockPort for OsClock {
    fn now_monotonic_ms(&self) -> u64 {
        u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_unix_secs(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2a_ports::ClockPort;

    use super::OsClock;

    #[test]
    fn os_clock_is_monotonic_and_returns_epoch_secs() {
        let clock: Arc<dyn ClockPort> = Arc::new(OsClock::new());
        let t0 = clock.now_monotonic_ms();
        let t1 = clock.now_monotonic_ms();
        assert!(t1 >= t0);
        assert!(clock.now_unix_secs() > 1_600_000_000);
    }
}
