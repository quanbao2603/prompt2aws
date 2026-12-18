//! Single Composition Root (`AppContainer`) assembling `Arc<AppServices>` (`AGENTS.md` §16.0, `P0-6`, `P1-7`).
//!
//! All outbound adapters (`SqliteRepository`, `WorkspaceProjectStore`, `FsIconAssetResolver`,
//! `OfficialCatalogSyncAdapter`, `PersistentModelProfileStore`, `DefaultAiProviderFactory`,
//! `DefaultAiProviderProbe`, `DefaultCloudDiscoveryFactory`, `ApprovalTokenGuard`, `SecretStore`)
//! are wired ONCE here and injected into inbound entrypoints strictly as `Arc<AppServices>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_application::AppServices;
use p2a_persistence::{
    FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager, SqliteRepository,
    WorkspaceProjectStore, WorkspaceWriteLock,
};
use p2a_ports::{
    AuditLogPort, ChatHistoryRepository, DocumentReadPort, DocumentWritePort,
    DriftIntentRepository, EntropySourcePort, HistoryCursorPort, ModelProfileMetadataRepository,
    PricingQuoteCachePort, ProposalLifecyclePort, ProposalQueryPort, RuntimeRunStore,
    VersionSnapshotPort, WorkspaceLeasePort, WorkspaceWatermarkPort,
};
use p2a_security::{
    load_or_create_workspace_approval_guard_with_entropy, new_random_approval_guard_with_entropy,
    ApprovalTokenGuard, OsEntropySource, OutboundNetPolicy,
};

use crate::config::P2aConfig;
use crate::container_shared::{
    assemble_shared_app_services, SharedAssemblyParams, SharedContainerRepos,
};
use crate::wiring::InfraError;

/// Bounded workspace-relative atomic file writer closure injected into inbound entrypoints.
pub type WorkspaceBytesWriter = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

/// Configuration controlling how `AppContainer::build` wires persistence, catalog, and policies.
#[derive(Debug, Clone)]
pub struct AppContainerConfig {
    pub config: P2aConfig,
    /// Optional explicit path to a sandboxed `terraform` / `tofu` binary for `IacCliValidatorPort`.
    pub iac_cli_binary: Option<PathBuf>,
    /// Optional explicit SSRF outbound network policy override (for offline loopback tests only).
    pub outbound_net_policy_override: Option<OutboundNetPolicy>,
    /// Uses an ephemeral in-memory SQLite database instead of `config.db_path`.
    pub use_in_memory_db: bool,
    /// Forces embedded metadata-only catalog snapshot without probing local `~/.prompt2aws/icons`.
    pub use_embedded_catalog_only: bool,
    /// Uses `EnvSecretStore` instead of OS Keyring + Env layered secret store (useful for headless tests).
    pub disable_os_keyring: bool,
}

impl Default for AppContainerConfig {
    fn default() -> Self {
        Self::from_p2a_config(P2aConfig::default())
    }
}

impl AppContainerConfig {
    pub fn from_p2a_config(config: P2aConfig) -> Self {
        Self {
            config,
            iac_cli_binary: None,
            outbound_net_policy_override: None,
            use_in_memory_db: false,
            use_embedded_catalog_only: false,
            disable_os_keyring: false,
        }
    }

    pub fn in_memory(workspace_dir: PathBuf) -> Self {
        Self {
            config: P2aConfig {
                workspace_dir,
                ..Default::default()
            },
            iac_cli_binary: None,
            outbound_net_policy_override: None,
            use_in_memory_db: true,
            use_embedded_catalog_only: true,
            disable_os_keyring: true,
        }
    }
}

/// Single Hexagonal Composition Root constructed once at application startup (`main.rs`).
pub struct AppContainer {
    pub config: P2aConfig,
    pub services: Arc<AppServices>,
    pub(crate) workspace_fs: WorkspaceProjectStore,
    pub catalog_root: Arc<RwLock<Option<PathBuf>>>,
    outbound_net_policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for AppContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppContainer")
            .field("config", &self.config)
            .field("services", &self.services)
            .finish()
    }
}

impl AppContainer {
    /// Builds the full wired `AppContainer` and its shared `Arc<AppServices>` aggregate.
    pub fn build(container_cfg: AppContainerConfig) -> Result<Self, InfraError> {
        let config = container_cfg.config;
        let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
        let repo = if container_cfg.use_in_memory_db {
            SqliteRepository::open_in_memory()?
        } else {
            SqliteRepository::open(&config.db_path)?
        };
        let workspace_fs =
            WorkspaceProjectStore::with_entropy(&config.workspace_dir, Arc::clone(&entropy))?;

        let token_guard: Arc<ApprovalTokenGuard> = if container_cfg.use_in_memory_db {
            Arc::new(new_random_approval_guard_with_entropy(entropy.as_ref())?)
        } else {
            let state_dir = config
                .db_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| config.workspace_dir.join(".prompt2aws"));
            Arc::new(load_or_create_workspace_approval_guard_with_entropy(
                &state_dir.join(".approval_hmac_key"),
                entropy.as_ref(),
            )?)
        };

