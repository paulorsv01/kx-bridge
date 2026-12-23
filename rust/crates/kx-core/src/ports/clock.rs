//! Wall clock boundary.
//!
//! Two kinds of time, two mechanisms:
//! - **Wall time** (`occurred_at`, `created_at`, `start_requested_at`, the
//!   90 s start window across a restart) comes from [`Clock::now`], so tests
//!   can set it.
//! - **Timers** (backoff, the 15 s `connection_lost` debounce, poll ticks,
//!   idle stops) use `tokio::time`. Tests control them with
//!   `#[tokio::test(start_paused = true)]` and `tokio::time::advance`.
//!
//! A test that needs both advances the [`ManualClock`] and tokio time together.

use std::sync::Mutex;
use std::time::Duration;

use kx_types::Timestamp;

/// Source of wall-clock time. Implemented by [`SystemClock`] in production
/// and [`ManualClock`] in tests.
pub trait Clock: Send + Sync + 'static {
    /// The current UTC time, truncated to milliseconds.
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_datetime(chrono::Utc::now())
    }
}

/// A clock that only moves when told to.
#[derive(Debug)]
pub struct ManualClock {
    now: Mutex<Timestamp>,
}

impl ManualClock {
    pub fn new(start: Timestamp) -> Self {
        Self { now: Mutex::new(start) }
    }

    pub fn set(&self, now: Timestamp) {
        *self.now.lock().expect("clock lock") = now;
    }

    pub fn advance(&self, by: Duration) {
        let mut now = self.now.lock().expect("clock lock");
        *now = now.saturating_add(by);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        *self.now.lock().expect("clock lock")
    }
}
