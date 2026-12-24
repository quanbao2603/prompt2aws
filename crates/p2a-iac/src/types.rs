//! Public data types for IaC bundle generation, multi-format import, and diagnostics.

use std::collections::BTreeMap;

use p2a_schema::ValidationReport;
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::iac_error_codes;

/// Optional user overrides applied during deterministic IaC emission (never breaks baseline when empty).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacEmitOverrides {
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub provider_version: Option<String>,
    #[serde(default)]
    pub include_default_tags: bool,
    #[serde(default)]
    pub extra_tags: BTreeMap<String, String>,
}

impl IacEmitOverrides {
    /// Returns `true` when no override field is populated.
    pub fn is_empty(&self) -> bool {
        self.project_name.as_deref().is_none_or(str::is_empty)
            && self.region.as_deref().is_none_or(str::is_empty)
            && self.environment.as_deref().is_none_or(str::is_empty)
            && self.provider_version.as_deref().is_none_or(str::is_empty)
            && !self.include_default_tags
            && self.extra_tags.is_empty()
    }

    /// Sanitizes, redacts, trims, and bounds every override field before emitting files.
    pub fn sanitized(&self) -> Self {
        let clean = |opt: &Option<String>, max: usize| -> Option<String> {
            let raw = opt.as_deref()?.trim();
            if raw.is_empty() {
                return None;
            }
            let redacted = redact_untrusted_text(raw);
            let trimmed = redacted.trim();
            if trimmed.is_empty() {
                return None;
            }
            Some(trimmed.chars().take(max).collect())
        };
        let mut extra_tags = BTreeMap::new();
        for (k, v) in self.extra_tags.iter().take(16) {
            let ck = redact_untrusted_text(k.trim());
            let cv = redact_untrusted_text(v.trim());
            let ck = ck.trim();
            let cv = cv.trim();
            if !ck.is_empty()
                && !cv.is_empty()
                && ck.chars().count() <= 64
                && cv.chars().count() <= 128
            {
                extra_tags.insert(ck.to_string(), cv.to_string());
            }
        }
        Self {
            project_name: clean(&self.project_name, 128),
            region: clean(&self.region, 64),
            environment: clean(&self.environment, 64),
            provider_version: clean(&self.provider_version, 64),
            include_default_tags: self.include_default_tags,
            extra_tags,
        }
    }

    /// Returns `true` when generic AWS default tags should be emitted.
    pub fn has_tag_overrides(&self) -> bool {
        self.include_default_tags || self.environment.is_some() || !self.extra_tags.is_empty()
    }
}

/// Redacts any secret sentinel that may appear in untrusted diagram labels or descriptions.
pub(crate) fn redact_untrusted_text(raw: &str) -> String {
    let (clean, _) = Redactor::new().redact_text(raw);
    clean
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IacWarning {
    pub code: String,
    pub element_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacProvenance {
    pub generator_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub catalog_content_hash: String,
}

/// Target Infrastructure-as-Code output format for [`crate::generate_iac_bundle`] and [`crate::IacRegistry`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IacTargetFormat {
    #[default]
    Terraform,
    CloudFormation,
    CdkTypeScript,
}

/// Source Infrastructure-as-Code format kind supported by [`crate::IacFormatImporter`] and [`crate::IacRegistry`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IacSourceKind {
    TerraformHcl,
    TerraformJson,
    CloudFormation,
}

impl IacSourceKind {
    /// Stable snake_case identifier for this source format.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TerraformHcl => "terraform_hcl",
            Self::TerraformJson => "terraform_json",
            Self::CloudFormation => "cloudformation",
        }
    }
}

/// Single in-memory Infrastructure-as-Code source file passed to [`crate::IacFormatImporter`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacSourceFile {
    pub path: String,
    pub content: String,
}

impl IacSourceFile {
    /// Constructs a new [`IacSourceFile`] from a relative path and source contents.
    pub fn new(path: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
        }
    }
}

/// Deterministic offline IaC preview bundle (always `requires_approval = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacBundle {
    pub provenance: IacProvenance,
    pub files: BTreeMap<String, String>,
    pub mapped_resources: Vec<String>,
    pub unmapped_ids: Vec<String>,
    pub warnings: Vec<IacWarning>,
    pub requires_approval: bool,
}

/// Transitional alias kept for downstream crates until Wave S3-B/S4 updates all `TerraformBundle` call sites.
pub type TerraformBundle = IacBundle;

#[derive(Debug, Error)]
pub enum IacError {
    #[error("[IAC_VALIDATION_BLOCKED] validation blocked Terraform generation with {} error(s)", report.errors().count())]
    ValidationBlocked { report: ValidationReport },

    #[error("[IAC_SECRET_HYGIENE_BLOCKED] plaintext secret detected in {location}; use secret references or variables without defaults")]
    SecretDetected { location: String },

    #[error("[IAC_DEPENDENCY_CYCLE] circular iac_dependency detected involving: {cycle_nodes}")]
    DependencyCycle { cycle_nodes: String },

    #[error("[IAC_PAGE_NOT_FOUND] page '{page_id}' not found")]
    PageNotFound { page_id: String },

    #[error("[IAC_INVALID_INPUT] {reason}")]
    InvalidInput { reason: String },

    #[error("[IAC_PARSE_ERROR] failed to parse {format}: {reason}")]
    ParseError {
        format: &'static str,
        reason: String,
    },

    #[error("[IAC_LIMIT_EXCEEDED] IaC limit '{limit}' exceeded ({actual} > {max})")]
    LimitExceeded {
        limit: &'static str,
        actual: usize,
        max: usize,
    },

    #[error("[IAC_INTERNAL] {message}")]
    Internal { message: String },
}

impl IacError {
    /// Stable machine-readable error code (`AGENTS.md` §11).
    pub const fn code(&self) -> &'static str {
        use iac_error_codes as c;
        match self {
            Self::ValidationBlocked { .. } => c::VALIDATION_BLOCKED,
            Self::SecretDetected { .. } => c::SECRET_HYGIENE_BLOCKED,
            Self::DependencyCycle { .. } => c::DEPENDENCY_CYCLE,
            Self::PageNotFound { .. } => c::PAGE_NOT_FOUND,
            Self::InvalidInput { .. } => c::INVALID_INPUT,
            Self::ParseError { .. } => c::PARSE_ERROR,
            Self::LimitExceeded { .. } => c::LIMIT_EXCEEDED,
            Self::Internal { .. } => c::INTERNAL,
        }
    }

    /// Whether retrying the same pure offline IaC operation without changing inputs may succeed.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
