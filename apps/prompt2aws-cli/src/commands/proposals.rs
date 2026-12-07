//! `proposals` (`list`, `show`, `approve`, `reject`) CLI subcommands (`CLI-1`, `ADR-013`).
//!
//! Strictly thin inbound adapter delegating all 5 proposal kinds, CAS transitions,
//! human-reviewer guards, and terminal receipt queries to `AppServices`.

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{
    DecideProposalCasRequest, McpProposalDecision, McpProposalDecisionOutcome,
    McpProposalPreviewBundle, ProposalInspectionSummary,
};
use p2a_ports::{ApprovalActor, ProposalQueryFilter};
use p2a_schema::ArchitecturePage;
use serde_json::Value;

use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntime, CliRuntimeOptions};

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
    fn to_kinds_filter(self) -> Option<Vec<String>> {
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
    /// Topology section to inspect (`summary|containers|nodes|edges`).
    #[arg(long, value_enum, default_value_t = ProposalSectionArg::Summary)]
    pub section: ProposalSectionArg,
    /// Zero-based element pagination offset for `containers|nodes|edges`.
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

fn generate_csprng_nonce() -> Result<String, CliFailure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| CliFailure::runtime(format!("OS CSPRNG failed generating nonce: {err}")))?;
    Ok(hex::encode(bytes))
}

fn check_read_existing_db_ready(runtime: &CliRuntime) -> Result<bool, CliFailure> {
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
        ProposalsCommands::List(args) => run_list(args, global),
        ProposalsCommands::Show(args) => run_show(args, global),
        ProposalsCommands::Approve(args) => run_approve(args, global),
        ProposalsCommands::Reject(args) => run_reject(args, global),
    }
}

