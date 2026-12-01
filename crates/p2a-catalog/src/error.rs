use thiserror::Error;

/// Stable error codes emitted by `p2a-catalog`.
pub mod catalog_error_codes {
    pub const ARCHIVE_OPEN_FAILED: &str = "CATALOG_ARCHIVE_OPEN_FAILED";
    pub const ARCHIVE_UNSAFE_PATH: &str = "CATALOG_ARCHIVE_UNSAFE_PATH";
    pub const ARCHIVE_LIMIT_EXCEEDED: &str = "CATALOG_ARCHIVE_LIMIT_EXCEEDED";
    pub const ARCHIVE_READ_FAILED: &str = "CATALOG_ARCHIVE_READ_FAILED";
    pub const ARCHIVE_EMPTY: &str = "CATALOG_ARCHIVE_EMPTY";
    pub const DUPLICATE_ENTRY_ID: &str = "CATALOG_DUPLICATE_ENTRY_ID";
    pub const PARSE_CATALOG_FAILED: &str = "CATALOG_PARSE_GENERATED_FAILED";
    pub const PARSE_RULES_FAILED: &str = "CATALOG_PARSE_RULES_FAILED";
    pub const CONTENT_HASH_MISMATCH: &str = "CATALOG_CONTENT_HASH_MISMATCH";
    pub const DISCOVERY_LINK_NOT_FOUND: &str = "CATALOG_DISCOVERY_LINK_NOT_FOUND";
    pub const SERIALIZATION_FAILED: &str = "CATALOG_SERIALIZATION_FAILED";
}

/// Typed boundary error for `p2a-catalog` operations.
#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("[{code}] {message}")]
    ArchiveOpen { code: &'static str, message: String },

    #[error("[{code}] unsafe archive path '{path}': {reason}")]
    UnsafeArchivePath {
        code: &'static str,
        path: String,
        reason: String,
    },

    #[error("[{code}] archive safety limit exceeded: {message}")]
    ArchiveLimitExceeded { code: &'static str, message: String },

    #[error("[{code}] archive entry read failed for '{path}': {message}")]
    ArchiveRead {
        code: &'static str,
        path: String,
        message: String,
    },

    #[error("[{code}] archive produced zero catalog icons")]
    EmptyArchive { code: &'static str },

    #[error("[{code}] duplicate catalog entry_id '{entry_id}'")]
    DuplicateEntryId {
        code: &'static str,
        entry_id: String,
    },

    #[error("[{code}] failed to parse catalog JSON: {message}")]
    ParseCatalog { code: &'static str, message: String },

    #[error("[{code}] failed to parse curated rules YAML: {message}")]
    ParseRules { code: &'static str, message: String },

    #[error("[{code}] content_hash mismatch: expected '{expected}', computed '{actual}'")]
    ContentHashMismatch {
        code: &'static str,
        expected: String,
        actual: String,
    },

    #[error("[{code}] {message}")]
    DiscoveryFailed { code: &'static str, message: String },

    #[error("[{code}] serialization failed: {message}")]
    Serialization { code: &'static str, message: String },
}

impl CatalogError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ArchiveOpen { code, .. }
            | Self::UnsafeArchivePath { code, .. }
            | Self::ArchiveLimitExceeded { code, .. }
            | Self::ArchiveRead { code, .. }
            | Self::EmptyArchive { code }
            | Self::DuplicateEntryId { code, .. }
            | Self::ParseCatalog { code, .. }
            | Self::ParseRules { code, .. }
            | Self::ContentHashMismatch { code, .. }
            | Self::DiscoveryFailed { code, .. }
            | Self::Serialization { code, .. } => code,
        }
    }

    pub fn is_retryable(&self) -> bool {
        false
    }
}
