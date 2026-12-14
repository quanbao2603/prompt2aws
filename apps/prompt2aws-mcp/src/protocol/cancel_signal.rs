//! Event-driven cancellation wrapper combining `p2a_ports::AtomicCancelFlag` with `tokio::sync::Notify` (`M-P1-4`).
//!
//! Keeps `p2a-ports` 100% Tokio-free (Gate 1) while eliminating all 15-50ms busy-sleep polling loops
//! inside `apps/prompt2aws-mcp`.

use std::sync::Arc;

use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use tokio::sync::Notify;

#[derive(Debug, Clone)]
pub(crate) struct McpCancelSignal {
    flag: Arc<AtomicCancelFlag>,
    notify: Arc<Notify>,
}

impl McpCancelSignal {
    pub(crate) fn new() -> Self {
        Self {
            flag: Arc::new(AtomicCancelFlag::new()),
            notify: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn from_flag(flag: Arc<AtomicCancelFlag>) -> Self {
        Self {
            flag,
            notify: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn cancel(&self) {
        self.flag.cancel();
        self.notify.notify_waiters();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.is_cancelled()
    }

    pub(crate) fn flag_arc(&self) -> Arc<AtomicCancelFlag> {
        Arc::clone(&self.flag)
    }

    pub(crate) fn as_check(&self) -> &dyn CancellationCheck {
        self.flag.as_ref()
    }

    pub(crate) async fn notified(&self) {
        loop {
            let fut = self.notify.notified();
            if self.flag.is_cancelled() {
                return;
            }
            fut.await;
            if self.flag.is_cancelled() {
                return;
            }
        }
    }
}

impl Default for McpCancelSignal {
    fn default() -> Self {
        Self::new()
    }
}
