//! Read-only proposal listing and diff/preview inspection (`proposals list`, `proposals show`).

use p2a_application::{McpProposalPreviewBundle, ProposalInspectionSummary};
use p2a_ports::ProposalQueryFilter;
use p2a_schema::ArchitecturePage;
use serde_json::Value;

use super::{
    check_read_existing_db_ready, ListProposalsArgs, ProposalSectionArg, ShowProposalArgs,
};
use crate::commands::docs::{
    build_handoff_cli_argv, build_proposal_handoff_json, inspect_runtime_descriptor,
};
use crate::commands::formatting::{
    format_utc_iso_and_ttl, json_array_to_strings, print_proposal_diff_text,
    print_proposal_page_section_text, shell_quote_argv,
};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliWorkspaceReadAccess as _};

pub(crate) fn run_list(args: ListProposalsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_read_only_runtime(global)?;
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
            .workspace_read_services()
            .list_proposals_paged(&filter, now)
            .map_err(|err| CliFailure::from_application_error(&err))?
    };

    let descriptor_state = inspect_runtime_descriptor(&runtime);
    let mut handoff =
        build_proposal_handoff_json(&descriptor_state, args.doc.as_deref(), None, global);
    let item_handoffs: Vec<Value> = items
        .iter()
        .map(|item| {
            let mut entry = build_proposal_handoff_json(
                &descriptor_state,
                Some(item.target_document_id.as_str()),
                Some(item.proposal_id.as_str()),
                global,
            );
            if let Some(obj) = entry.as_object_mut() {
                obj.insert(
                    "proposal_id".to_string(),
                    serde_json::json!(item.proposal_id),
                );
                obj.insert(
                    "target_document_id".to_string(),
                    serde_json::json!(item.target_document_id),
                );
            }
            entry
        })
        .collect();
    if let Some(obj) = handoff.as_object_mut() {
        obj.insert("items".to_string(), serde_json::json!(item_handoffs));
    }

    if args.json {
        let payload = serde_json::json!({
            "items": items,
            "next_cursor": next_cursor,
            "count": items.len(),
            "handoff": handoff,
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
        if let Some(url) = handoff["web_canvas_url"].as_str() {
            println!(
                "WebCanvas: {url} ({})",
                handoff["liveness_status"]
                    .as_str()
                    .unwrap_or("liveness_unverified")
            );
        } else {
            println!(
                "WebCanvas: unavailable (status={}, {})",
                handoff["server_status"].as_str().unwrap_or("unknown"),
                handoff["liveness_status"]
                    .as_str()
                    .unwrap_or("liveness_unverified")
            );
        }
        if let Some(cur) = next_cursor {
            println!("next_cursor: {cur}");
        }
    }
    Ok(())
}

fn paginate_slice_with<T>(
    section: &str,
    items: &[T],
    offset: usize,
    page_slice: usize,
    to_json: fn(&T) -> Value,
) -> Value {
    let total = items.len();
    let slice: Vec<Value> = items
        .iter()
        .skip(offset)
        .take(page_slice)
        .map(to_json)
        .collect();
    let next = (offset + slice.len() < total).then_some(offset + slice.len());
    serde_json::json!({
        "section": section,
        "total": total,
        "items": slice,
        "next_cursor": next
    })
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
            "annotations": page.topology.annotations.len(),
        }),
        ProposalSectionArg::Containers => paginate_slice_with(
            "containers",
            &page.topology.containers,
            offset,
            PAGE_SLICE,
            |item| serde_json::json!(item),
        ),
        ProposalSectionArg::Nodes => {
            paginate_slice_with("nodes", &page.topology.nodes, offset, PAGE_SLICE, |item| {
                serde_json::json!(item)
            })
        }
        ProposalSectionArg::Edges => {
            paginate_slice_with("edges", &page.topology.edges, offset, PAGE_SLICE, |item| {
                serde_json::json!(item)
            })
        }
        ProposalSectionArg::Annotations => paginate_slice_with(
            "annotations",
            &page.topology.annotations,
            offset,
            PAGE_SLICE,
            |item| serde_json::json!(item),
        ),
    }
}

fn build_show_json(
    summary: &ProposalInspectionSummary,
    preview: Option<&McpProposalPreviewBundle>,
    args: &ShowProposalArgs,
    handoff: Value,
) -> Value {
    let mut out = serde_json::json!({
        "summary": summary,
        "handoff": handoff,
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

pub(crate) fn run_show(args: ShowProposalArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_read_only_runtime(global)?;
    let ready = check_read_existing_db_ready(&runtime)?;
    if !ready {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = runtime
        .workspace_read_services()
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let preview = runtime
        .workspace_read_services()
        .preview_mcp_proposal_workspace(args.doc.as_deref(), &args.proposal_id, now)
        .ok();
    let descriptor_state = inspect_runtime_descriptor(&runtime);
    let handoff = build_proposal_handoff_json(
        &descriptor_state,
        Some(summary.target_document_id.as_str()),
        Some(summary.proposal_id.as_str()),
        global,
    );

    if args.json {
        let payload = build_show_json(&summary, preview.as_ref(), &args, handoff);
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
        println!("Expires:   {}", format_utc_iso_and_ttl(exp, now));
    }
    if let Some(msg) = &summary.summary_redacted {
        println!("Summary:   {msg}");
    }
    if let Some(p) = &preview {
        print_proposal_diff_text(&p.diff);
        let err_count = p.validation.errors().count();
        let warn_count = p.validation.warnings().count();
        println!("Validation: errors={err_count} warnings={warn_count}");
        for issue in p.validation.errors().take(10) {
            println!(
                "  ERROR [{}] @ {}: {}",
                issue.code, issue.path, issue.message
            );
        }
        if let Some(doc) = &p.proposed_document {
            let sec = match args.section {
                ProposalSectionArg::Summary => "summary",
                ProposalSectionArg::Containers => "containers",
                ProposalSectionArg::Nodes => "nodes",
                ProposalSectionArg::Edges => "edges",
                ProposalSectionArg::Annotations => "annotations",
            };
            print_proposal_page_section_text(doc, args.page, sec, args.cursor.unwrap_or(0));
        }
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
    if let Some(url) = handoff["web_canvas_url"].as_str() {
        println!(
            "WebCanvas: {url} ({})",
            handoff["liveness_status"]
                .as_str()
                .unwrap_or("liveness_unverified")
        );
    } else {
        println!(
            "WebCanvas: unavailable (status={}, {})",
            handoff["server_status"].as_str().unwrap_or("unknown"),
            handoff["liveness_status"]
                .as_str()
                .unwrap_or("liveness_unverified")
        );
    }
    let argv = {
        let parsed = json_array_to_strings(&handoff["cli_argv"]);
        if parsed.is_empty() {
            build_handoff_cli_argv(
                Some(summary.target_document_id.as_str()),
                Some(summary.proposal_id.as_str()),
            )
        } else {
            parsed
        }
    };
    println!("Inspect with CLI: {}", shell_quote_argv(&argv));
    Ok(())
}
