//! Explicit network / offline capability states (`AGENTS.md` §9).

use serde::{Deserialize, Serialize};

/// Honest declaration of whether a capability runs offline or needs network access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkState {
    LocalOnly,
    OnlineRequired,
    OnlineOptional,
    PendingSync,
    FailedRetryable,
    RequiresApproval,
}
