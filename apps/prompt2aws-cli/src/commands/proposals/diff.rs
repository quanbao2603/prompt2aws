//! Read-only proposal listing and diff/preview inspection (`proposals list`, `proposals show`).

use p2a_application::{McpProposalPreviewBundle, ProposalInspectionSummary};
use p2a_ports::ProposalQueryFilter;
use p2a_schema::ArchitecturePage;
use serde_json::Value;

use super::{
    check_read_existing_db_ready, ListProposalsArgs, ProposalSectionArg, ShowProposalArgs,
};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

pub(super) fn run_list(args: ListProposalsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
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

pub(super) fn run_show(args: ShowProposalArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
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
