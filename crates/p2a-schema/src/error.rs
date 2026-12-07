use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable machine-readable error and warning codes for `p2a-schema`.
pub mod error_codes {
    pub const PARSE_YAML_FAILED: &str = "SCHEMA_PARSE_YAML_FAILED";
    pub const PARSE_JSON_FAILED: &str = "SCHEMA_PARSE_JSON_FAILED";
    pub const UNSUPPORTED_FUTURE_VERSION: &str = "SCHEMA_UNSUPPORTED_FUTURE_VERSION";
    pub const UNSUPPORTED_FUTURE_SPEC_REVISION: &str = "SCHEMA_UNSUPPORTED_FUTURE_SPEC_REVISION";
    pub const INVALID_SCHEMA_VERSION: &str = "SCHEMA_INVALID_VERSION";
    pub const DOCUMENT_LIMIT_EXCEEDED: &str = "SCHEMA_DOCUMENT_LIMIT_EXCEEDED";
    pub const NESTING_DEPTH_EXCEEDED: &str = "SCHEMA_NESTING_DEPTH_EXCEEDED";
    pub const EMPTY_PAGES: &str = "SCHEMA_EMPTY_PAGES";
    pub const INVALID_ID: &str = "SCHEMA_INVALID_ID";
    pub const DUPLICATE_ID: &str = "SCHEMA_DUPLICATE_ID";
    pub const MISSING_PARENT: &str = "SCHEMA_MISSING_PARENT";
    pub const CONTAINER_CYCLE: &str = "SCHEMA_CONTAINER_CYCLE";
    pub const MISSING_EDGE_ENDPOINT: &str = "SCHEMA_MISSING_EDGE_ENDPOINT";
    pub const MISSING_ANNOTATION_TARGET: &str = "SCHEMA_MISSING_ANNOTATION_TARGET";
    pub const LAYOUT_NON_FINITE_NUMBER: &str = "LAYOUT_NON_FINITE_NUMBER";
    pub const LAYOUT_INVALID_DIMENSIONS: &str = "LAYOUT_INVALID_DIMENSIONS";
    pub const LAYOUT_PORT_OFFSET_OUT_OF_RANGE: &str = "LAYOUT_PORT_OFFSET_OUT_OF_RANGE";
    pub const LAYOUT_ORPHAN_OVERRIDE: &str = "LAYOUT_ORPHAN_OVERRIDE";
    pub const INVALID_EXTENSION_NAMESPACE: &str = "SCHEMA_INVALID_EXTENSION_NAMESPACE";
    pub const UNKNOWN_RESERVED_FIELD: &str = "SCHEMA_UNKNOWN_RESERVED_FIELD";
    pub const FORBIDDEN_SECRET_FIELD: &str = "SECURITY_FORBIDDEN_SECRET_FIELD";
    pub const FORBIDDEN_RUNTIME_METRIC_FIELD: &str = "SCHEMA_FORBIDDEN_RUNTIME_METRIC_FIELD";
    pub const OPAQUE_PROJECTION_PRESERVED: &str = "PROJECTION_OPAQUE_PRESERVED";
    pub const OPAQUE_PAGE_UNPARSED: &str = "PROJECTION_OPAQUE_PAGE_UNPARSED";
    pub const PATCH_TARGET_PAGE_NOT_FOUND: &str = "PATCH_TARGET_PAGE_NOT_FOUND";
    pub const PATCH_CONFLICT_TOPOLOGY: &str = "PATCH_CONFLICT_TOPOLOGY";
    pub const PATCH_CONFLICT_FULL: &str = "PATCH_CONFLICT_FULL";
    pub const PATCH_REQUIRES_APPROVAL: &str = "PATCH_REQUIRES_APPROVAL";
    pub const PATCH_INVALID_OPERATION: &str = "PATCH_INVALID_OPERATION";
    pub const EDGE_DESCRIPTION_TOO_LARGE: &str = "SCHEMA_EDGE_DESCRIPTION_TOO_LARGE";
    pub const WIRE_FORBIDDEN_CONTENT: &str = "AI_WIRE_FORBIDDEN_CONTENT";
}

/// Severity level of a schema or domain validation diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

/// Structured diagnostic with stable code, JSON-like field path, and severity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationIssue {
    pub code: String,
    pub path: String,
    pub severity: Severity,
    pub message: String,
}

impl ValidationIssue {
    pub fn error(
        code: impl Into<String>,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            path: path.into(),
            severity: Severity::Error,
            message: message.into(),
        }
    }

    pub fn warning(
        code: impl Into<String>,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            path: path.into(),
            severity: Severity::Warning,
            message: message.into(),
        }
    }
}

/// Aggregated validation result separating blocking errors from warnings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationReport {
    pub issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    pub fn push(&mut self, issue: ValidationIssue) {
        self.issues.push(issue);
    }

    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues.iter().filter(|i| i.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
    }
}

/// Typed boundary error for `p2a-schema` operations.
#[derive(Debug, Error)]
pub enum SchemaError {
    #[error("[{code}] {message}")]
    Parse { code: &'static str, message: String },

    #[error("[{code}] unsupported future schema_version {found} (max supported: {max_supported})")]
    UnsupportedFutureVersion {
        code: &'static str,
        found: u32,
        max_supported: u32,
    },

    #[error("[{code}] invalid schema_version {found}")]
    InvalidSchemaVersion { code: &'static str, found: u32 },

    #[error("schema validation failed with {} error(s)", .report.errors().count())]
    ValidationFailed { report: ValidationReport },

    #[error("[{code}] serialization failed: {message}")]
    Serialization { code: &'static str, message: String },

    #[error("[{code}] patch rejected: {message}")]
    PatchRejected { code: &'static str, message: String },
}

impl SchemaError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Parse { code, .. }
            | Self::UnsupportedFutureVersion { code, .. }
            | Self::InvalidSchemaVersion { code, .. }
            | Self::Serialization { code, .. }
            | Self::PatchRejected { code, .. } => code,
            Self::ValidationFailed { .. } => "SCHEMA_VALIDATION_FAILED",
        }
    }

    pub fn is_retryable(&self) -> bool {
        false
    }
}
