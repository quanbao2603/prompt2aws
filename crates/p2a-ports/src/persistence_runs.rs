//! Pure runtime-run, unified proposal, terminal receipt, and drift-intent repository ports
//! (`AGENTS.md` §4 & §16.0, `ADR-013`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PortError;
use crate::runtime_workspace::AuditEventRecord;

/// Shared runtime artifact run record (`runtime_runs` table owned by persistence for Phase 7 & 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeRunRecord {
    pub run_id: String,
    pub document_id: String,
    pub kind: String,
    pub document_revision: u64,
    pub fingerprint: String,
    pub engine_version: String,
    pub status: String,
    pub artifact: Value,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// Lightweight summary of a `runtime_runs` row for WAL/inbox polling (never carries `artifact_json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRunSyncSummary {
    pub run_id: String,
    pub document_id: String,
    pub kind: String,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// DB v6 unified proposal record (`runtime_runs` with `target_document_id`, nullable FK `document_id`,
/// and monotonic `state_revision` CAS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalRecord {
    pub run_id: String,
    pub target_document_id: String,
    pub document_id: Option<String>,
    pub is_pre_document_draft: bool,
    pub kind: String,
    pub document_revision: u64,
    pub fingerprint: String,
    pub engine_version: String,
    pub status: String,
    pub state_revision: u64,
    pub artifact: Value,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub updated_at_epoch_secs: Option<u64>,
}

/// DB v6 lightweight sync summary for multi-kind WAL/inbox polling (never carries `artifact_json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalSyncSummary {
    pub run_id: String,
    pub target_document_id: String,
    pub is_pre_document_draft: bool,
    pub kind: String,
    pub status: String,
    pub state_revision: u64,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
}

/// Paged query filter for `RuntimeRunRepository::query_proposals_paged`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalQueryFilter {
    pub document_id: Option<String>,
    pub kinds: Option<Vec<String>>,
    pub statuses: Option<Vec<String>>,
    pub include_terminal: bool,
    pub include_receipts: bool,
    pub cursor: Option<String>,
    pub limit: usize,
}

/// Durable redacted terminal receipt surviving `ON DELETE CASCADE` (`proposal_terminal_receipts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalTerminalReceipt {
    pub run_id: String,
    pub target_document_id: String,
    pub kind: String,
    pub terminal_status: String,
    pub state_revision: u64,
    pub proposer_actor: String,
    pub reviewer_actor: Option<String>,
    pub executor_actor: Option<String>,
    pub summary_redacted: String,
    pub result_metadata_json: Value,
    pub created_at_epoch_secs: u64,
    pub decided_at_epoch_secs: u64,
    pub retain_until_epoch_secs: u64,
}

/// Atomic CAS update descriptor for `RuntimeRunRepository::transition_run_cas`.
#[derive(Debug, Clone)]
pub struct RunStateCasUpdate<'a> {
    pub run_id: &'a str,
    pub expected_status: &'a str,
    pub expected_state_revision: u64,
    pub new_status: &'a str,
    pub updated_artifact: Option<&'a Value>,
    pub now_epoch_secs: u64,
    pub audit_event: Option<&'a AuditEventRecord>,
    pub terminal_receipt: Option<&'a ProposalTerminalReceipt>,
}

/// Atomic `runtime_runs` CAS transition spec paired with document commit/delete transactions (`ADR-013`).
#[derive(Debug, Clone)]
pub struct RunCasSpec<'a> {
    pub run_id: &'a str,
    pub expected_status: &'a str,
    pub expected_state_revision: u64,
    pub new_status: &'a str,
    pub now_epoch_secs: u64,
    pub terminal_receipt: Option<&'a ProposalTerminalReceipt>,
}

/// Durable multi-file drift sync intent record (`drift_sync_intents` table).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriftSyncIntentRecord {
    pub intent_id: String,
    pub proposal_id: String,
    pub document_id: String,
    pub direction: String,
    pub target_rel_path: String,
    pub expected_state_revision: u64,
    pub bundle_manifest_json: Value,
    pub intent_state: String,
    pub created_at_epoch_secs: u64,
    pub updated_at_epoch_secs: u64,
}

/// Out-of-document runtime run execution artifact store (`ADR-023`).
pub trait RuntimeRunStore: Send + Sync {
    /// Persists or updates a runtime run record.
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError>;

    /// Loads a runtime run record by ID.
    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError>;

    /// Lists runtime runs for `document_id`, optionally filtered by `kind`.
    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError>;

    /// Deletes runtime runs whose `expires_at_epoch_secs` is `<= now_epoch_secs` (Refactor R4).
    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError>;

    /// Lists lightweight run summaries by `kind` ordered newest-first, never loading `artifact_json`.
    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError>;
}

/// Governed proposal lifecycle state machine & terminal receipt store (`ADR-013`, `F-R17-11`, `ADR-023`).
pub trait ProposalLifecyclePort: Send + Sync {
    /// Persists a proposal record (`F-R17-11` required).
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError>;

    /// Loads a proposal record by `run_id` (`F-R17-11` required).
    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError>;

    /// Atomically transitions proposal state with optimistic CAS on `state_revision` (`F-R17-11` required).
    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError>;

    /// Loads an immutable terminal execution receipt for `run_id` (`F-R17-11` required).
    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError>;

    /// Purges expired proposal runs honoring terminal retention (`F-R17-11` required).
    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, PortError>;
}

/// Paged read-only queries across proposals and sync summaries (`F-R17-11`, `ADR-023`).
pub trait ProposalQueryPort: Send + Sync {
    /// Queries paged proposal records matching `filter` (`F-R17-11` required).
    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError>;

    /// Lists paged compact proposal sync summaries for `kinds` (`F-R17-11` required).
    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError>;
}

/// Durable intent repository for two-phase filesystem + SQLite `drift_sync` recovery (`ADR-013`).
pub trait DriftIntentRepository: Send + Sync {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError>;
    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError>;
    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError>;
    fn get_drift_intent(&self, intent_id: &str)
        -> Result<Option<DriftSyncIntentRecord>, PortError>;
    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError>;
}
