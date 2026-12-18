//! Zero-write `read-existing` composition path (`AppContainer::build_read_existing`, `SPEC.md §3.4`).
//!
//! Guarantees zero `fs::create_dir_all`, zero SQLite migrations, zero `.approval_hmac_key`
//! creation, and zero icon cache writes while preserving live WAL commit visibility.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_application::AppServices;
use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, WorkspaceProjectStore,
    CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    AuditLogPort, ChatHistoryRepository, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EntropySourcePort, HistoryCursorPort, ModelProfileMetadataRepository,
    ProposalLifecyclePort, ProposalQueryPort, RuntimeRunStore, VersionSnapshotPort,
    WorkspaceLeasePort, WorkspaceWatermarkPort,
};
use p2a_security::{new_random_approval_guard_with_entropy, ApprovalTokenGuard, OsEntropySource};

use crate::config::P2aConfig;
use crate::container::{AppContainer, AppContainerConfig};
use crate::container_shared::{
    assemble_shared_app_services, SharedAssemblyParams, SharedContainerRepos,
};
use crate::read_existing_repo::{ReadExistingFallbackRepo, ReadOnlyWorkspaceLeaseManager};
use crate::wiring::InfraError;

/// Schema readiness state reported by `AppContainer::build_read_existing` (`SPEC.md §3.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadExistingDbState {
    Ready { version: i64 },
    NotInitialized,
    MigrationRequired { current: i64, expected: i64 },
    FutureMigration { current: i64, expected: i64 },
}

/// Read-only infrastructure container constructed by `AppContainer::build_read_existing`.
pub struct ReadExistingContainer {
    pub config: P2aConfig,
    pub db_state: ReadExistingDbState,
    pub services: Arc<AppServices>,
    pub(crate) workspace_fs: Option<WorkspaceProjectStore>,
    pub catalog_root: Arc<RwLock<Option<PathBuf>>>,
}

impl std::fmt::Debug for ReadExistingContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadExistingContainer")
            .field("config", &self.config)
            .field("db_state", &self.db_state)
            .finish()
    }
}

impl ReadExistingContainer {
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    pub fn db_state(&self) -> &ReadExistingDbState {
        &self.db_state
    }

    pub fn is_db_ready(&self) -> bool {
        matches!(self.db_state, ReadExistingDbState::Ready { .. })
    }

    pub fn workspace_root(&self) -> Option<&Path> {
        self.workspace_fs.as_ref().map(WorkspaceProjectStore::root)
    }
}

impl AppContainer {
    /// Builds a zero-write `ReadExistingContainer` without creating directories, DB files,
    /// HMAC keys, or icon caches, and without running SQLite migrations (`SPEC.md §3.4`).
    pub fn build_read_existing(
        container_cfg: AppContainerConfig,
    ) -> Result<ReadExistingContainer, InfraError> {
        let config = container_cfg.config;
        let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
        let (db_state, repos) =
            open_read_existing_repos(&config.db_path, container_cfg.use_in_memory_db)?;

        let workspace_fs = if config.workspace_dir.is_dir() {
            Some(WorkspaceProjectStore::open_existing_with_entropy(
                &config.workspace_dir,
                Arc::clone(&entropy),
            )?)
        } else {
            None
        };

        let token_guard: Arc<ApprovalTokenGuard> =
            Arc::new(new_random_approval_guard_with_entropy(entropy.as_ref())?);
        let workspace_lease: Arc<dyn WorkspaceLeasePort> = Arc::new(ReadOnlyWorkspaceLeaseManager);

        let assembled = assemble_shared_app_services(SharedAssemblyParams {
            config: &config,
            iac_cli_binary: container_cfg.iac_cli_binary.as_deref(),
            outbound_net_policy_override: container_cfg.outbound_net_policy_override,
            use_embedded_catalog_only: container_cfg.use_embedded_catalog_only,
            disable_os_keyring: container_cfg.disable_os_keyring,
            read_only_mode: true,
            repos,
            workspace_fs: workspace_fs.as_ref(),
            workspace_lease,
            token_guard,
            entropy,
        })?;

        Ok(ReadExistingContainer {
            config,
            db_state,
            services: assembled.services,
            workspace_fs,
            catalog_root: assembled.catalog_root,
        })
    }
}

