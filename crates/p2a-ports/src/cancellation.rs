//! Pure runtime-agnostic cancellation abstraction (`AGENTS.md` §16.0).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Pure cooperative cancellation probe implemented by callers or runtime adapters.
pub trait CancellationCheck: Send + Sync {
    /// Returns `true` once the caller has requested cancellation.
    fn is_cancelled(&self) -> bool;
}

/// Convenience cancellation probe that never cancels.
#[derive(Debug, Clone, Copy, Default)]
pub struct NeverCancelled;

impl CancellationCheck for NeverCancelled {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Thread-safe, runtime-independent cancellation flag backed by `Arc<AtomicBool>`.
#[derive(Debug, Clone, Default)]
pub struct AtomicCancelFlag {
    flag: Arc<AtomicBool>,
}

impl AtomicCancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
}

impl CancellationCheck for AtomicCancelFlag {
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}
