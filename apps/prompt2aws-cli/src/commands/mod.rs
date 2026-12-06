//! Modular CLI subcommand handlers (`AGENTS.md` §3.2 & §10).
//!
//! All handlers delegate business rules to `p2a_application::AppServices` constructed via
//! `crate::composition::CliRuntime` — ZERO `p2a_infrastructure` imports exist under `commands/`.

pub mod ai;
pub mod ai_commit;
pub mod ai_long_spec;
pub mod discover;
pub mod iac_sim;
pub mod icons;
pub mod import_export;
pub mod output;
pub mod render;
pub mod validate;
pub mod vision_image;
pub mod vision_score;

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct CliFailure {
    pub code: u8,
    pub message: String,
}

impl CliFailure {
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
}

impl From<String> for CliFailure {
    fn from(message: String) -> Self {
        Self::validation(message)
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
