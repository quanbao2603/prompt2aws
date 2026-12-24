//! Raw runtime run & proposal lifecycle record CRUD, keyset sync summaries, retention cleanup,
//! and deduplicated Well-Architected review run recording.

use std::sync::Arc;

use p2a_ports::{
    EntropySourcePort, ProposalLifecyclePort, ProposalQueryPort, ProposalRecord,
    ProposalSyncSummary, ProposalTerminalReceipt, RuntimeRunRecord, RuntimeRunStore,
    RuntimeRunSyncSummary, WorkspaceLeaseGuard, WorkspaceLeasePort,
    DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use serde_json::json;

use super::ProposalServiceConfig;
use crate::governance_service::ArchitectureReviewBundle;
use crate::ApplicationError;

/// Single-responsibility service owning raw `runtime_runs` persistence, sync summary feeds,
/// and retention purge.
#[derive(Clone)]
pub struct RuntimeRunRecordService {
    run_store: Arc<dyn RuntimeRunStore>,
    proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    proposal_queries: Arc<dyn ProposalQueryPort>,
    workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for RuntimeRunRecordService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeRunRecordService").finish()
    }
}

impl RuntimeRunRecordService {
    pub fn from_config(cfg: ProposalServiceConfig) -> Self {
        Self {
            run_store: cfg.run_store,
            proposal_lifecycle: cfg.proposal_lifecycle,
            proposal_queries: cfg.proposal_queries,
            workspace_lease: cfg.workspace_lease,
        }
    }

    pub fn new(
        run_store: Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc<dyn ProposalQueryPort>,
    ) -> Self {
        Self {
            run_store,
            proposal_lifecycle,
            proposal_queries,
            workspace_lease: None,
        }
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    pub fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        self.run_store
            .list_runs(document_id, kind, limit)
            .map_err(ApplicationError::Port)
    }

    pub fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, ApplicationError> {
        self.run_store
            .get_run(run_id)
            .map_err(ApplicationError::Port)
    }

    pub fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), ApplicationError> {
        let _lease = self.acquire_write_lease("runtime_run", run.created_at_epoch_secs)?;
        self.run_store.save_run(run).map_err(ApplicationError::Port)
    }

    pub fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, ApplicationError> {
        let _lease = self.acquire_write_lease("runtime_run_purge", now_epoch_secs)?;
        self.run_store
            .purge_expired_runs(now_epoch_secs)
            .map_err(ApplicationError::Port)
    }

    pub fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, ApplicationError> {
        self.run_store
            .list_run_sync_summaries(kind, limit)
            .map_err(ApplicationError::Port)
    }

    /// Loads a raw `ProposalRecord` (for internal application inspection / paging).
    pub fn get_proposal_record(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalRecord>, ApplicationError> {
        self.proposal_lifecycle
            .get_proposal(run_id)
            .map_err(ApplicationError::Port)
    }

    /// Loads a durable terminal receipt by `run_id`.
    pub fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, ApplicationError> {
        self.proposal_lifecycle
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
        self.proposal_queries
            .list_proposal_sync_summaries_paged(kinds, cursor, limit)
            .map_err(ApplicationError::Port)
    }

    /// Explicit write-only cleanup of expired proposals and expired terminal receipts.
    pub fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, ApplicationError> {
        self.proposal_lifecycle
            .purge_expired_with_retention(now_epoch_secs, retention_secs)
            .map_err(ApplicationError::Port)
    }
}

/// Input for persisting (or deduplicating) an `architecture_findings` review run.
pub struct RecordReviewRunRequest<'a> {
    pub document_id: &'a str,
    pub document_revision: u64,
    pub topology_fingerprint: &'a str,
    pub bundle: &'a ArchitectureReviewBundle,
    pub request_budget_usd: Option<f64>,
    pub strict: bool,
    pub include_not_applicable: bool,
    pub page_id: Option<&'a str>,
    pub now_epoch_secs: u64,
    pub entropy: &'a dyn EntropySourcePort,
}

impl std::fmt::Debug for RecordReviewRunRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordReviewRunRequest")
            .field("document_id", &self.document_id)
            .field("document_revision", &self.document_revision)
            .field("strict", &self.strict)
            .field("include_not_applicable", &self.include_not_applicable)
            .finish()
    }
}

/// Persists a new `architecture_findings` runtime run unless an identical latest run already exists.
/// Returns `(run_id, deduplicated)`.
pub fn record_deduped_review_run(
    records: &RuntimeRunRecordService,
    req: RecordReviewRunRequest<'_>,
) -> Result<(String, bool), ApplicationError> {
    let status = if req.bundle.review.guardrail_passed {
        "completed"
    } else {
        "blocked"
    };
    let budget_val = json!(req.request_budget_usd);
    let eff_budget_val = json!(req.bundle.budget_evaluation.effective_monthly_budget_usd);
    let page_val = json!(req.page_id);

    let latest = records.list_runs(req.document_id, Some("architecture_findings"), 1)?;
    let matching_run_id = latest.first().and_then(|prev| {
        let same = prev.document_revision == req.document_revision
            && prev.fingerprint == req.topology_fingerprint
            && prev.status == status
            && prev.engine_version == req.bundle.review.engine_version
            && prev.artifact.get("ruleset_hash").and_then(|v| v.as_str())
                == Some(req.bundle.review.ruleset_hash.as_str())
            && prev.artifact.get("budget") == Some(&budget_val)
            && prev.artifact.get("effective_budget") == Some(&eff_budget_val)
            && prev.artifact.get("strict").and_then(|v| v.as_bool()) == Some(req.strict)
            && prev
                .artifact
                .get("include_not_applicable")
                .and_then(|v| v.as_bool())
                == Some(req.include_not_applicable)
            && prev.artifact.get("page_id") == Some(&page_val)
            && prev.artifact.get("waived_count").and_then(|v| v.as_u64())
                == Some(req.bundle.review.summary.waived_count as u64)
            && prev
                .artifact
                .get("expired_waivers_count")
                .and_then(|v| v.as_u64())
                == Some(req.bundle.review.summary.expired_waivers_count as u64);
        same.then(|| prev.run_id.clone())
    });

    if let Some(existing_id) = matching_run_id {
        return Ok((existing_id, true));
    }

    let nonce = hex::encode(req.entropy.random_nonce_128()?);
    let short_nonce: String = nonce.chars().take(16).collect();
    let new_run_id = format!(
        "waf_{}_{}_{}",
        req.document_id, req.now_epoch_secs, short_nonce
    );
    records.save_run(&RuntimeRunRecord {
        run_id: new_run_id.clone(),
        document_id: req.document_id.to_string(),
        kind: "architecture_findings".to_string(),
        status: status.to_string(),
        engine_version: req.bundle.review.engine_version.clone(),
        document_revision: req.document_revision,
        fingerprint: req.topology_fingerprint.to_string(),
        artifact: json!({
            "ruleset_version": req.bundle.review.ruleset_version,
            "ruleset_hash": req.bundle.review.ruleset_hash,
            "summary": req.bundle.review.summary,
            "guardrail_passed": req.bundle.review.guardrail_passed,
            "budget": budget_val,
            "effective_budget": eff_budget_val,
            "strict": req.strict,
            "include_not_applicable": req.include_not_applicable,
            "page_id": page_val,
            "waived_count": req.bundle.review.summary.waived_count,
            "expired_waivers_count": req.bundle.review.summary.expired_waivers_count,
        }),
        created_at_epoch_secs: req.now_epoch_secs,
        expires_at_epoch_secs: None,
    })?;
    Ok((new_run_id, false))
}
