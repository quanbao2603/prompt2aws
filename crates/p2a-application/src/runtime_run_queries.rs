//! Paged proposal queries, terminal receipt fallback, and explicit retention purge (`ADR-013`).

use p2a_ports::{
    ProposalQueryFilter, ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt,
};
use serde_json::Value;

use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::runtime_run_preview::{
    build_mcp_proposal_preview_v6, build_mcp_proposals_inbox_v6, McpProposalInboxItem,
    McpProposalPreviewBundle,
};
use crate::runtime_run_service::RuntimeRunService;
use crate::runtime_run_types::{
    compute_effective_status, extract_actor_label_from_artifact, extract_patch_summary,
    legacy_run_to_proposal, ProposalInspectionSummary, MCP_DELETE_REQUEST_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::ApplicationError;

impl RuntimeRunService {
    /// Workspace- or document-scoped inbox query across all 5 proposal kinds (`SPEC.md §4.2`).
    pub fn list_mcp_proposals_inbox_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        build_mcp_proposals_inbox_v6(self.runs.as_ref(), document_id, now_epoch_secs, limit)
    }

    /// Workspace- or document-scoped discriminated preview across all 5 proposal kinds (`SPEC.md §4.2`).
    pub fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_mcp_proposal_preview_v6(
            self.runs.as_ref(),
            self.docs.as_ref(),
            self.versions.as_ref(),
            &self.catalog,
            document_id,
            proposal_id,
            now_epoch_secs,
        )
    }

    /// Keyset-paged whitelisted proposal listing across all 5 kinds and optional terminal receipts.
    pub fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        let (rows, next_cursor) = self.runs.query_proposals_paged(filter)?;
        let items = rows
            .into_iter()
            .map(|r| summarize_proposal_record(&r, now_epoch_secs))
            .collect();
        Ok((items, next_cursor))
    }

    /// Inspects a single proposal by `run_id`, falling back to `proposal_terminal_receipts`
    /// when a document deletion cascaded `runtime_runs` (`ADR-013`).
    pub fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError> {
        if let Some(rec) = self.runs.get_proposal(run_id)? {
            if let Some(doc_id) = document_id {
                if rec.target_document_id != doc_id {
                    return Err(ApplicationError::NotFound {
                        code: "PROPOSAL_NOT_FOUND",
                        message: format!("proposal '{run_id}' does not belong to '{doc_id}'"),
                    });
                }
            }
            return Ok(summarize_proposal_record(&rec, now_epoch_secs));
        }

        if let Some(receipt) = self.runs.get_terminal_receipt(run_id)? {
            if let Some(doc_id) = document_id {
                if receipt.target_document_id != doc_id {
                    return Err(ApplicationError::NotFound {
                        code: "PROPOSAL_NOT_FOUND",
                        message: format!("proposal '{run_id}' does not belong to '{doc_id}'"),
                    });
                }
            }
            return Ok(summarize_terminal_receipt(&receipt));
        }

        Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: format!("proposal '{run_id}' not found"),
        })
    }

    /// Loads a raw `ProposalRecord` (for internal application inspection / paging).
    pub fn get_proposal_record(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalRecord>, ApplicationError> {
        match self.runs.get_proposal(run_id) {
            Ok(opt) => Ok(opt),
            Err(_) => Ok(self.runs.get_run(run_id)?.map(legacy_run_to_proposal)),
        }
    }

    /// Loads a durable terminal receipt by `run_id`.
    pub fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, ApplicationError> {
        self.runs
            .get_terminal_receipt(run_id)
            .map_err(ApplicationError::Port)
    }

    /// Keyset-paged lightweight sync summary query for WAL watcher & cross-process polling.
    pub fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), ApplicationError> {
        self.runs
            .list_proposal_sync_summaries_paged(kinds, cursor, limit)
            .map_err(ApplicationError::Port)
    }

    /// Explicit write-only cleanup of expired proposals and expired terminal receipts.
    pub fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, ApplicationError> {
        self.runs
            .purge_expired_with_retention(now_epoch_secs, retention_secs)
            .map_err(ApplicationError::Port)
    }
}

