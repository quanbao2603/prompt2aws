//! Modular CLI subcommand handlers (`AGENTS.md` §3.2 & §10).
//!
//! All handlers delegate business rules to `p2a_application::AppServices` constructed via
//! `crate::composition::CliRuntime` — ZERO `p2a_infrastructure` imports exist under `commands/`.

pub mod ai;
pub mod ai_commit;
pub mod ai_long_spec;
pub mod ask;
pub mod discover;
pub mod docs;
pub mod docs_history;
mod docs_mutations;
pub mod docs_pages;
pub mod doctor;
pub mod eca_iac;
pub mod eca_review;
pub mod eca_sync;
mod eca_sync_apply;
pub mod iac_sim;
pub mod icons;
pub mod import_export;
pub mod init;
pub mod input;
pub mod mcp_config;
pub mod models;
pub mod output;
pub mod progress;
pub mod proposals;
pub mod render;
pub mod validate;
pub mod vision_image;
pub mod vision_score;
pub mod zip_bundle;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use p2a_ai::{ai_error_codes, AiError};
use p2a_application::ApplicationError;
use p2a_layout::LayoutError;
use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

/// Global CLI flags accepted before or after any subcommand (`CLI-0`).
#[derive(Debug, Clone, Default, Args)]
pub struct GlobalCliArgs {
    /// Workspace directory (overrides P2A_WORKSPACE_DIR).
    #[arg(long, global = true, value_name = "DIR")]
    pub workspace: Option<PathBuf>,
    /// SQLite database path (overrides P2A_DB_PATH).
    #[arg(long, global = true, value_name = "PATH")]
    pub db: Option<PathBuf>,
    /// Explicit catalog directory containing catalog.generated.json + assets (overrides P2A_CATALOG_DIR).
    #[arg(long, global = true, value_name = "DIR")]
    pub catalog: Option<PathBuf>,
    /// Suppress non-essential progress and informational diagnostics on stderr.
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,
}

#[derive(Debug)]
pub struct CliFailure {
    pub code: u8,
    pub message: String,
}

impl CliFailure {
    /// Exit code `1`: schema, validation, guardrail, drift, or format check failure.
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }

    /// Exit code `2`: usage, config, IO, DB, provider runtime error, or unsupported capability.
    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    /// Exit code `3`: Edit Gate, CAS, source digest, or file conflict.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }

    /// Exit code `4`: confirmation required in non-TTY without `--yes`, user declined, or approval rejected.
    pub fn approval_required(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            message: message.into(),
        }
    }

    /// Exit code `130`: operation cancelled (Ctrl+C) or deadline exceeded prior to commit.
    pub fn cancelled(message: impl Into<String>) -> Self {
        Self {
            code: 130,
            message: message.into(),
        }
    }

    /// Typed mapping from `ApplicationError` to standardized CLI exit codes (`0, 1, 2, 3, 4, 130`).
    pub fn from_application_error(err: &ApplicationError) -> Self {
        let formatted = format!("[{}] {err}", err.error_code());
        match err {
            ApplicationError::ValidationBlocked { .. } | ApplicationError::Schema(_) => {
                Self::validation(formatted)
            }
            ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => {
                Self::conflict(formatted)
            }
            ApplicationError::ApprovalRejected { .. } => Self::approval_required(formatted),
            ApplicationError::Ai(ai_err) => Self::from_ai_error(ai_err),
            ApplicationError::Port(port_err) => Self::from_port_error(port_err),
            ApplicationError::Layout(LayoutError::Cancelled) => {
                Self::cancelled(format!("[{}] CANCELLED: {err}", err.error_code()))
            }
            ApplicationError::Layout(LayoutError::InvalidTopology { .. }) => {
                Self::validation(formatted)
            }
            ApplicationError::Iac(_)
                if matches!(
                    err.error_code(),
                    "IAC_VALIDATION_BLOCKED" | "IAC_PARSE_ERROR"
                ) =>
            {
                Self::validation(formatted)
            }
            ApplicationError::Drift(_) if err.error_code() == "DRIFT_PARSE_ERROR" => {
                Self::validation(formatted)
            }
            ApplicationError::Drift(_) if err.error_code() == "DRIFT_SYNC_CONFLICT" => {
                Self::conflict(formatted)
            }
            ApplicationError::PageNotFound { .. }
            | ApplicationError::InvalidInput { .. }
            | ApplicationError::NotFound { .. }
            | ApplicationError::Layout(_)
            | ApplicationError::Export(_)
            | ApplicationError::Iac(_)
            | ApplicationError::Simulation(_)
            | ApplicationError::Drift(_)
            | ApplicationError::WellArchitected(_)
            | ApplicationError::Security(_)
            | ApplicationError::Catalog(_) => Self::runtime(formatted),
        }
    }

    fn from_ai_error(err: &AiError) -> Self {
        match err {
            AiError::Cancelled => {
                Self::cancelled(format!("[{}] CANCELLED: {err}", ai_error_codes::CANCELLED))
            }
            AiError::WireContract { code, .. }
            | AiError::InvalidInput { code, .. }
            | AiError::Provider { code, .. }
                if *code == ai_error_codes::DEADLINE_EXCEEDED =>
            {
                Self::cancelled(format!("[{code}] DEADLINE_EXCEEDED: {err}"))
            }
            AiError::WireContract { code, .. }
            | AiError::InvalidInput { code, .. }
            | AiError::Provider { code, .. }
                if *code == ai_error_codes::CANCELLED =>
            {
                Self::cancelled(format!("[{code}] CANCELLED: {err}"))
            }
            AiError::Provider { source, .. } => Self::from_port_error(source),
            AiError::WireContract { code, .. } | AiError::InvalidInput { code, .. } => {
                if *code == ai_error_codes::SCHEMA_ERROR {
                    Self::validation(format!("[{code}] {err}"))
                } else {
                    Self::runtime(format!("[{code}] {err}"))
                }
            }
        }
    }

    fn from_port_error(err: &PortError) -> Self {
        if err.code == port_error_codes::CANCELLED || err.category == PortErrorCategory::Cancelled {
            return Self::cancelled(format!("[{}] CANCELLED: {err}", err.code));
        }
        match err.category {
            PortErrorCategory::Conflict => Self::conflict(format!("[{}] {err}", err.code)),
            PortErrorCategory::PolicyDenied => {
                Self::approval_required(format!("[{}] {err}", err.code))
            }
            _ => Self::runtime(format!("[{}] {err}", err.code)),
        }
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
