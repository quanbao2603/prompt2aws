//! Modular CLI subcommand handlers (`AGENTS.md` §3.2 & §10).
//!
//! All handlers delegate business rules to `p2a_application::AppServices` through
//! `crate::composition::{ComputeCliRuntime, ReadOnlyCliRuntime, WritableCliRuntime}` —
//! ZERO `p2a_infrastructure` imports exist under `commands/`.

pub mod ai;
pub mod ai_commit;
pub mod ai_long_spec;
pub mod ask;
pub mod ci_check;
pub mod cli_config;
mod cli_error;
pub mod completions;
pub mod discover;
pub mod distill;
pub mod docs;
pub mod docs_history;
mod docs_mutations;
pub mod docs_pages;
mod docs_show;
pub mod doctor;
mod doctor_fix;
mod eca_autofix;
pub mod eca_batch;
pub mod eca_iac;
mod eca_iac_list;
pub mod eca_review;
pub mod eca_sync;
mod eca_sync_apply;
pub mod format_utils;
pub mod handoff;
pub mod iac_sim;
mod iac_sim_tables;
pub mod icons;
pub mod icons_status;
pub mod import_export;
pub mod init;
pub mod input;
pub mod input_fs_guard;
pub mod mcp_config;
mod mcp_config_clients;
mod mcp_config_verify;
pub mod models;
pub(crate) mod models_global;
mod models_update;
pub mod multicall;
pub mod output;
pub mod output_prompt;
pub mod patch;
pub mod policy;
pub mod policy_budget;
pub mod policy_eval;
pub mod progress;
pub mod proposals;
pub mod render;
pub mod setup;
pub mod validate;
pub mod validate_batch;
pub mod vision_image;
pub mod vision_score;
pub mod waivers;
pub mod watch;
mod watch_dir;
mod watch_doc;
pub mod zip_bundle;

#[cfg(test)]
#[path = "ai_controls_test.rs"]
mod ai_controls_test;
#[cfg(test)]
#[path = "mod_error_test.rs"]
mod error_tests;

pub use cli_error::CliFailure;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, ValueEnum};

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
