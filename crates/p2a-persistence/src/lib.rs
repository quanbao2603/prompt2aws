//! Local-first SQLite persistence (`SqliteRepository`) and path-safe workspace file store.

pub mod error;
pub mod iac_fs;
mod iac_fs_path;
pub mod lock;
pub mod project_fs;
pub mod sqlite;
pub use sqlite as sqlite_repo;

pub use error::{persistence_error_codes, PersistenceError};
pub use lock::{
    FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager, WorkspaceWriteLock, WriteLockLease,
};
pub use project_fs::WorkspaceProjectStore;
pub use sqlite::{DocumentVersionRecord, SqliteRepository, CURRENT_DB_MIGRATION_VERSION};
