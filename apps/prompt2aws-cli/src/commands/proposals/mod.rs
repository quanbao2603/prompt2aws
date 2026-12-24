//! `proposals` (`list`, `show`, `approve`, `reject`) CLI subcommands (`CLI-1`, `ADR-013`).

mod apply;
mod diff;

use clap::{Args, Subcommand, ValueEnum};

use crate::commands::output::check_read_existing_db_ready;
use crate::commands::{CliFailure, GlobalCliArgs};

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
    pub(crate) fn to_kinds_filter(self) -> Option<Vec<String>> {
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
    List(ListProposalsArgs),
    Show(ShowProposalArgs),
    Approve(ApproveProposalArgs),
    Reject(RejectProposalArgs),
}

#[derive(Debug, Args)]
pub struct ListProposalsArgs {
    #[arg(long)]
    pub doc: Option<String>,
    #[arg(long, value_enum, default_value_t = ProposalKindArg::All)]
    pub kind: ProposalKindArg,
    #[arg(long)]
    pub include_decided: bool,
    #[arg(long, default_value_t = 50)]
    pub limit: usize,
    #[arg(long)]
    pub cursor: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ShowProposalArgs {
    pub proposal_id: String,
    #[arg(long)]
    pub doc: Option<String>,
    #[arg(long, default_value_t = 0)]
    pub page: usize,
    #[arg(long, value_enum, default_value_t = ProposalSectionArg::Summary)]
    pub section: ProposalSectionArg,
    #[arg(long)]
    pub cursor: Option<usize>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ApproveProposalArgs {
    pub proposal_id: String,
    #[arg(long)]
    pub doc: Option<String>,
    #[arg(long)]
    pub expected_revision: Option<u64>,
    #[arg(long)]
    pub mark_only: bool,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RejectProposalArgs {
    pub proposal_id: String,
    #[arg(long)]
    pub doc: Option<String>,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub json: bool,
}

pub fn run_proposals(cmd: ProposalsCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match cmd {
        ProposalsCommands::List(args) => diff::run_list(args, global),
        ProposalsCommands::Show(args) => diff::run_show(args, global),
        ProposalsCommands::Approve(args) => apply::run_approve(args, global),
        ProposalsCommands::Reject(args) => apply::run_reject(args, global),
    }
}
