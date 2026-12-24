//! Read-only proposal inbox, discriminated 5-kind visual preview, and summary inspection service (`ADR-013`).

use std::sync::Arc;

use p2a_ports::{
    DocumentReadPort, ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort,
    ProposalRecord, ProposalTerminalReceipt, RuntimeRunRecord, RuntimeRunStore,
    VersionSnapshotPort,
};
use serde_json::Value;

use super::config::ProposalServiceConfig;
use super::handoff_helpers::{
    compute_effective_status, extract_actor_label_from_artifact, load_proposal_for_decision,
};
use super::kind_handlers::default_proposal_kind_registry;
use super::kind_registry::ProposalKindPreviewContext;
use super::proposal_dtos::{
    McpProposalInboxItem, McpProposalPreviewBundle, ProposalInspectionSummary,
    MCP_PROPOSAL_RUN_KIND,
};
use crate::catalog_service::CatalogService;
use crate::ApplicationError;

pub(crate) fn preview_kind_for_run_kind(kind: &str) -> &'static str {
    default_proposal_kind_registry()
        .get(kind)
        .map_or("topology_candidate", |handler| handler.preview_kind())
}

pub(crate) fn build_mcp_proposals_inbox_v6(
    proposal_queries: &dyn ProposalQueryPort,
    document_id: Option<&str>,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
    let filter = ProposalQueryFilter {
        document_id: document_id.map(str::to_string),
        kinds: Some(default_proposal_kind_registry().registered_kinds()),
        statuses: None,
        include_terminal: false,
        include_receipts: false,
        cursor: None,
        limit,
    };
    let (rows, _) = proposal_queries.query_proposals_paged(&filter)?;

    Ok(rows
        .into_iter()
        .map(|r| proposal_to_inbox_item(r, now_epoch_secs))
        .collect())
}

fn proposal_to_inbox_item(r: ProposalRecord, now_epoch_secs: u64) -> McpProposalInboxItem {
    let status = compute_effective_status(&r.status, r.expires_at_epoch_secs, now_epoch_secs);
    let actor = extract_actor_label_from_artifact(&r.artifact);
    let diff = r
        .artifact
        .get("diff")
        .cloned()
        .or_else(|| {
            r.artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let proposal_subtype = r
        .artifact
        .get("proposal_subtype")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let summary_redacted = Some(default_proposal_kind_registry().get(&r.kind).map_or_else(
        || format!("Proposal {}", r.run_id),
        |h| h.default_summary(&r),
    ));
    let preview_kind = preview_kind_for_run_kind(&r.kind).to_string();
    McpProposalInboxItem {
        schema_version: 1,
        proposal_id: r.run_id,
        document_id: r.target_document_id,
        base_revision: r.document_revision,
        fingerprint: r.fingerprint,
        actor,
        status,
        created_at_epoch_secs: r.created_at_epoch_secs,
        expires_at_epoch_secs: r.expires_at_epoch_secs,
        diff,
        kind: r.kind,
        proposal_subtype,
        state_revision: r.state_revision,
        is_pre_document_draft: r.is_pre_document_draft,
        preview_kind,
        summary_redacted,
    }
}

pub(crate) fn build_mcp_proposal_preview_v6(
    proposals: &dyn ProposalLifecyclePort,
    doc_reads: &dyn DocumentReadPort,
    versions: &dyn VersionSnapshotPort,
    catalog: &CatalogService,
    document_id: Option<&str>,
    proposal_id: &str,
    now_epoch_secs: u64,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let run = load_proposal_for_decision(proposals, proposal_id, document_id)?;
    if run.status != "pending_approval"
        && run.status != "approved_by_human"
        && run.status != "expired"
    {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!("proposal already decided (status='{}')", run.status),
        });
    }
    let status = compute_effective_status(&run.status, run.expires_at_epoch_secs, now_epoch_secs);
    let actor = extract_actor_label_from_artifact(&run.artifact);
    let diff = run
        .artifact
        .get("diff")
        .cloned()
        .or_else(|| {
            run.artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let proposal_subtype = run
        .artifact
        .get("proposal_subtype")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let kind = run.kind.clone();
    let Some(handler) = default_proposal_kind_registry().get(&kind) else {
        return Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_PROPOSAL_KIND",
            message: format!("unsupported proposal kind '{kind}'"),
        });
    };
    handler.build_preview(ProposalKindPreviewContext {
        run,
        status,
        actor,
        diff,
        proposal_subtype,
        doc_reads,
        versions,
        catalog,
    })
}

