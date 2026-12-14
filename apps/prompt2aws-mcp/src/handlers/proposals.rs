//! Proposal inspection and delete request MCP handlers (`MCP-3`).

use p2a_application::{CreateDeleteRequestProposal, ProposalInspectionSummary};
use p2a_ports::{ProposalQueryFilter, ProposalRecord};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Map, Value};

use crate::handlers::topology_paging::{paginate_topology_section, summarize_page_metadata};
use crate::protocol::budget::{insert_next_cursor, sanitize_mcp_value};
use crate::protocol::rpc_framing::{
    generate_random_nonce, make_hash, unix_now_secs, ToolExecError,
};
use crate::protocol::McpExecutionContext;
use crate::tools::{GetProposalArgs, ListProposalsArgs, RequestDeleteDocumentArgs};

impl McpExecutionContext {
    pub(crate) fn tool_list_proposals(
        &self,
        args: ListProposalsArgs,
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let filter = ProposalQueryFilter {
            document_id: args.document_id,
            kinds: args
                .kinds
                .map(|v| v.into_iter().map(|k| k.as_str().to_string()).collect()),
            statuses: args
                .statuses
                .map(|v| v.into_iter().map(|s| s.as_str().to_string()).collect()),
            include_terminal: args.include_terminal,
            include_receipts: args.include_receipts,
            cursor: args.cursor,
            limit,
        };
        let (items, next_cursor) = self
            .shared
            .services
            .list_proposals_paged(&filter, now)
            .map_err(ToolExecError::from_app_err)?;
        let safe_items: Vec<Value> = items
            .into_iter()
            .map(|s| sanitize_summary_value(&s))
            .collect();
        let mut obj = Map::new();
        obj.insert("proposals".to_string(), Value::Array(safe_items));
        obj.insert("has_more".to_string(), json!(next_cursor.is_some()));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        Ok(Value::Object(obj))
    }

    pub(crate) fn tool_get_proposal(&self, args: GetProposalArgs) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let summary = self
            .shared
            .services
            .get_proposal_summary(&args.proposal_id, args.document_id.as_deref(), now)
            .map_err(ToolExecError::from_app_err)?;

        let mut obj = Map::new();
        let summary_val = sanitize_summary_value(&summary);
        obj.insert("proposal".to_string(), summary_val.clone());
        obj.insert("proposal_id".to_string(), json!(summary.proposal_id));
        obj.insert("status".to_string(), json!(summary.status));
        obj.insert("kind".to_string(), json!(summary.kind));
        if let Some(sub) = summary.proposal_subtype.as_deref() {
            obj.insert("proposal_subtype".to_string(), json!(sub));
        }
        obj.insert("document_id".to_string(), json!(summary.target_document_id));
        obj.insert("base_revision".to_string(), json!(summary.base_revision));
        obj.insert("state_revision".to_string(), json!(summary.state_revision));
        if let Some(exp) = summary.expires_at_epoch_secs {
            obj.insert("expires_at_epoch_secs".to_string(), json!(exp));
        }
        if let Some(ref red_sum) = summary_val.get("summary_redacted").cloned() {
            obj.insert("diff_summary".to_string(), red_sum.clone());
        }
        if !summary.diff.is_null() {
            obj.insert("diff".to_string(), sanitize_mcp_copy(summary.diff.clone()));
        }
        if !matches!(
            summary.status.as_str(),
            "committed" | "applied" | "rejected" | "deleted" | "expired"
        ) {
            obj.insert(
                "review_handoff".to_string(),
                self.build_review_handoff(Some(&summary.target_document_id), &summary.proposal_id),
            );
        }

        if let Some(rec) = self
            .shared
            .services
            .runtime_runs
            .get_proposal_record(&args.proposal_id)
            .map_err(ToolExecError::from_app_err)?
        {
            attach_whitelisted_artifact_detail(&mut obj, &rec, &args)?;
        }

        Ok(Value::Object(obj))
    }

    pub(crate) fn tool_request_delete_document(
        &self,
        args: RequestDeleteDocumentArgs,
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
        if doc.document_revision != args.expected_document_revision {
            return Err(ToolExecError::conflict(
                "EDIT_GATE_CONFLICT",
                format!(
                    "expected revision {}, live document is at revision {}",
                    args.expected_document_revision, doc.document_revision
                ),
            )
            .with_recovery(
                "Document revision changed concurrently. Re-read live document state via p2a_get_topology before requesting deletion.",
                Some("p2a_get_topology"),
                Some(json!({
                    "document_id": doc.meta.id,
                    "live_revision": doc.document_revision,
                    "live_topology_fingerprint": fp
                })),
            ));
        }

        let nonce = generate_random_nonce()?;
        let proposal_id = make_hash(
            "mcp_del",
            &[
                &args.document_id,
                &args.expected_document_revision.to_string(),
                &now.to_string(),
                &nonce,
            ],
        );

        let _ = self.shared.services.runtime_runs.purge_expired_runs(now);
        let record = self
            .shared
            .services
            .runtime_runs
            .create_signed_delete_request_proposal(
                CreateDeleteRequestProposal {
                    proposal_id,
                    document_id: args.document_id.clone(),
                    expected_revision: args.expected_document_revision,
                    proposer_actor: self.actor.clone(),
                    approval_binding: None,
                    created_at_epoch_secs: now,
                    ttl_secs: 900,
                },
                &fp,
            )
            .map_err(ToolExecError::from_app_err)?;

        self.audit(
            Some(&args.document_id),
            "mcp_request_delete_document",
            "pending_approval",
            json!({
                "proposal_id": record.run_id,
                "expected_revision": args.expected_document_revision
            }),
            now,
        )?;

        let review_handoff = self.build_review_handoff(Some(&args.document_id), &record.run_id);
        Ok(json!({
            "status": "pending_approval",
            "committed": false,
            "requires_human_approval": true,
            "proposal_id": record.run_id,
            "kind": record.kind,
            "state_revision": record.state_revision,
            "document_id": args.document_id,
            "expected_document_revision": args.expected_document_revision,
            "delete_impact": build_delete_impact_value(&record),
            "expires_at_epoch_secs": record.expires_at_epoch_secs,
            "review_handoff": review_handoff,
            "approval_instructions": "Human approval required. Ask the user to approve deletion in the prompt2aws Local Web Canvas or CLI."
        }))
    }
}

