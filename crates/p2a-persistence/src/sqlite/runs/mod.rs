//! `RuntimeRunStore`, `ProposalLifecyclePort`, and `ProposalQueryPort` implementations (DB v6, `ADR-023`).

mod mapping;
mod paged_queries;
mod queries;

use p2a_ports::{
    PortError, ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort, ProposalRecord,
    ProposalSyncSummary, ProposalTerminalReceipt, RunStateCasUpdate, RuntimeRunRecord,
    RuntimeRunStore, RuntimeRunSyncSummary,
};

use super::audit::prepare_redacted_audit_row;
use super::SqliteDbHandle;

use mapping::redact_artifact_json;
use paged_queries::{
    query_proposals_paged_impl, query_terminal_receipt_impl, sync_summaries_paged_impl,
};
pub(super) use queries::{
    apply_run_delete_cas_v6, apply_run_status_cas_v6, insert_terminal_receipt_row,
    query_proposal_by_id,
};

/// Caller-configurable proposal kind & status filter options for cleanup and active queries.
///
/// Defaults preserve existing workspace behavior while keeping SQL queries free of
/// hardcoded application proposal kinds or state literals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalCleanupOptions {
    pub protected_proposal_kinds: Vec<String>,
    pub active_statuses: Vec<String>,
    pub terminal_statuses: Vec<String>,
}

impl Default for ProposalCleanupOptions {
    fn default() -> Self {
        Self {
            protected_proposal_kinds: vec![
                "mcp_proposal".to_string(),
                "long_spec_preview".to_string(),
                "mcp_restore_request".to_string(),
                "mcp_delete_request".to_string(),
                "drift_sync_proposal".to_string(),
            ],
            active_statuses: vec![
                "pending_approval".to_string(),
                "approved_by_human".to_string(),
                "expired".to_string(),
            ],
            terminal_statuses: vec![
                "committed".to_string(),
                "applied".to_string(),
                "rejected".to_string(),
            ],
        }
    }
}

/// Narrow SQLite repository implementing [`RuntimeRunStore`], [`ProposalLifecyclePort`],
/// and [`ProposalQueryPort`].
#[derive(Debug, Clone)]
pub struct SqliteProposalRepo {
    db: SqliteDbHandle,
    cleanup_options: ProposalCleanupOptions,
}

impl SqliteProposalRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self {
            db,
            cleanup_options: ProposalCleanupOptions::default(),
        }
    }

    pub fn with_cleanup_options(
        db: SqliteDbHandle,
        cleanup_options: ProposalCleanupOptions,
    ) -> Self {
        Self {
            db,
            cleanup_options,
        }
    }

    /// Parameterized expiry purge allowing explicit caller-supplied proposal kinds and active statuses.
    pub fn purge_expired_runs_filtered(
        &self,
        now_epoch_secs: u64,
        protected_proposal_kinds: &[String],
        purgeable_active_statuses: &[String],
    ) -> Result<usize, PortError> {
        self.db.with_write_conn(|conn| {
            queries::purge_expired_runs_impl(
                conn,
                now_epoch_secs,
                protected_proposal_kinds,
                purgeable_active_statuses,
            )
        })
    }

    /// Parameterized retention purge allowing explicit caller-supplied active and terminal statuses.
    pub fn purge_expired_with_retention_filtered(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
        active_statuses: &[String],
        terminal_statuses: &[String],
    ) -> Result<usize, PortError> {
        self.db.with_immediate_tx(|conn| {
            queries::purge_expired_with_retention_tx(
                conn,
                now_epoch_secs,
                retention_secs,
                active_statuses,
                terminal_statuses,
            )
        })
    }
}

impl RuntimeRunStore for SqliteProposalRepo {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&run.artifact).map_err(PortError::from)?;
        self.db
            .with_write_conn(|conn| queries::save_run_impl(conn, run, &artifact_json))
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        self.db
            .with_read_conn(|conn| queries::get_run_impl(conn, run_id))
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        self.db
            .with_read_conn(|conn| queries::list_runs_impl(conn, document_id, kind, limit))
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        self.purge_expired_runs_filtered(
            now_epoch_secs,
            &self.cleanup_options.protected_proposal_kinds,
            &self.cleanup_options.active_statuses,
        )
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        self.db
            .with_read_conn(|conn| queries::list_run_sync_summaries_impl(conn, kind, limit))
    }
}

impl ProposalLifecyclePort for SqliteProposalRepo {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&record.artifact).map_err(PortError::from)?;
        self.db
            .with_write_conn(|conn| queries::save_proposal_impl(conn, record, &artifact_json))
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        self.db
            .with_read_conn(|conn| query_proposal_by_id(conn, run_id))
    }

    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        let artifact_json = match update.updated_artifact {
            Some(val) => Some(redact_artifact_json(val).map_err(PortError::from)?),
            None => None,
        };
        let prepared_audit = match update.audit_event {
            Some(ev) => Some(prepare_redacted_audit_row(ev).map_err(PortError::from)?),
            None => None,
        };
        self.db.with_immediate_tx(|conn| {
            queries::transition_run_cas_tx(
                conn,
                update,
                artifact_json.as_deref(),
                prepared_audit.as_ref(),
            )
        })
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        self.db
            .with_read_conn(|conn| query_terminal_receipt_impl(conn, run_id))
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, PortError> {
        self.purge_expired_with_retention_filtered(
            now_epoch_secs,
            retention_secs,
            &self.cleanup_options.active_statuses,
            &self.cleanup_options.terminal_statuses,
        )
    }
}

impl ProposalQueryPort for SqliteProposalRepo {
    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        self.db.with_read_conn(|conn| {
            query_proposals_paged_impl(conn, filter, &self.cleanup_options.active_statuses)
        })
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        self.db
            .with_read_conn(|conn| sync_summaries_paged_impl(conn, kinds, cursor, limit))
    }
}
