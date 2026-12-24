use thiserror::Error;

pub mod catalog_error_codes {
    pub const PARSE_CATALOG_JSON: &str = "CATALOG_PARSE_JSON_FAILED";
    pub const PARSE_RULES_YAML: &str = "CATALOG_PARSE_RULES_YAML_FAILED";
    pub const ARCHIVE_INVALID: &str = "CATALOG_ARCHIVE_INVALID";
    pub const PATH_TRAVERSAL: &str = "CATALOG_ARCHIVE_PATH_TRAVERSAL";
    pub const ZIP_BOMB_LIMIT: &str = "CATALOG_ARCHIVE_SIZE_LIMIT";
    pub const DUPLICATE_ENTRY_ID: &str = "CATALOG_DUPLICATE_ENTRY_ID";
    pub const HASH_MISMATCH: &str = "CATALOG_CONTENT_HASH_MISMATCH";
    pub const SCHEMA_VERSION_UNSUPPORTED: &str = "CATALOG_SCHEMA_VERSION_UNSUPPORTED";
    pub const SERIALIZATION_FAILED: &str = "CATALOG_SERIALIZATION_FAILED";
}

#[derive(Debug, Clone, Error)]
pub enum CatalogError {
    #[error("[{code}] {message}")]
    Parse { code: &'static str, message: String },

    #[error("[{code}] archive rejected: {message}")]
    Archive { code: &'static str, message: String },

    #[error("[{code}] duplicate catalog entry_id '{entry_id}'")]
    DuplicateEntryId {
        code: &'static str,
        entry_id: String,
    },

    #[error("[{code}] content hash mismatch (expected {expected}, computed {computed})")]
    HashMismatch {
        code: &'static str,
        expected: String,
        computed: String,
    },

    #[error("[{code}] unsupported catalog schema_version {found}")]
    UnsupportedSchemaVersion { code: &'static str, found: u32 },
}

impl CatalogError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Parse { code, .. }
            | Self::Archive { code, .. }
            | Self::DuplicateEntryId { code, .. }
            | Self::HashMismatch { code, .. }
            | Self::UnsupportedSchemaVersion { code, .. } => code,
        }
    }

    pub fn is_retryable(&self) -> bool {
        false
    }
}