fn sanitize_summary_value(summary: &ProposalInspectionSummary) -> Value {
    sanitize_mcp_copy(json!(summary))
}

fn sanitize_mcp_copy(mut val: Value) -> Value {
    sanitize_mcp_value(&mut val);
    val
}

fn build_delete_impact_value(rec: &ProposalRecord) -> Value {
    let counts = rec.artifact.get("element_counts");
    sanitize_mcp_copy(json!({
        "document_id": rec.target_document_id,
        "document_title": rec.artifact.get("document_title").and_then(Value::as_str).unwrap_or(&rec.target_document_id),
        "expected_revision": rec.artifact.get("expected_revision").and_then(Value::as_u64).unwrap_or(rec.document_revision),
        "page_count": rec.artifact.get("page_count").and_then(Value::as_u64).unwrap_or(0),
        "node_count": counts.and_then(|c| c.get("node_count")).and_then(Value::as_u64).unwrap_or(0),
        "container_count": counts.and_then(|c| c.get("container_count")).and_then(Value::as_u64).unwrap_or(0),
        "edge_count": counts.and_then(|c| c.get("edge_count")).and_then(Value::as_u64).unwrap_or(0)
    }))
}

fn attach_whitelisted_artifact_detail(
    obj: &mut Map<String, Value>,
    rec: &ProposalRecord,
    args: &GetProposalArgs,
) -> Result<(), ToolExecError> {
    if rec.kind == "mcp_delete_request" || rec.artifact.get("element_counts").is_some() {
        obj.insert("delete_impact".to_string(), build_delete_impact_value(rec));
    }
    if rec.kind == "mcp_restore_request" {
        obj.insert(
            "restore_info".to_string(),
            json!({
                "version_id": rec.artifact.get("version_id"),
                "target_version_revision": rec.artifact.get("target_version_revision"),
                "expected_revision": rec.artifact.get("expected_revision"),
                "snapshot_summary": rec.artifact.get("snapshot_summary")
            }),
        );
    }
    if rec.kind == "drift_sync_proposal" {
        obj.insert(
            "drift_info".to_string(),
            sanitize_mcp_copy(json!({
                "direction": rec.artifact.get("direction"),
                "source_rel_path": rec.artifact.get("source_rel_path"),
                "source_kind": rec.artifact.get("source_kind"),
                "source_fingerprint": rec.artifact.get("source_fingerprint"),
                "target_rel_path": rec.artifact.get("target_rel_path"),
                "diagram_to_iac_hcl": rec.artifact.get("diagram_to_iac_hcl"),
                "topology_patch": rec.artifact.get("topology_patch"),
            })),
        );
    }
    if let Some(doc) = extract_candidate_document(&rec.artifact) {
        let pages: Vec<Value> = doc.pages.iter().map(summarize_page_metadata).collect();
        obj.insert("pages".to_string(), Value::Array(pages));
        let page = match args.page_id.as_deref() {
            Some(pid) => Some(doc.pages.iter().find(|p| p.id == pid).ok_or_else(|| {
                let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
                ToolExecError::not_found("PAGE_NOT_FOUND", format!("page '{pid}' not found"))
                    .with_recovery(
                        "Specified page_id was not found in the proposal document.",
                        None,
                        Some(json!({
                            "proposal_id": args.proposal_id,
                            "available_page_ids": page_ids
                        })),
                    )
            })?),
            None => doc.pages.first(),
        };
        if let Some(target_page) = page {
            obj.insert("page_id".to_string(), json!(target_page.id));
            let sec = args.section.map(|s| s.as_str()).unwrap_or("summary");
            let mut paged = paginate_topology_section(
                &target_page.topology,
                Some(sec),
                args.cursor.as_deref(),
                args.limit,
                "p2a_get_proposal",
                &[&args.proposal_id, &target_page.id],
            )?;
            obj.append(&mut paged);
        }
    }
    Ok(())
}

fn extract_candidate_document(artifact: &Value) -> Option<ArchitectureDocument> {
    let candidates = [
        artifact.get("proposed_doc"),
        artifact.get("proposed_document"),
        artifact
            .get("preview")
            .and_then(|p| p.get("proposed_document")),
        artifact.get("preview").and_then(|p| p.get("document")),
    ];
    for doc_val in candidates.into_iter().flatten() {
        if let Ok(doc) = serde_json::from_value::<ArchitectureDocument>(doc_val.clone()) {
            return Some(doc);
        }
    }
    None
}