fn run_list(args: ListProposalsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let now = unix_now_secs();
    let ready = check_read_existing_db_ready(&runtime)?;
    let (items, next_cursor) = if !ready {
        (Vec::new(), None)
    } else {
        let filter = ProposalQueryFilter {
            document_id: args.doc.clone(),
            kinds: args.kind.to_kinds_filter(),
            statuses: None,
            include_terminal: args.include_decided,
            include_receipts: args.include_decided,
            cursor: args.cursor.clone(),
            limit: args.limit.clamp(1, 200),
        };
        runtime
            .services
            .list_proposals_paged(&filter, now)
            .map_err(|err| CliFailure::from_application_error(&err))?
    };

    if args.json {
        let payload = serde_json::json!({
            "items": items,
            "next_cursor": next_cursor,
            "count": items.len(),
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if items.is_empty() {
        println!("No proposals found.");
    } else {
        for item in &items {
            println!(
                "{} | kind={} | status={} | doc={} | rev={} | state_rev={} | proposer={}",
                item.proposal_id,
                item.kind,
                item.status,
                item.target_document_id,
                item.base_revision,
                item.state_revision,
                item.proposer_actor.as_deref().unwrap_or("unknown"),
            );
        }
        if let Some(cur) = next_cursor {
            println!("next_cursor: {cur}");
        }
    }
    Ok(())
}

fn paginate_page_section(
    page: &ArchitecturePage,
    section: ProposalSectionArg,
    offset: usize,
) -> Value {
    const PAGE_SLICE: usize = 100;
    match section {
        ProposalSectionArg::Summary => serde_json::json!({
            "page_id": page.id,
            "page_name": page.name,
            "containers": page.topology.containers.len(),
            "nodes": page.topology.nodes.len(),
            "edges": page.topology.edges.len(),
        }),
        ProposalSectionArg::Containers => {
            let total = page.topology.containers.len();
            let slice: Vec<_> = page
                .topology
                .containers
                .iter()
                .skip(offset)
                .take(PAGE_SLICE)
                .collect();
            let next = (offset + slice.len() < total).then_some(offset + slice.len());
            serde_json::json!({ "section": "containers", "total": total, "items": slice, "next_cursor": next })
        }
        ProposalSectionArg::Nodes => {
            let total = page.topology.nodes.len();
            let slice: Vec<_> = page
                .topology
                .nodes
                .iter()
                .skip(offset)
                .take(PAGE_SLICE)
                .collect();
            let next = (offset + slice.len() < total).then_some(offset + slice.len());
            serde_json::json!({ "section": "nodes", "total": total, "items": slice, "next_cursor": next })
        }
        ProposalSectionArg::Edges => {
            let total = page.topology.edges.len();
            let slice: Vec<_> = page
                .topology
                .edges
                .iter()
                .skip(offset)
                .take(PAGE_SLICE)
                .collect();
            let next = (offset + slice.len() < total).then_some(offset + slice.len());
            serde_json::json!({ "section": "edges", "total": total, "items": slice, "next_cursor": next })
        }
    }
}

fn build_show_json(
    summary: &ProposalInspectionSummary,
    preview: Option<&McpProposalPreviewBundle>,
    args: &ShowProposalArgs,
) -> Value {
    let mut out = serde_json::json!({
        "summary": summary,
    });
    if let Some(p) = preview {
        out["preview_kind"] = serde_json::json!(p.preview_kind);
        out["diff"] = p.diff.clone();
        out["restore_info"] = serde_json::json!(p.restore_info);
        out["delete_impact"] = serde_json::json!(p.delete_impact);
        out["drift_info"] = serde_json::json!(p.drift_info);
        out["validation_errors"] = serde_json::json!(p.validation.errors().count());
        out["validation_warnings"] = serde_json::json!(p.validation.warnings().count());
        if let Some(doc) = &p.proposed_document {
            let page_count = doc.pages.len();
            let page_view = doc
                .pages
                .get(args.page)
                .map(|pg| paginate_page_section(pg, args.section, args.cursor.unwrap_or(0)));
            out["proposed_document_meta"] = serde_json::json!({
                "id": doc.meta.id,
                "title": doc.meta.title,
                "page_count": page_count,
                "page_index": args.page,
                "section_view": page_view,
            });
        }
    }
    out
}

fn run_show(args: ShowProposalArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let ready = check_read_existing_db_ready(&runtime)?;
    if !ready {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = runtime
        .services
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let preview = runtime
        .services
        .preview_mcp_proposal_workspace(args.doc.as_deref(), &args.proposal_id, now)
        .ok();

    if args.json {
        let payload = build_show_json(&summary, preview.as_ref(), &args);
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
        return Ok(());
    }

    println!("Proposal:  {}", summary.proposal_id);
    println!(
        "Kind:      {} ({})",
        summary.kind,
        summary.proposal_subtype.as_deref().unwrap_or("-")
    );
    println!(
        "Status:    {} (persisted={}, state_rev={})",
        summary.status, summary.persisted_status, summary.state_revision
    );
    println!(
        "Target:    {} (base_rev={}, pre_doc={})",
        summary.target_document_id, summary.base_revision, summary.is_pre_document_draft
    );
    println!(
        "Proposer:  {}",
        summary.proposer_actor.as_deref().unwrap_or("unknown")
    );
    if let Some(exp) = summary.expires_at_epoch_secs {
        println!("Expires:   {exp}");
    }
    if let Some(msg) = &summary.summary_redacted {
        println!("Summary:   {msg}");
    }
    if let Some(p) = &preview {
        if let Some(del) = &p.delete_impact {
            println!(
                "DeleteImpact: doc='{}' pages={} containers={} nodes={} edges={}",
                del.document_title,
                del.page_count,
                del.container_count,
                del.node_count,
                del.edge_count
            );
        }
        if let Some(rst) = &p.restore_info {
            println!(
                "RestoreInfo: version={} target_rev={} live_rev={}",
                rst.version_id, rst.target_version_revision, rst.live_revision
            );
        }
        if let Some(dr) = &p.drift_info {
            println!(
                "DriftInfo: direction={} source={} ({}) -> target={}",
                dr.direction, dr.source_rel_path, dr.source_kind, dr.target_rel_path
            );
        }
    }
    Ok(())
}

fn confirm_proposal_prompt(
    summary: &ProposalInspectionSummary,
    action: &str,
    yes: bool,
) -> Result<(), CliFailure> {
    eprintln!(
        "Proposal '{}' | kind={} | target={} (rev {}) | proposer={} | expires={}",
        summary.proposal_id,
        summary.kind,
        summary.target_document_id,
        summary.base_revision,
        summary.proposer_actor.as_deref().unwrap_or("unknown"),
        summary
            .expires_at_epoch_secs
            .map_or_else(|| "none".to_string(), |v| v.to_string())
    );
    if summary.kind == "mcp_delete_request" {
        eprintln!("WARNING: destructive document deletion!");
    }
    confirm_or_require_yes(
        yes,
        &format!("{action} proposal '{}'?", summary.proposal_id),
    )
}

fn run_approve(args: ApproveProposalArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_read_existing_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = ro
        .services
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let verb = if args.mark_only {
        "Mark approved"
    } else {
        "Approve and commit"
    };
    confirm_proposal_prompt(&summary, verb, args.yes)?;

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let nonce = generate_csprng_nonce()?;
    let decision = if args.mark_only {
        McpProposalDecision::MarkApproved { nonce }
    } else {
        McpProposalDecision::ApproveAndCommit {
            approval_token: None,
            fallback_nonce: Some(nonce),
        }
    };

    let outcome = runtime
        .services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: args.proposal_id.clone(),
            document_id: args.doc.clone(),
            decision,
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: args.expected_revision,
            expected_state_revision: Some(summary.state_revision),
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let view = match &outcome {
        McpProposalDecisionOutcome::MarkedApproved { proposal_id, .. } => serde_json::json!({
            "outcome": "approved_by_human",
            "proposal_id": proposal_id,
            "status": "approved_by_human",
        }),
        McpProposalDecisionOutcome::Committed(c) => serde_json::json!({
            "outcome": "committed",
            "proposal_id": c.proposal_id,
            "document_id": c.summary.id,
            "document_revision": c.summary.document_revision,
            "version_id": c.version.version_id,
        }),
        McpProposalDecisionOutcome::Applied(a) => serde_json::json!({
            "outcome": "applied",
            "proposal_id": a.proposal_id,
            "kind": a.kind,
            "status": a.status,
            "document_id": a.document_id,
            "document_revision": a.document_revision,
            "written_rel_paths": a.written_rel_paths,
            "summary": a.summary,
        }),
        McpProposalDecisionOutcome::Rejected { proposal_id } => serde_json::json!({
            "outcome": "rejected",
            "proposal_id": proposal_id,
        }),
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&view)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Proposal '{}' -> {}",
            args.proposal_id,
            view["outcome"].as_str().unwrap_or("done")
        );
    }
    Ok(())
}

fn run_reject(args: RejectProposalArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_read_existing_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = ro
        .services
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    confirm_proposal_prompt(&summary, "Reject", args.yes)?;

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let outcome = runtime
        .services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: args.proposal_id.clone(),
            document_id: args.doc,
            decision: McpProposalDecision::Reject,
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: None,
            expected_state_revision: Some(summary.state_revision),
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&outcome)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!("Proposal '{}' rejected.", args.proposal_id);
    }
    Ok(())
}
