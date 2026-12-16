//! Raw runtime run & proposal lifecycle record CRUD, keyset sync summaries, and retention cleanup.

use std::sync::Arc;

use p2a_ports::{
    ProposalLifecyclePort, ProposalQueryPort, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary,
    WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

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
