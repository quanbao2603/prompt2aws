//! Modular CLI subcommand handlers (`AGENTS.md` §3.2 & §10).
//!
//! All handlers delegate business rules to `p2a_application::AppServices` constructed via
//! `crate::composition::CliRuntime` — ZERO `p2a_infrastructure` imports exist under `commands/`.

pub mod ai;
pub mod ai_commit;
pub mod ai_long_spec;
pub mod ask;
pub mod completions;
pub mod discover;
pub mod distill;
pub mod docs;
pub mod docs_history;
mod docs_mutations;
pub mod docs_pages;
pub mod doctor;
mod eca_autofix;
pub mod eca_batch;
pub mod eca_iac;
mod eca_pr_comment;
pub mod eca_review;
mod eca_sarif;
pub mod eca_sync;
mod eca_sync_apply;
pub mod handoff;
pub mod iac_sim;
pub mod icons;
mod icons_status;
pub mod import_export;
pub mod init;
pub mod input;
mod input_fs_guard;
pub mod mcp_config;
mod mcp_config_verify;
pub mod models;
mod models_update;
pub mod output;
pub mod policy;
mod policy_eval;
pub mod progress;
pub mod proposals;
pub mod render;
pub mod validate;
mod validate_batch;
pub mod vision_image;
pub mod vision_score;
pub mod waivers;
pub mod watch;
pub mod zip_bundle;

#[cfg(test)]
#[path = "ai_controls_test.rs"]
mod ai_controls_test;
#[cfg(test)]
#[path = "mod_error_test.rs"]
mod error_tests;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, ValueEnum};
use p2a_ai::{ai_error_codes, AiError};
use p2a_application::{redact_chat_text, ApplicationError};
use p2a_layout::LayoutError;
use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

/// Format used when rendering CLI failures to `stderr` (`C2-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ErrorFormatArg {
    #[default]
    Text,
    Json,
}

/// Global CLI flags accepted before or after any subcommand (`CLI-0`, `C2-4`).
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
    /// Error output format on stderr (`text` or single JSON envelope `json`).
    #[arg(long, global = true, value_enum, default_value_t = ErrorFormatArg::Text)]
    pub error_format: ErrorFormatArg,
}

impl GlobalCliArgs {
    /// Returns `true` when `--error-format json` is active.
    pub fn is_json_errors(&self) -> bool {
        self.error_format == ErrorFormatArg::Json
    }

    /// Returns `true` when unstructured human text on `stderr` must be suppressed.
    pub fn suppress_stderr_text(&self) -> bool {
        self.quiet || self.is_json_errors()
    }
}

#[derive(Debug)]
pub struct CliFailure {
    pub code: u8,
    pub error_code: String,
    pub message: String,
    pub retryable: bool,
}