/// Read-only application service owning proposal inbox listing, visual previews, and
/// whitelisted summary inspection across all 5 proposal kinds.
#[derive(Clone)]
pub struct ProposalPreviewService {
    run_store: Arc<dyn RuntimeRunStore>,
    proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    proposal_queries: Arc<dyn ProposalQueryPort>,
    doc_reads: Arc<dyn DocumentReadPort>,
    versions: Arc<dyn VersionSnapshotPort>,
    catalog: Arc<CatalogService>,
}

impl std::fmt::Debug for ProposalPreviewService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalPreviewService").finish()
    }
}

impl ProposalPreviewService {
    pub fn from_config(cfg: ProposalServiceConfig) -> Self {
        Self::new(
            cfg.run_store,
            cfg.proposal_lifecycle,
            cfg.proposal_queries,
            cfg.doc_reads,
            cfg.versions,
            cfg.catalog,
        )
    }

    pub fn new(
        run_store: Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc<dyn ProposalQueryPort>,
        doc_reads: Arc<dyn DocumentReadPort>,
        versions: Arc<dyn VersionSnapshotPort>,
        catalog: Arc<CatalogService>,
    ) -> Self {
        Self {
            run_store,
            proposal_lifecycle,
            proposal_queries,
            doc_reads,
            versions,
            catalog,
        }
    }

    pub fn list_mcp_proposals_inbox(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        self.list_mcp_proposals_inbox_workspace(Some(document_id), now_epoch_secs, limit)
    }

    /// Workspace- or document-scoped inbox query across all 5 proposal kinds (`SPEC.md §4.2`).
    pub fn list_mcp_proposals_inbox_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        build_mcp_proposals_inbox_v6(
            self.proposal_queries.as_ref(),
            document_id,
            now_epoch_secs,
            limit,
        )
    }

    pub fn preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.preview_mcp_proposal_workspace(Some(document_id), proposal_id, now_epoch_secs)
    }

    /// Workspace- or document-scoped discriminated preview across all 5 proposal kinds (`SPEC.md §4.2`).
    pub fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_mcp_proposal_preview_v6(
            self.proposal_lifecycle.as_ref(),
            self.doc_reads.as_ref(),
            self.versions.as_ref(),
            &self.catalog,
            document_id,
            proposal_id,
            now_epoch_secs,
        )
    }

    /// Read-only list of non-expired `pending_approval` `mcp_proposal` runs (never mutates DB).
    pub fn list_pending_mcp_proposals(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        let runs = self
            .run_store
            .list_runs(document_id, Some(MCP_PROPOSAL_RUN_KIND), limit)?;
        Ok(runs
            .into_iter()
            .filter(|r| {
                compute_effective_status(&r.status, r.expires_at_epoch_secs, now_epoch_secs)
                    == "pending_approval"
            })
            .collect())
    }

    /// Keyset-paged whitelisted proposal listing across all 5 kinds and optional terminal receipts.
    pub fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        let (rows, next_cursor) = self.proposal_queries.query_proposals_paged(filter)?;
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
        if let Some(rec) = self.proposal_lifecycle.get_proposal(run_id)? {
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

        if let Some(receipt) = self.proposal_lifecycle.get_terminal_receipt(run_id)? {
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
        .or_else(|| {
            Some(default_proposal_kind_registry().get(&rec.kind).map_or_else(
                || format!("Proposal {}", rec.run_id),
                |h| h.default_summary(rec),
            ))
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
