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
        self.with_write_conn(|conn| queries::save_run_impl(conn, run, &artifact_json))
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        self.with_read_conn(|conn| queries::get_run_impl(conn, run_id))
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        self.with_read_conn(|conn| queries::list_runs_impl(conn, document_id, kind, limit))
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        self.with_write_conn(|conn| queries::purge_expired_runs_impl(conn, now_epoch_secs))
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        self.with_read_conn(|conn| queries::list_run_sync_summaries_impl(conn, kind, limit))
    }

    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&record.artifact).map_err(PortError::from)?;
        self.with_write_conn(|conn| queries::save_proposal_impl(conn, record, &artifact_json))
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        self.with_read_conn(|conn| query_proposal_by_id(conn, run_id))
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
        self.with_read_conn(|conn| query_proposals_paged_impl(conn, filter))
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        self.with_read_conn(|conn| sync_summaries_paged_impl(conn, kinds, cursor, limit))
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        self.with_read_conn(|conn| query_terminal_receipt_impl(conn, run_id))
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
