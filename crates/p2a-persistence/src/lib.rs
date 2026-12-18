//! Local-first SQLite persistence (`SqliteRepository`, narrow per-port repos),
//! model profile stores, and path-safe workspace file/waiver/descriptor stores.

pub mod error;
pub mod iac_fs;
mod iac_fs_path;
pub mod lease_managers;
pub mod lock;
pub mod model_profile;
pub mod project_fs;
pub mod runtime_descriptor_store;
pub mod sqlite;
pub use sqlite as sqlite_repo;
pub mod waiver_store;
pub mod workspace_files;
mod workspace_fs_guard;

pub use error::{persistence_error_codes, PersistenceError};
pub use lock::{
    FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager, WorkspaceWriteLock, WriteLockLease,
};
pub use model_profile::{InMemoryModelProfileStore, PersistentModelProfileStore};
pub use project_fs::WorkspaceProjectStore;
pub use runtime_descriptor_store::WorkspaceRuntimeDescriptorStore;
pub use sqlite::{
    DocumentVersionRecord, ProposalCleanupOptions, SqliteAuditRepo, SqliteChatRepo, SqliteDbHandle,
    SqliteDocumentRepo, SqliteDriftIntentRepo, SqliteModelProfileRepo, SqlitePricingQuoteCacheRepo,
    SqliteProposalRepo, SqliteRepository, SqliteVersionRepo, SqliteWatermarkRepo,
    CURRENT_DB_MIGRATION_VERSION,
};
pub use waiver_store::WorkspaceWaiverRepo;
pub use workspace_files::WorkspaceFileReader;
