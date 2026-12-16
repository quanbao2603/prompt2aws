//! `proposals` (`list`, `show`, `approve`, `reject`) CLI subcommands (`CLI-1`, `ADR-013`).
//!
//! Strictly thin inbound adapter delegating all 5 proposal kinds, CAS transitions,
//! human-reviewer guards, and terminal receipt queries to `AppServices`.

mod apply;
mod diff;

use clap::{Args, Subcommand, ValueEnum};

use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{CliDbState, CliWorkspaceReadAccess};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum ProposalKindArg {
    #[default]
    All,
    Patch,
    Generate,
    Restore,
    Delete,
    Drift,
}

impl ProposalKindArg {
    pub(super) fn to_kinds_filter(self) -> Option<Vec<String>> {
        match self {
            Self::All => None,
            Self::Patch => Some(vec!["mcp_proposal".to_string()]),
            Self::Generate => Some(vec!["long_spec_preview".to_string()]),
            Self::Restore => Some(vec!["mcp_restore_request".to_string()]),
            Self::Delete => Some(vec!["mcp_delete_request".to_string()]),
            Self::Drift => Some(vec!["drift_sync_proposal".to_string()]),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum ProposalSectionArg {
    #[default]
    Summary,
    Containers,
    Nodes,
    Edges,
    Annotations,
}

#[derive(Debug, Subcommand)]
pub enum ProposalsCommands {
    /// List proposals across all 5 kinds in the workspace (read-only, keyset-paged).
    List(ListProposalsArgs),
    /// Inspect a proposal (diff, restore snapshot, delete impact, drift preview, or terminal receipt).
    Show(ShowProposalArgs),
    /// Human approval (and commit by default, or --mark-only) with CAS and audit trail.
    Approve(ApproveProposalArgs),
    /// Reject a pending proposal with CAS and durable terminal receipt.
    Reject(RejectProposalArgs),
}

#[derive(Debug, Args)]
pub struct ListProposalsArgs {
    /// Filter by target document ID.
    #[arg(long)]
    pub doc: Option<String>,
    /// Filter by proposal kind.
    #[arg(long, value_enum, default_value_t = ProposalKindArg::All)]
    pub kind: ProposalKindArg,
    /// Include decided/terminal proposals and delete receipts.
    #[arg(long)]
    pub include_decided: bool,
    /// Maximum number of items per page (1..=200).
    #[arg(long, default_value_t = 50)]
    pub limit: usize,
    /// Opaque pagination cursor from a previous `list` call.
    #[arg(long)]
    pub cursor: Option<String>,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ShowProposalArgs {
    /// Proposal ID (`run_id`).
    pub proposal_id: String,
    /// Optional document ID assertion.
    #[arg(long)]
    pub doc: Option<String>,
    /// Zero-based page index when inspecting topology candidates.
    #[arg(long, default_value_t = 0)]
    pub page: usize,
    /// Topology section to inspect (`summary|containers|nodes|edges|annotations`).
    #[arg(long, value_enum, default_value_t = ProposalSectionArg::Summary)]
    pub section: ProposalSectionArg,
    /// Zero-based element pagination offset for `containers|nodes|edges|annotations`.
    #[arg(long)]
    pub cursor: Option<usize>,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ApproveProposalArgs {
    /// Proposal ID (`run_id`).
    pub proposal_id: String,
    /// Optional document ID assertion.
    #[arg(long)]
    pub doc: Option<String>,
    /// Expected live document revision assertion (stale -> exit 3).
    #[arg(long)]
    pub expected_revision: Option<u64>,
    /// Mark approved (`approved_by_human`) without committing (never prints approval token).
    #[arg(long)]
    pub mark_only: bool,
    /// Explicitly confirm approval without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RejectProposalArgs {
    /// Proposal ID (`run_id`).
    pub proposal_id: String,
    /// Optional document ID assertion.
    #[arg(long)]
    pub doc: Option<String>,
    /// Explicitly confirm rejection without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

pub(crate) fn check_read_existing_db_ready(
    runtime: &dyn CliWorkspaceReadAccess,
) -> Result<bool, CliFailure> {
    match runtime.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => Ok(true),
        CliDbState::NotInitialized => Ok(false),
        CliDbState::MigrationRequired { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} requires migration to v{expected}"
        ))),
        CliDbState::FutureMigration { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} is newer than supported v{expected}"
        ))),
    }
}

pub fn run_proposals(cmd: ProposalsCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match cmd {
        ProposalsCommands::List(args) => diff::run_list(args, global),
        ProposalsCommands::Show(args) => diff::run_show(args, global),
        ProposalsCommands::Approve(args) => apply::run_approve(args, global),
        ProposalsCommands::Reject(args) => apply::run_reject(args, global),
    }
}
