//! `RuntimeRunRepository` implementation (DB v6: `PRAGMA foreign_keys = ON`, `state_revision` CAS,
//! strict `INSERT INTO`, and durable `proposal_terminal_receipts` per `ADR-013`).

mod mapping;
mod queries;

use p2a_ports::{
    AuditEventRecord, PortError, ProposalQueryFilter, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RunStateCasUpdate, RuntimeRunRecord, RuntimeRunRepository,
    RuntimeRunSyncSummary,
};

use super::audit::prepare_redacted_audit_row;
use super::runs_queries::{
    query_proposals_paged_impl, query_terminal_receipt_impl, sync_summaries_paged_impl,
};
use super::SqliteRepository;

pub(super) use mapping::map_proposal_row;
use mapping::redact_artifact_json;
pub(super) use queries::{
    apply_run_delete_cas_v6, apply_run_status_cas_v6, insert_terminal_receipt_row,
    query_proposal_by_id,
};

impl RuntimeRunRepository for SqliteRepository {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&run.artifact).map_err(PortError::from)?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::save_run_impl(&guard, run, &artifact_json).map_err(PortError::from)
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::get_run_impl(&guard, run_id).map_err(PortError::from)
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::list_runs_impl(&guard, document_id, kind, limit).map_err(PortError::from)
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::purge_expired_runs_impl(&guard, now_epoch_secs).map_err(PortError::from)
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::list_run_sync_summaries_impl(&guard, kind, limit).map_err(PortError::from)
    }

    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&record.artifact).map_err(PortError::from)?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        queries::save_proposal_impl(&guard, record, &artifact_json).map_err(PortError::from)
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_proposal_by_id(&guard, run_id).map_err(PortError::from)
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
        self.with_immediate_tx(|conn| {
            queries::transition_run_cas_tx(
                conn,
                update,
                artifact_json.as_deref(),
                prepared_audit.as_ref(),
            )
        })
    }

    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_proposals_paged_impl(&guard, filter)
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        sync_summaries_paged_impl(&guard, kinds, cursor, limit)
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_terminal_receipt_impl(&guard, run_id).map_err(PortError::from)
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, PortError> {
        self.with_immediate_tx(|conn| {
            queries::purge_expired_with_retention_tx(conn, now_epoch_secs, retention_secs)
        })
    }
}

#[allow(dead_code)]
fn _assert_audit_record_used(_: &AuditEventRecord) {}
