//! O(1) workspace change watermark watch & debounce coordinator (`S2-7`).
//!
//! Replaces direct polling loops over repository tables in `prompt2aws-cli` with pure
//! application watermark state transitions backed by `WorkspaceWatermarkPort`.

use std::sync::Arc;

use p2a_ports::WorkspaceWatermarkPort;

use crate::ApplicationError;

/// Debounced watch loop state tracking the last observed workspace `(external_data_version, local_write_epoch)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceWatchPollState {
    pub last_watermark: Option<(u64, u64)>,
    pub pending_change_since_epoch_secs: Option<u64>,
}

/// Outcome of a single debounced watermark step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceWatchPollOutcome {
    Initialized { watermark: (u64, u64) },
    Unchanged { watermark: (u64, u64) },
    Debouncing { watermark: (u64, u64) },
    Changed { watermark: (u64, u64) },
}

/// Pure application service driving O(1) watermark checks for workspace document changes.
#[derive(Clone)]
pub struct WorkspaceChangeWatchService {
    watermark_port: Arc<dyn WorkspaceWatermarkPort>,
}

impl std::fmt::Debug for WorkspaceChangeWatchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceChangeWatchService").finish()
    }
}

impl WorkspaceChangeWatchService {
    pub fn new(watermark_port: Arc<dyn WorkspaceWatermarkPort>) -> Self {
        Self { watermark_port }
    }

    /// Reads the current O(1) SQLite/workspace change watermark `(external_data_version, local_write_epoch)`.
    pub fn current_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        self.watermark_port
            .workspace_change_watermark()
            .map_err(ApplicationError::Port)
    }

    /// Executes one debounced watch step without sleeping or spawning threads inside `p2a-application`.
    pub fn step_watch(
        &self,
        state: &mut WorkspaceWatchPollState,
        now_epoch_secs: u64,
        debounce_secs: u64,
    ) -> Result<WorkspaceWatchPollOutcome, ApplicationError> {
        let current = self.current_watermark()?;
        let Some(prev) = state.last_watermark else {
            state.last_watermark = Some(current);
            return Ok(WorkspaceWatchPollOutcome::Initialized { watermark: current });
        };

        if current != prev {
            state.last_watermark = Some(current);
            if debounce_secs == 0 {
                state.pending_change_since_epoch_secs = None;
                return Ok(WorkspaceWatchPollOutcome::Changed { watermark: current });
            }
            state.pending_change_since_epoch_secs = Some(now_epoch_secs);
            return Ok(WorkspaceWatchPollOutcome::Debouncing { watermark: current });
        }

        if let Some(since) = state.pending_change_since_epoch_secs {
            if now_epoch_secs.saturating_sub(since) >= debounce_secs {
                state.pending_change_since_epoch_secs = None;
                return Ok(WorkspaceWatchPollOutcome::Changed { watermark: current });
            }
            return Ok(WorkspaceWatchPollOutcome::Debouncing { watermark: current });
        }

        Ok(WorkspaceWatchPollOutcome::Unchanged { watermark: current })
    }
}
