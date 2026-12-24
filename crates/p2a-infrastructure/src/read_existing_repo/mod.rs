//! Read-only fallback repository & catalog/workspace guards for `read-existing` mode (`SPEC.md §3.4`).

mod fallback_core_repos;
mod readonly_guards;

use p2a_persistence::CURRENT_DB_MIGRATION_VERSION;
use p2a_ports::{
    AuditEventRecord, DriftIntentRepository, DriftSyncIntentRecord, PortError,
    ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort, ProposalRecord,
    ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec, RuntimeRunRecord, RuntimeRunStore,
    RuntimeRunSyncSummary,
};

pub(crate) use readonly_guards::{
    MissingWorkspaceIacGuard, ReadOnlyCatalogSyncGuard, ReadOnlyRuntimeDescriptorGuard,
    ReadOnlyWaiverGuard, ReadOnlyWorkspaceLeaseManager,
};

enum FallbackMode {
    NotInitialized,
    MigrationRequired { current: i64 },
    FutureMigration { current: i64 },
}

pub(crate) struct ReadExistingFallbackRepo {
    mode: FallbackMode,
}

impl ReadExistingFallbackRepo {
    pub(crate) fn not_initialized() -> Self {
        Self {
            mode: FallbackMode::NotInitialized,
        }
    }

    pub(crate) fn migration_required(current: i64) -> Self {
        Self {
            mode: FallbackMode::MigrationRequired { current },
        }
    }

    pub(crate) fn future_migration(current: i64) -> Self {
        Self {
            mode: FallbackMode::FutureMigration { current },
        }
    }

    pub(super) fn read_err(&self) -> Option<PortError> {
        match self.mode {
            FallbackMode::NotInitialized => None,
            FallbackMode::MigrationRequired { current } => Some(PortError::migration_required(
                format!(
                    "database schema version {current} requires migration to v{CURRENT_DB_MIGRATION_VERSION}"
                ),
            )),
            FallbackMode::FutureMigration { current } => Some(PortError::migration_required(
                format!(
                    "PERSISTENCE_FUTURE_MIGRATION: database schema version {current} is newer than v{CURRENT_DB_MIGRATION_VERSION}"
                ),
            )),
        }
    }

    pub(super) fn write_err(&self) -> PortError {
        self.read_err().unwrap_or_else(|| {
            PortError::policy_denied("persistence writes are disabled in read-existing mode")
        })
    }
}

impl RuntimeRunStore for ReadExistingFallbackRepo {
    fn save_run(&self, _run: &RuntimeRunRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn get_run(&self, _run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn list_runs(
        &self,
        _document_id: &str,
        _kind: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn purge_expired_runs(&self, _now_epoch_secs: u64) -> Result<usize, PortError> {
        Err(self.write_err())
    }

    fn list_run_sync_summaries(
        &self,
        _kind: &str,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }
}

impl ProposalLifecyclePort for ReadExistingFallbackRepo {
    fn save_proposal(&self, _record: &ProposalRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn get_proposal(&self, _run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn transition_run_cas(
        &self,
        _update: p2a_ports::RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        Err(self.write_err())
    }

    fn get_terminal_receipt(
        &self,
        _run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn purge_expired_with_retention(
        &self,
        _now_epoch_secs: u64,
        _retention_secs: u64,
    ) -> Result<usize, PortError> {
        Err(self.write_err())
    }
}

impl ProposalQueryPort for ReadExistingFallbackRepo {
    fn query_proposals_paged(
        &self,
        _filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok((Vec::new(), None))
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        _kinds: &[&str],
        _cursor: Option<&str>,
        _limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok((Vec::new(), None))
    }
}

impl DriftIntentRepository for ReadExistingFallbackRepo {
    fn save_drift_intent(&self, _intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn update_drift_intent_state(
        &self,
        _intent_id: &str,
        _expected_state: &str,
        _new_state: &str,
        _updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        Err(self.write_err())
    }

    fn list_pending_drift_intents(
        &self,
        _limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(Vec::new())
    }

    fn get_drift_intent(
        &self,
        _intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        if let Some(err) = self.read_err() {
            return Err(err);
        }
        Ok(None)
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        _intent_id: &str,
        _expected_intent_state: &str,
        _run_cas: RunCasSpec<'_>,
        _audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        Err(self.write_err())
    }
}
