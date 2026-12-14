//! Approval-gated page add/rename/delete proposal MCP handler (`M1-3`).
//!
//! Validates `DocumentLimits`, CAS pre-check, sole-page delete guard, and 4-layer
//! `ArchitectureValidator`, then persists a `pending_approval` `TopologyPatch` proposal
//! (`ProposalSubtype::TopologyPatch`) — NEVER commits live documents or self-approves.

use std::collections::BTreeSet;

use p2a_application::{ApplicationError, ProposalSubtype};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::PageProjections;
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_topology, is_valid_stable_id,
    ArchitectureDocument, ArchitecturePage, DocumentLimits, FlowDirection, Topology,
};
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{FlowDirectionArg, PageActionArg, ProposePageChangeArgs};

const MAX_PAGE_NAME_CHARS: usize = 120;

impl McpExecutionContext {
    pub(crate) fn tool_propose_page_change(
        &self,
        args: ProposePageChangeArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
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
        let mutation = match args.action {
            PageActionArg::Add => build_add_page_candidate(&doc, &args)?,
            PageActionArg::Rename => build_rename_page_candidate(&doc, &args)?,
            PageActionArg::Delete => build_delete_page_candidate(&doc, &args)?,
        };

        let candidate = canonicalize_document(&mutation.candidate);
        check_document_limits(&candidate, DocumentLimits::default())
            .map_err(|e| ToolExecError::from_app_err(ApplicationError::Schema(e)))?;

        let validation = self
            .shared
            .services
            .validator
            .validate_document_default(&candidate);
        if validation.has_errors() {
            return Ok(json!({
                "status": "validation_failed",
                "committed": false,
                "requires_human_approval": false,
                "persisted": false,
                "issues": validation.issues
            }));
        }

        let now = unix_now_secs();
        let topo_fp = fingerprint_topology(&doc)
            .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
        let diff_val = json!({
            "patch_summary": mutation.patch_summary,
            "action": action,
            "page_id": mutation.target_page_id,
            "has_destructive_deletes": mutation.has_destructive_deletes,
            "affected_elements": mutation.affected_elements,
            "deleted_elements": mutation.deleted_elements
        });
        let (proposal_id, expires_at) = self.persist_typed_proposal_record(
            ProposalSubtype::TopologyPatch,
            false,
            &doc.meta.id,
            doc.document_revision,
            &topo_fp,
            candidate,
            diff_val.clone(),
            &mutation.patch_summary,
            now,
        )?;

        self.audit(
            Some(&doc.meta.id),
            "mcp_propose_page_change",
            "pending_approval",
            json!({
                "proposal_id": proposal_id,
                "action": action,
                "page_id": mutation.target_page_id,
                "has_destructive_deletes": mutation.has_destructive_deletes
            }),
            now,
        )?;

        let review_handoff = self.build_review_handoff(Some(&doc.meta.id), &proposal_id);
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
            "page_id": mutation.target_page_id,
            "has_destructive_deletes": mutation.has_destructive_deletes,
            "diff_summary": mutation.patch_summary,
            "diff": diff_val,
            "validation_warnings": validation.warnings().count(),
            "review_handoff": review_handoff,
            "approval_instructions": "Human approval required. Ask the user to review and approve this page change proposal in the prompt2aws Local Web Canvas or CLI before committing."
        }))
    }
}

struct PageMutationCandidate {
    candidate: ArchitectureDocument,
    target_page_id: String,
    patch_summary: String,
    has_destructive_deletes: bool,
    affected_elements: usize,
    deleted_elements: Value,
}

fn validate_page_name(raw: Option<&str>) -> Result<String, ToolExecError> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    let char_len = trimmed.chars().count();
    if trimmed.is_empty() || char_len > MAX_PAGE_NAME_CHARS || trimmed.chars().any(char::is_control)
    {
        return Err(ToolExecError::invalid_input(
            "INVALID_PAGE_NAME",
            format!("page_name must be 1..={MAX_PAGE_NAME_CHARS} printable characters"),
        ));
    }
    Ok(trimmed.to_string())
}