pub(crate) fn summarize_proposal_record(
    rec: &ProposalRecord,
    now_epoch_secs: u64,
) -> ProposalInspectionSummary {
    let effective_status =
        compute_effective_status(&rec.status, rec.expires_at_epoch_secs, now_epoch_secs);
    let proposer_actor = extract_actor_label_from_artifact(&rec.artifact);
    let reviewer_actor = rec
        .artifact
        .get("approved_by")
        .or_else(|| rec.artifact.get("reviewer_actor"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let executor_actor = rec
        .artifact
        .get("executor_actor")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let proposal_subtype = rec
        .artifact
        .get("proposal_subtype")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let diff = rec
        .artifact
        .get("diff")
        .cloned()
        .or_else(|| {
            rec.artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let result_metadata = rec.artifact.get("result_metadata").cloned();
    let summary_redacted = rec
        .artifact
        .get("summary_redacted")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| match rec.kind.as_str() {
            MCP_DELETE_REQUEST_RUN_KIND => Some(format!(
                "Delete document '{}' (rev {})",
                rec.target_document_id, rec.document_revision
            )),
            MCP_RESTORE_REQUEST_RUN_KIND => Some(format!(
                "Restore snapshot '{}'",
                rec.artifact
                    .get("version_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?")
            )),
            DRIFT_SYNC_PROPOSAL_RUN_KIND => Some(format!(
                "Drift sync ({}) against '{}'",
                rec.artifact
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .unwrap_or("both"),
                rec.artifact
                    .get("source_rel_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("workspace")
            )),
            _ => Some(extract_patch_summary(
                &rec.artifact,
                &format!("Proposal {}", rec.run_id),
            )),
        });

    let is_receipt_row = rec.engine_version == "terminal-receipt/1"
        && rec.artifact.get("receipt").and_then(|v| v.as_bool()) == Some(true);

    ProposalInspectionSummary {
        proposal_id: rec.run_id.clone(),
        target_document_id: rec.target_document_id.clone(),
        is_pre_document_draft: rec.is_pre_document_draft && !is_receipt_row,
        kind: rec.kind.clone(),
        proposal_subtype,
        status: effective_status,
        persisted_status: rec.status.clone(),
        state_revision: rec.state_revision,
        base_revision: rec.document_revision,
        fingerprint: rec.fingerprint.clone(),
        proposer_actor,
        reviewer_actor,
        executor_actor,
        summary_redacted,
        created_at_epoch_secs: rec.created_at_epoch_secs,
        expires_at_epoch_secs: rec.expires_at_epoch_secs,
        updated_at_epoch_secs: rec.updated_at_epoch_secs,
        diff,
        result_metadata,
    }
}

fn summarize_terminal_receipt(receipt: &ProposalTerminalReceipt) -> ProposalInspectionSummary {
    ProposalInspectionSummary {
        proposal_id: receipt.run_id.clone(),
        target_document_id: receipt.target_document_id.clone(),
        is_pre_document_draft: false,
        kind: receipt.kind.clone(),
        proposal_subtype: None,
        status: receipt.terminal_status.clone(),
        persisted_status: receipt.terminal_status.clone(),
        state_revision: receipt.state_revision,
        base_revision: 0,
        fingerprint: String::new(),
        proposer_actor: Some(receipt.proposer_actor.clone()),
        reviewer_actor: receipt.reviewer_actor.clone(),
        executor_actor: receipt.executor_actor.clone(),
        summary_redacted: Some(receipt.summary_redacted.clone()),
        created_at_epoch_secs: receipt.created_at_epoch_secs,
        expires_at_epoch_secs: None,
        updated_at_epoch_secs: Some(receipt.decided_at_epoch_secs),
        diff: Value::Null,
        result_metadata: Some(receipt.result_metadata_json.clone()),
    }
}