impl CliFailure {
    /// Exit code `1`: schema, validation, guardrail, drift, or format check failure.
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            error_code: "VALIDATION_BLOCKED".to_string(),
            message: message.into(),
            retryable: false,
        }
    }

    /// Exit code `2`: usage, config, IO, DB, provider runtime error, or unsupported capability.
    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            error_code: "CLI_RUNTIME".to_string(),
            message: message.into(),
            retryable: false,
        }
    }

    /// Exit code `2`: Clap or CLI argument usage failure.
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            error_code: "CLI_USAGE".to_string(),
            message: message.into(),
            retryable: false,
        }
    }

    /// Exit code `3`: Edit Gate, CAS, source digest, or file conflict.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            error_code: "EDIT_GATE_CONFLICT".to_string(),
            message: message.into(),
            retryable: false,
        }
    }

    /// Exit code `4`: confirmation required in non-TTY without `--yes`, user declined, or approval rejected.
    pub fn approval_required(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            error_code: "APPROVAL_REQUIRED".to_string(),
            message: message.into(),
            retryable: false,
        }
    }

    /// Exit code `130`: operation cancelled (Ctrl+C) or deadline exceeded prior to commit.
    pub fn cancelled(message: impl Into<String>) -> Self {
        let msg = message.into();
        let error_code = if msg.contains("DEADLINE_EXCEEDED") {
            "DEADLINE_EXCEEDED"
        } else {
            "CANCELLED"
        };
        Self {
            code: 130,
            error_code: error_code.to_string(),
            message: msg,
            retryable: false,
        }
    }

    /// Overrides the machine-readable error code while preserving exit code and message.
    pub fn with_error_code(mut self, error_code: impl Into<String>) -> Self {
        self.error_code = error_code.into();
        self
    }

    /// Overrides retryability while preserving exit code and message.
    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    /// Serializes a single-line redacted JSON error envelope for `stderr` (`C2-4`).
    pub fn to_json_envelope_line(&self) -> String {
        let redacted = redact_chat_text(&self.message);
        let payload = serde_json::json!({
            "schema_version": 1,
            "exit_code": self.code,
            "error_code": self.error_code,
            "message": redacted,
            "retryable": self.retryable,
        });
        serde_json::to_string(&payload).unwrap_or_else(|_| {
            format!(
                "{{\"schema_version\":1,\"exit_code\":{},\"error_code\":\"CLI_RUNTIME\",\"message\":\"error serialization failed\",\"retryable\":false}}",
                self.code
            )
        })
    }

    /// Typed mapping from `ApplicationError` to standardized CLI exit codes (`0, 1, 2, 3, 4, 130`).
    pub fn from_application_error(err: &ApplicationError) -> Self {
        let code_str = err.error_code();
        let retryable = err.is_retryable();
        let formatted = format!("[{code_str}] {err}");
        match err {
            ApplicationError::ValidationBlocked { .. } | ApplicationError::Schema(_) => {
                Self::validation(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => {
                Self::conflict(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::ApprovalRejected { .. } => Self::approval_required(formatted)
                .with_error_code(code_str)
                .with_retryable(retryable),
            ApplicationError::Ai(ai_err) => Self::from_ai_error(ai_err),
            ApplicationError::Port(port_err) => Self::from_port_error(port_err),
            ApplicationError::Layout(LayoutError::Cancelled) => {
                Self::cancelled(format!("[{code_str}] CANCELLED: {err}"))
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::Layout(LayoutError::InvalidTopology { .. }) => {
                Self::validation(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::Iac(_)
                if matches!(code_str, "IAC_VALIDATION_BLOCKED" | "IAC_PARSE_ERROR") =>
            {
                Self::validation(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::Drift(_) if code_str == "DRIFT_PARSE_ERROR" => {
                Self::validation(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
            }
            ApplicationError::Drift(_) if code_str == "DRIFT_SYNC_CONFLICT" => {
                Self::conflict(formatted)
                    .with_error_code(code_str)
                    .with_retryable(retryable)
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
            | ApplicationError::Catalog(_) => Self::runtime(formatted)
                .with_error_code(code_str)
                .with_retryable(retryable),
        }
    }

    fn from_ai_error(err: &AiError) -> Self {
        let retryable = err.is_retryable();
        match err {
            AiError::Cancelled => {
                Self::cancelled(format!("[{}] CANCELLED: {err}", ai_error_codes::CANCELLED))
                    .with_error_code(ai_error_codes::CANCELLED)
                    .with_retryable(retryable)
            }
            AiError::WireContract { code, .. }
            | AiError::InvalidInput { code, .. }
            | AiError::Provider { code, .. }
                if *code == ai_error_codes::DEADLINE_EXCEEDED =>
            {
                Self::cancelled(format!("[{code}] DEADLINE_EXCEEDED: {err}"))
                    .with_error_code(*code)
                    .with_retryable(retryable)
            }
            AiError::WireContract { code, .. }
            | AiError::InvalidInput { code, .. }
            | AiError::Provider { code, .. }
                if *code == ai_error_codes::CANCELLED =>
            {
                Self::cancelled(format!("[{code}] CANCELLED: {err}"))
                    .with_error_code(*code)
                    .with_retryable(retryable)
            }
            AiError::Provider { source, .. } => Self::from_port_error(source),
            AiError::WireContract { code, .. } | AiError::InvalidInput { code, .. } => {
                if *code == ai_error_codes::SCHEMA_ERROR {
                    Self::validation(format!("[{code}] {err}"))
                        .with_error_code(*code)
                        .with_retryable(retryable)
                } else {
                    Self::runtime(format!("[{code}] {err}"))
                        .with_error_code(*code)
                        .with_retryable(retryable)
                }
            }
        }
    }

    fn from_port_error(err: &PortError) -> Self {
        if err.code == port_error_codes::CANCELLED || err.category == PortErrorCategory::Cancelled {
            return Self::cancelled(format!("[{}] CANCELLED: {err}", err.code))
                .with_error_code(err.code)
                .with_retryable(err.retryable);
        }
        match err.category {
            PortErrorCategory::Conflict => Self::conflict(format!("[{}] {err}", err.code))
                .with_error_code(err.code)
                .with_retryable(err.retryable),
            PortErrorCategory::PolicyDenied => {
                Self::approval_required(format!("[{}] {err}", err.code))
                    .with_error_code(err.code)
                    .with_retryable(err.retryable)
            }
            _ => Self::runtime(format!("[{}] {err}", err.code))
                .with_error_code(err.code)
                .with_retryable(err.retryable),
        }
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
