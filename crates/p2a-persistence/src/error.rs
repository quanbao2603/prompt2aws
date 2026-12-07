//! Typed persistence errors (`PERSISTENCE_*` codes, `AGENTS.md` §11).

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};
use thiserror::Error;

pub mod persistence_error_codes {
    pub const DB_OPEN_FAILED: &str = "PERSISTENCE_DB_OPEN_FAILED";
    pub const MIGRATION_FAILED: &str = "PERSISTENCE_MIGRATION_FAILED";
    pub const MIGRATION_REQUIRED: &str = "PERSISTENCE_MIGRATION_REQUIRED";
    pub const FUTURE_MIGRATION: &str = "PERSISTENCE_FUTURE_MIGRATION";
    pub const CONFLICT: &str = "PERSISTENCE_CONFLICT";
    pub const NOT_FOUND: &str = "PERSISTENCE_NOT_FOUND";
    pub const PATH_TRAVERSAL: &str = "PERSISTENCE_PATH_TRAVERSAL";
    pub const LOCK_BUSY: &str = "PERSISTENCE_LOCK_BUSY";
    pub const IO_FAILED: &str = "PERSISTENCE_IO_FAILED";
    pub const SERIALIZATION_FAILED: &str = "PERSISTENCE_SERIALIZATION_FAILED";
}

#[derive(Debug, Error)]
pub enum PersistenceError {
    #[error("[{code}] {message}")]
    Coded { code: &'static str, message: String },

    #[error("[PERSISTENCE_DB_OPEN_FAILED] SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

impl PersistenceError {
    pub fn coded(code: &'static str, message: impl Into<String>) -> Self {
        Self::Coded {
            code,
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Coded { code, .. } => code,
            Self::Sqlite(err) => match err {
                rusqlite::Error::SqliteFailure(ffi, _)
                    if ffi.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    persistence_error_codes::CONFLICT
                }
                rusqlite::Error::SqliteFailure(ffi, _)
                    if matches!(
                        ffi.code,
                        rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                    ) =>
                {
                    persistence_error_codes::LOCK_BUSY
                }
                _ => persistence_error_codes::DB_OPEN_FAILED,
            },
        }
    }

    pub fn is_retryable(&self) -> bool {
        self.code() == persistence_error_codes::LOCK_BUSY
    }
}

impl From<PersistenceError> for PortError {
    fn from(err: PersistenceError) -> Self {
        match err.code() {
            persistence_error_codes::CONFLICT => PortError::conflict(err.to_string()),
            persistence_error_codes::NOT_FOUND => PortError::not_found(err.to_string()),
            persistence_error_codes::MIGRATION_REQUIRED => {
                PortError::migration_required(err.to_string())
            }
            persistence_error_codes::PATH_TRAVERSAL => PortError::policy_denied(err.to_string()),
            persistence_error_codes::LOCK_BUSY => PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                err.to_string(),
                true,
            ),
            _ => PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                err.to_string(),
                false,
            ),
        }
    }
}
