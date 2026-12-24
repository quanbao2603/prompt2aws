//! Structured CLI exit codes (`0, 1, 2, 3, 4, 130`), global CLI flags, redacted JSON error envelopes,
//! actionable recovery hints, and stdin consumption tracking (`CLI-0`, `C2-4`, `C-P1-4`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, ValueEnum};
use p2a_ai::{ai_error_codes, AiError};
use p2a_application::{redact_chat_text, ApplicationError};
use p2a_layout::LayoutError;
use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

#[derive(Debug)]
pub struct CliFailure {
    pub code: u8,
    pub error_code: String,
    pub message: String,
    pub retryable: bool,
    pub hint: Option<String>,
    pub next_command: Option<String>,
}

impl CliFailure {
    /// Exit code `1`: schema, validation, guardrail, drift, or format check failure.
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            error_code: "VALIDATION_BLOCKED".to_string(),
            message: message.into(),
            retryable: false,
            hint: None,
            next_command: None,
        }
    }

    /// Exit code `2`: usage, config, IO, DB, provider runtime error, or unsupported capability.
    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            error_code: "CLI_RUNTIME".to_string(),
            message: message.into(),
            retryable: false,
            hint: None,
            next_command: None,
        }
    }

    /// Exit code `2`: Clap or CLI argument usage failure.
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            error_code: "CLI_USAGE".to_string(),
            message: message.into(),
            retryable: false,
            hint: None,
            next_command: None,
        }
    }

    /// Exit code `3`: Edit Gate, CAS, source digest, or file conflict.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            error_code: "EDIT_GATE_CONFLICT".to_string(),
            message: message.into(),
            retryable: false,
            hint: None,
            next_command: None,
        }
    }

    /// Exit code `4`: confirmation required in non-TTY without `--yes`, user declined, or approval rejected.
    pub fn approval_required(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            error_code: "APPROVAL_REQUIRED".to_string(),
            message: message.into(),
            retryable: false,
            hint: None,
            next_command: None,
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
            hint: None,
            next_command: None,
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

    /// Attaches a redacted user-facing recovery hint (`C-P1-4`).
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        let cleaned = redact_chat_text(&hint.into());
        let trimmed = cleaned.trim();
        self.hint = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }

    /// Attaches a redacted suggested follow-up CLI command (`C-P1-4`).
    pub fn with_next_command(mut self, next_command: impl Into<String>) -> Self {
        let cleaned = redact_chat_text(&next_command.into());
        let trimmed = cleaned.trim();
        self.next_command = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }

    /// Serializes a single-line redacted JSON error envelope for `stderr` (`C2-4`, `C-P1-4`).
    pub fn to_json_envelope_line(&self) -> String {
        let redacted = redact_chat_text(&self.message);
        let mut payload = serde_json::json!({
            "schema_version": 1,
            "exit_code": self.code,
            "error_code": self.error_code,
            "message": redacted,
            "retryable": self.retryable,
        });
        if let Some(hint) = &self.hint {
            payload["hint"] = serde_json::json!(redact_chat_text(hint));
        }
        if let Some(next_cmd) = &self.next_command {
            payload["next_command"] = serde_json::json!(redact_chat_text(next_cmd));
        }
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
        let base = match err {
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
        };
        apply_default_recovery_hints(base)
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

fn apply_default_recovery_hints(mut failure: CliFailure) -> CliFailure {
    if failure.hint.is_some() || failure.next_command.is_some() {
        return failure;
    }
    let msg_lower = failure.message.to_ascii_lowercase();
    let code = failure.error_code.as_str();
    if code == "APP_EDIT_GATE_CONFLICT"
        || code == "EDIT_GATE_CONFLICT"
        || code == "DRIFT_SYNC_CONFLICT"
        || code.ends_with("_CONFLICT")
    {
        failure = failure
            .with_hint(
                "Document or revision changed; pull the latest revision or pass --expected-revision <N>",
            )
            .with_next_command("prompt2aws docs pull <id>");
    } else if msg_lower.contains("api key")
        || msg_lower.contains("credential")
        || code == "AI_PROVIDER_UNCONFIGURED"
        || code == "AI_PROVIDER_NOT_CONFIGURED"
    {
        failure = failure
            .with_hint("Configure an API key in the OS keyring or pass --profile <ID>")
            .with_next_command("prompt2aws auth set <provider>");
    } else if code == "DOC_NOT_FOUND"
        || (code == "NOT_FOUND" && msg_lower.contains("document"))
        || msg_lower.contains("workspace database not initialized")
    {
        failure = failure
            .with_hint("Initialize the workspace database by creating or pushing a document")
            .with_next_command("prompt2aws docs create --sample blank");
    } else if code == "APP_VALIDATION_BLOCKED" || code == "VALIDATION_BLOCKED" {
        failure = failure
            .with_hint("Resolve blocking schema or AWS scope validation issues first")
            .with_next_command("prompt2aws validate <file>");
    } else if failure.code == 4 {
        failure = failure.with_hint("Inspect the preview/diff and re-run with --yes to approve");
    }
    failure
}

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

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

static STDIN_CONSUMED: AtomicBool = AtomicBool::new(false);

pub fn mark_stdin_consumed() {
    STDIN_CONSUMED.store(true, Ordering::SeqCst);
}

pub fn is_stdin_consumed() -> bool {
    STDIN_CONSUMED.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use p2a_application::ApplicationError;
    use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

    use super::{CliFailure, ErrorFormatArg, GlobalCliArgs};

    #[test]
    fn cli_failure_preserves_error_code_and_retryable_across_app_and_port_errors() {
        let rate_limited = PortError::new(
            port_error_codes::RATE_LIMITED,
            PortErrorCategory::RateLimited,
            "429 sk-proj-MustBeRedacted1234567890",
            true,
        );
        let failure = CliFailure::from_application_error(&ApplicationError::Port(rate_limited));
        assert_eq!(failure.code, 2);
        assert_eq!(failure.error_code, port_error_codes::RATE_LIMITED);
        assert!(failure.retryable);
        let line = failure.to_json_envelope_line();
        assert!(!line.contains("sk-proj-MustBeRedacted"));
        let parsed: serde_json::Value = serde_json::from_str(&line).ok().unwrap_or_default();
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["exit_code"], 2);
        assert_eq!(parsed["error_code"], port_error_codes::RATE_LIMITED);
        assert_eq!(parsed["retryable"], true);

        let cas = CliFailure::from_application_error(&ApplicationError::EditGateConflict {
            expected_revision: 1,
            actual_revision: 2,
            expected_fingerprint: "sha256:a".to_string(),
            actual_fingerprint: "sha256:b".to_string(),
        });
        assert_eq!(cas.code, 3);
        assert_eq!(cas.error_code, "APP_EDIT_GATE_CONFLICT");
        assert!(!cas.retryable);
        assert!(cas.hint.is_some());
        assert_eq!(
            cas.next_command.as_deref(),
            Some("prompt2aws docs pull <id>")
        );

        let hinted = CliFailure::runtime("missing credential")
            .with_hint("Run auth set with sk-proj-SecretHintValue1234567890")
            .with_next_command("prompt2aws auth set openai");
        let hinted_line = hinted.to_json_envelope_line();
        assert!(!hinted_line.contains("SecretHintValue1234567890"));
        let hinted_parsed: serde_json::Value =
            serde_json::from_str(&hinted_line).ok().unwrap_or_default();
        assert!(hinted_parsed["hint"].is_string());
        assert_eq!(hinted_parsed["next_command"], "prompt2aws auth set openai");

        let global = GlobalCliArgs {
            error_format: ErrorFormatArg::Json,
            ..Default::default()
        };
        assert!(global.is_json_errors());
        assert!(global.suppress_stderr_text());
    }
}