        let workspace_lease: Arc<dyn WorkspaceLeasePort> = if container_cfg.use_in_memory_db {
            Arc::new(InMemoryWorkspaceLeaseManager::with_entropy(Arc::clone(
                &entropy,
            )))
        } else {
            Arc::new(FileWorkspaceLeaseManager::with_entropy(
                compute_write_lock_path(&config.db_path, &config.workspace_dir),
                Arc::clone(&entropy),
            ))
        };

        let docs_repo = Arc::new(repo.documents());
        let proposals_repo = Arc::new(repo.proposals());
        let repos = SharedContainerRepos {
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
            pricing_quote_cache: Some(
                Arc::new(repo.pricing_cache()) as Arc<dyn PricingQuoteCachePort>
            ),
            watermark: Some(Arc::new(repo.watermark()) as Arc<dyn WorkspaceWatermarkPort>),
        };

        let assembled = assemble_shared_app_services(SharedAssemblyParams {
            config: &config,
            iac_cli_binary: container_cfg.iac_cli_binary.as_deref(),
            outbound_net_policy_override: container_cfg.outbound_net_policy_override,
            use_embedded_catalog_only: container_cfg.use_embedded_catalog_only,
            disable_os_keyring: container_cfg.disable_os_keyring,
            read_only_mode: false,
            repos,
            workspace_fs: Some(&workspace_fs),
            workspace_lease,
            token_guard,
            entropy: Arc::clone(&entropy),
        })?;

        Ok(Self {
            config,
            services: assembled.services,
            workspace_fs,
            catalog_root: assembled.catalog_root,
            outbound_net_policy_override: assembled.outbound_net_policy_override,
            entropy,
        })
    }

    /// Builds a self-contained in-memory `AppContainer` backed by SQLite `:memory:`,
    /// embedded catalog snapshot, ephemeral CSPRNG HMAC key, and `std::env::temp_dir()`.
    pub fn in_memory() -> Result<Self, InfraError> {
        Self::in_memory_with_workspace(&std::env::temp_dir())
    }

    /// Builds an in-memory `AppContainer` scoped to an explicit `workspace_dir`.
    pub fn in_memory_with_workspace(workspace_dir: &Path) -> Result<Self, InfraError> {
        Self::build(AppContainerConfig::in_memory(workspace_dir.to_path_buf()))
    }

    /// Returns a cloned handle to the single shared `Arc<AppServices>` aggregate.
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    /// Returns the workspace root directory without exposing concrete `WorkspaceProjectStore`.
    pub fn workspace_root(&self) -> &Path {
        self.workspace_fs.root()
    }

    /// Returns a bounded atomic file writer closure scoped to this workspace root.
    pub fn workspace_bytes_writer(&self) -> WorkspaceBytesWriter {
        let store = self.workspace_fs.clone();
        Arc::new(move |rel, bytes| {
            store
                .write_bytes_atomic(rel, bytes)
                .map_err(|e| e.to_string())
        })
    }

    /// Atomically writes `bytes` to `rel` strictly scoped inside `root` without exposing `WorkspaceProjectStore`.
    pub fn write_scoped_bytes_atomic(
        root: &Path,
        rel: &Path,
        bytes: &[u8],
    ) -> Result<PathBuf, InfraError> {
        let store = WorkspaceProjectStore::new(root)?;
        Ok(store.write_bytes_atomic(rel, bytes)?)
    }

    /// Atomically stages and commits a multi-file directory bundle strictly scoped inside `root`.
    pub fn write_scoped_directory_staged(
        root: &Path,
        rel: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), InfraError> {
        let store = WorkspaceProjectStore::new(root)?;
        Ok(store.write_directory_staged(rel, files)?)
    }

    /// Configures an explicit outbound SSRF policy override shared by both AI factory and probe
    /// (intended exclusively for offline loopback contract tests).
    pub fn set_outbound_net_policy_override(&self, policy: Option<OutboundNetPolicy>) {
        let mut guard = self
            .outbound_net_policy_override
            .write()
            .unwrap_or_else(|p| p.into_inner());
        *guard = policy;
    }

    /// Reads the active outbound SSRF policy override, if configured.
    pub fn outbound_net_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.outbound_net_policy_override
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Returns the workspace-scoped path of the cross-process single-writer lock file.
    pub fn write_lock_path(&self) -> PathBuf {
        compute_write_lock_path(&self.config.db_path, &self.config.workspace_dir)
    }

    /// Acquires the cross-process RAII single-writer lease lock (`WorkspaceWriteLock`) for
    /// coordinating CLI, Web Server, and MCP mutations against the same workspace (`P1-5`).
    pub fn acquire_write_lock(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceWriteLock, InfraError> {
        Ok(WorkspaceWriteLock::acquire_with_entropy(
            &self.write_lock_path(),
            owner,
            now_epoch_secs,
            lease_ttl_secs,
            self.entropy.as_ref(),
        )?)
    }

    /// Atomically stages and commits a multi-file directory bundle (e.g., generated Terraform
    /// `.tf` files) under `workspace_dir` with rollback on failure (`P1-5`).
    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), InfraError> {
        Ok(self
            .workspace_fs
            .write_directory_staged(target_dir, files)?)
    }
}

fn compute_write_lock_path(db_path: &Path, workspace_dir: &Path) -> PathBuf {
    let state_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_dir.join(".prompt2aws"));
    state_dir.join(".workspace_write.lock")
}