fn open_read_existing_repos(
    db_path: &Path,
    use_in_memory_db: bool,
) -> Result<(ReadExistingDbState, SharedContainerRepos), InfraError> {
    if use_in_memory_db {
        let repo = SqliteRepository::open_in_memory()?;
        return Ok((
            ReadExistingDbState::Ready {
                version: CURRENT_DB_MIGRATION_VERSION,
            },
            repos_from_sqlite(&repo),
        ));
    }
    if !db_path.is_file() {
        let stub = Arc::new(ReadExistingFallbackRepo::not_initialized());
        return Ok((ReadExistingDbState::NotInitialized, repos_from_stub(stub)));
    }
    match SqliteRepository::open_read_existing(db_path) {
        Ok(repo) => Ok((
            ReadExistingDbState::Ready {
                version: CURRENT_DB_MIGRATION_VERSION,
            },
            repos_from_sqlite(&repo),
        )),
        Err(PersistenceError::Coded { code, .. })
            if code == persistence_error_codes::MIGRATION_REQUIRED =>
        {
            let current = SqliteRepository::probe_schema_version_read_only(db_path).unwrap_or(0);
            let stub = Arc::new(ReadExistingFallbackRepo::migration_required(current));
            Ok((
                ReadExistingDbState::MigrationRequired {
                    current,
                    expected: CURRENT_DB_MIGRATION_VERSION,
                },
                repos_from_stub(stub),
            ))
        }
        Err(PersistenceError::Coded { code, .. })
            if code == persistence_error_codes::FUTURE_MIGRATION =>
        {
            let current = SqliteRepository::probe_schema_version_read_only(db_path)
                .unwrap_or(CURRENT_DB_MIGRATION_VERSION + 1);
            let stub = Arc::new(ReadExistingFallbackRepo::future_migration(current));
            Ok((
                ReadExistingDbState::FutureMigration {
                    current,
                    expected: CURRENT_DB_MIGRATION_VERSION,
                },
                repos_from_stub(stub),
            ))
        }
        Err(err) => Err(InfraError::Persistence(err)),
    }
}

fn repos_from_sqlite(repo: &SqliteRepository) -> SharedContainerRepos {
    let docs_repo = Arc::new(repo.documents());
    let proposals_repo = Arc::new(repo.proposals());
    SharedContainerRepos {
        doc_reads: Arc::clone(&docs_repo) as Arc<dyn DocumentReadPort>,
        doc_writes: Arc::clone(&docs_repo) as Arc<dyn DocumentWritePort>,
        history_cursor: docs_repo as Arc<dyn HistoryCursorPort>,
        versions: Arc::new(repo.versions()) as Arc<dyn VersionSnapshotPort>,
        audit: Arc::new(repo.audit()) as Arc<dyn AuditLogPort>,
        chat_history: Arc::new(repo.chat()) as Arc<dyn ChatHistoryRepository>,
        run_store: Arc::clone(&proposals_repo) as Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc::clone(&proposals_repo) as Arc<dyn ProposalLifecyclePort>,
        proposal_queries: proposals_repo as Arc<dyn ProposalQueryPort>,
        drift_intents: Arc::new(repo.drift_intents()) as Arc<dyn DriftIntentRepository>,
        model_metadata_repo: Arc::new(repo.model_profiles())
            as Arc<dyn ModelProfileMetadataRepository>,
        pricing_quote_cache: None,
        watermark: Some(Arc::new(repo.watermark()) as Arc<dyn WorkspaceWatermarkPort>),
    }
}

fn repos_from_stub(stub: Arc<ReadExistingFallbackRepo>) -> SharedContainerRepos {
    SharedContainerRepos {
        doc_reads: Arc::clone(&stub) as Arc<dyn DocumentReadPort>,
        doc_writes: Arc::clone(&stub) as Arc<dyn DocumentWritePort>,
        history_cursor: Arc::clone(&stub) as Arc<dyn HistoryCursorPort>,
        versions: Arc::clone(&stub) as Arc<dyn VersionSnapshotPort>,
        audit: Arc::clone(&stub) as Arc<dyn AuditLogPort>,
        chat_history: Arc::clone(&stub) as Arc<dyn ChatHistoryRepository>,
        run_store: Arc::clone(&stub) as Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc::clone(&stub) as Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc::clone(&stub) as Arc<dyn ProposalQueryPort>,
        drift_intents: Arc::clone(&stub) as Arc<dyn DriftIntentRepository>,
        model_metadata_repo: Arc::clone(&stub) as Arc<dyn ModelProfileMetadataRepository>,
        pricing_quote_cache: None,
        watermark: None,
    }
}
