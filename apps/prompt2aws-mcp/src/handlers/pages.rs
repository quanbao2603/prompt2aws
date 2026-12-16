//! Approval-gated page add/rename/delete proposal MCP handler (`M1-3`, `S2-7`, `S4-2`).
//!
//! Delegates candidate construction, `DocumentLimits`, and 4-layer `ArchitectureValidator`
//! strictly to `PageCommands::preview_page_change`, then persists a `pending_approval`
//! `ProposalSubtype::TopologyPatch` — NEVER mutating live documents or self-approving.

use p2a_application::{
    ApplicationError, DocumentQueries, PageChangePreviewRequest, PageCommands, PagePreviewAction,
    ProposalSubtype,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};

use crate::handlers::ai_proposals::{
    persist_typed_proposal_record, ProposalPersistenceDeps, TypedProposalRecordInput,
};
use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::tools::{FlowDirectionArg, PageActionArg, ProposePageChangeArgs};

pub(crate) struct ProposePageChangeDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub pages: PageCommands<'a>,
    pub persist: ProposalPersistenceDeps<'a>,
    pub policy_guard: &'a McpPolicyGuard,
}

pub(crate) fn propose_page_change(
    deps: ProposePageChangeDeps<'_>,
    args: ProposePageChangeArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    if let Some(exp_rev) = args.expected_document_revision {
        if doc.document_revision != exp_rev {
            let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
            return Err(ToolExecError::conflict(
                "EDIT_GATE_CONFLICT",
                format!(
                    "expected revision {exp_rev}, live document is at revision {}",
                    doc.document_revision
                ),
            )
            .with_recovery(
                "Document revision changed concurrently. Re-read live document state via p2a_get_topology before proposing a page change.",
                Some("p2a_get_topology"),
                Some(json!({
                    "document_id": doc.meta.id,
                    "live_revision": doc.document_revision,
                    "live_topology_fingerprint": fp
                })),
            ));
        }
    }

    let action = args.action.as_str();
    let preview_action = match args.action {
        PageActionArg::Add => PagePreviewAction::Add,
        PageActionArg::Rename => PagePreviewAction::Rename,
        PageActionArg::Delete => PagePreviewAction::Delete,
    };
    let preview = deps
        .pages
        .preview_page_change(
            &doc,
            &PageChangePreviewRequest {
                action: preview_action,
                page_id: args.page_id.as_deref(),
                page_name: args.page_name.as_deref(),
                direction: args.direction.map(FlowDirectionArg::into_direction),
            },
        )
        .map_err(|err| map_page_preview_err(&doc, err))?;

    if preview.validation.has_errors() {
        return Ok(json!({
            "status": "validation_failed",
            "committed": false,
            "requires_human_approval": false,
            "persisted": false,
            "issues": preview.validation.issues
        }));
    }

    let now = unix_now_secs();
    let topo_fp = fingerprint_topology(&doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let diff_val = json!({
        "patch_summary": preview.patch_summary,
        "action": action,
        "page_id": preview.target_page_id,
        "has_destructive_deletes": preview.has_destructive_deletes,
        "affected_elements": preview.affected_elements,
        "deleted_elements": preview.deleted_elements
    });
    let (proposal_id, expires_at) = persist_typed_proposal_record(
        &deps.persist,
        TypedProposalRecordInput {
            subtype: ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_doc_id: &doc.meta.id,
            base_rev: doc.document_revision,
            base_fp: &topo_fp,
            candidate: preview.candidate,
            diff_val: diff_val.clone(),
            summary: &preview.patch_summary,
            now,
        },
    )?;

    deps.policy_guard.audit(
        deps.persist.actor,
        Some(&doc.meta.id),
        "mcp_propose_page_change",
        "pending_approval",
        json!({
            "proposal_id": proposal_id,
            "action": action,
            "page_id": preview.target_page_id,
            "has_destructive_deletes": preview.has_destructive_deletes
        }),
        now,
    )?;

    let review_handoff = deps
        .policy_guard
        .build_review_handoff(Some(&doc.meta.id), &proposal_id);
    // NEVER return `approval_token`, `token_id`, `nonce`, or `signature` to the MCP agent.
    Ok(json!({
        "status": "pending_approval",
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": proposal_id,
        "proposal_subtype": "topology_patch",
        "state_revision": 0,
        "expires_at_epoch_secs": expires_at,
        "document_id": doc.meta.id,
        "base_revision": doc.document_revision,
        "action": action,
        "page_id": preview.target_page_id,
        "has_destructive_deletes": preview.has_destructive_deletes,
        "diff_summary": preview.patch_summary,
        "diff": diff_val,
        "validation_warnings": preview.validation.warnings().count(),
        "review_handoff": review_handoff,
        "approval_instructions": "Human approval required. Ask the user to review and approve this page change proposal in the prompt2aws Local Web Canvas or CLI before committing."
    }))
}

fn map_page_preview_err(doc: &ArchitectureDocument, err: ApplicationError) -> ToolExecError {
    if let ApplicationError::PageNotFound { page_id } = err {
        let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
        return ToolExecError::not_found("PAGE_NOT_FOUND", format!("page '{page_id}' not found"))
            .with_recovery(
                "Specified page_id was not found. Use one of available_page_ids or call p2a_list_pages.",
                Some("p2a_list_pages"),
                Some(json!({
                    "document_id": doc.meta.id,
                    "available_page_ids": page_ids
                })),
            );
    }
    ToolExecError::from_app_err(err)
}