fn build_add_page_candidate(
    doc: &ArchitectureDocument,
    args: &ProposePageChangeArgs,
) -> Result<PageMutationCandidate, ToolExecError> {
    let page_name = validate_page_name(args.page_name.as_deref())?;
    let direction = args
        .direction
        .map_or(FlowDirection::Lr, FlowDirectionArg::into_direction);
    let existing_ids: BTreeSet<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
    let new_page_id = match args
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(explicit) => {
            if !is_valid_stable_id(explicit) {
                return Err(ToolExecError::invalid_input(
                    "INVALID_PAGE_ID",
                    format!("invalid stable page_id '{explicit}'"),
                ));
            }
            if existing_ids.contains(explicit) {
                return Err(ToolExecError::conflict(
                    "DUPLICATE_PAGE_ID",
                    format!("page '{explicit}' already exists"),
                ));
            }
            explicit.to_string()
        }
        None => {
            let mut idx = doc.pages.len().saturating_add(1).max(1);
            loop {
                let candidate_id = format!("page_{idx}");
                if !existing_ids.contains(candidate_id.as_str()) {
                    break candidate_id;
                }
                idx = idx.saturating_add(1);
            }
        }
    };

    let profiles = doc
        .pages
        .first()
        .map(|p| p.profiles.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| vec!["aws".to_string()]);
    let mut candidate = doc.clone();
    candidate.pages.push(ArchitecturePage {
        id: new_page_id.clone(),
        name: page_name.clone(),
        direction,
        profiles,
        topology: Topology::default(),
        layout_overrides: LayoutOverrides::default(),
        projections: PageProjections::default(),
    });
    Ok(PageMutationCandidate {
        candidate,
        patch_summary: format!("Add page '{page_name}' ({new_page_id})"),
        target_page_id: new_page_id,
        has_destructive_deletes: false,
        affected_elements: 1,
        deleted_elements: Value::Null,
    })
}

fn require_page_id(raw: Option<&str>) -> Result<String, ToolExecError> {
    let pid = raw.map(str::trim).unwrap_or("");
    if pid.is_empty() {
        return Err(ToolExecError::invalid_input(
            "MISSING_PAGE_ID",
            "page_id is required for rename and delete actions",
        ));
    }
    Ok(pid.to_string())
}

fn page_not_found_err(doc: &ArchitectureDocument, page_id: &str) -> ToolExecError {
    let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
    ToolExecError::not_found("PAGE_NOT_FOUND", format!("page '{page_id}' not found")).with_recovery(
        "Specified page_id was not found. Use one of available_page_ids or call p2a_list_pages.",
        Some("p2a_list_pages"),
        Some(json!({
            "document_id": doc.meta.id,
            "available_page_ids": page_ids
        })),
    )
}

fn build_rename_page_candidate(
    doc: &ArchitectureDocument,
    args: &ProposePageChangeArgs,
) -> Result<PageMutationCandidate, ToolExecError> {
    let page_id = require_page_id(args.page_id.as_deref())?;
    let page_name = validate_page_name(args.page_name.as_deref())?;
    let Some(idx) = doc.pages.iter().position(|p| p.id == page_id) else {
        return Err(page_not_found_err(doc, &page_id));
    };
    let mut candidate = doc.clone();
    candidate.pages[idx].name = page_name.clone();
    Ok(PageMutationCandidate {
        candidate,
        patch_summary: format!("Rename page '{page_id}' to '{page_name}'"),
        target_page_id: page_id,
        has_destructive_deletes: false,
        affected_elements: 1,
        deleted_elements: Value::Null,
    })
}

fn build_delete_page_candidate(
    doc: &ArchitectureDocument,
    args: &ProposePageChangeArgs,
) -> Result<PageMutationCandidate, ToolExecError> {
    let page_id = require_page_id(args.page_id.as_deref())?;
    let Some(idx) = doc.pages.iter().position(|p| p.id == page_id) else {
        return Err(page_not_found_err(doc, &page_id));
    };
    if doc.pages.len() <= 1 {
        return Err(ToolExecError::invalid_input(
            "CANNOT_DELETE_SOLE_PAGE",
            "cannot delete the sole remaining page of a document",
        ));
    }
    let target = &doc.pages[idx];
    let containers = target.topology.containers.len();
    let nodes = target.topology.nodes.len();
    let edges = target.topology.edges.len();
    let annotations = target.topology.annotations.len();
    let total_elements = containers
        .saturating_add(nodes)
        .saturating_add(edges)
        .saturating_add(annotations);
    let has_destructive_deletes = total_elements > 0;
    let removed_name = target.name.clone();

    let mut candidate = doc.clone();
    candidate.pages.remove(idx);

    Ok(PageMutationCandidate {
        candidate,
        patch_summary: format!("Delete page '{removed_name}' ({page_id})"),
        target_page_id: page_id,
        has_destructive_deletes,
        affected_elements: total_elements.max(1),
        deleted_elements: json!({
            "containers": containers,
            "nodes": nodes,
            "edges": edges,
            "annotations": annotations,
            "total": total_elements
        }),
    })
}
