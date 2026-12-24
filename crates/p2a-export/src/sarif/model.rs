//! SARIF 2.1.0 schema structs, enums, and builder input DTOs (`p2a-export`).

use std::collections::BTreeMap;

use p2a_well_architected::{
    ArchitectureReviewReport, AwsAuthorityRef, FindingSeverity, FindingSource, FindingStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ExportError;

/// Canonical JSON Schema URI for SARIF 2.1.0 documents.
pub const SARIF_SCHEMA_URI: &str = "https://json.schemastore.org/sarif-2.1.0.json";
/// SARIF specification version emitted by this builder.
pub const SARIF_VERSION: &str = "2.1.0";
/// Driver name recorded in `runs[0].tool.driver.name`.
pub const SARIF_TOOL_NAME: &str = "prompt2aws";
/// Synthetic rule ID emitted when a batch scan encounters an unreadable/unparseable document.
pub const SARIF_BATCH_READ_ERROR_RULE_ID: &str = "P2A-BATCH-READ-ERROR";

/// SARIF 2.1.0 notification/result severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SarifLevel {
    Error,
    Warning,
    Note,
}

impl SarifLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Note => "note",
        }
    }
}

/// Maps a Well-Architected [`FindingSeverity`] to its SARIF 2.1.0 [`SarifLevel`].
pub const fn sarif_level(severity: FindingSeverity) -> SarifLevel {
    match severity {
        FindingSeverity::Critical | FindingSeverity::High => SarifLevel::Error,
        FindingSeverity::Medium => SarifLevel::Warning,
        FindingSeverity::Low | FindingSeverity::Info | FindingSeverity::Unknown => SarifLevel::Note,
    }
}

/// SARIF 2.1.0 result `kind` classifying finding lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SarifResultKind {
    #[serde(rename = "fail")]
    Fail,
    #[serde(rename = "pass")]
    Pass,
    #[serde(rename = "notApplicable")]
    NotApplicable,
    #[serde(rename = "review")]
    Review,
}

/// Maps a Well-Architected [`FindingStatus`] to its SARIF 2.1.0 [`SarifResultKind`].
pub const fn sarif_result_kind(status: FindingStatus) -> SarifResultKind {
    match status {
        FindingStatus::Open => SarifResultKind::Fail,
        FindingStatus::Resolved => SarifResultKind::Pass,
        FindingStatus::NotApplicable => SarifResultKind::NotApplicable,
        FindingStatus::Waived | FindingStatus::Acknowledged | FindingStatus::Unknown => {
            SarifResultKind::Review
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifText {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifDefaultConfiguration {
    pub level: SarifLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifRuleProperties {
    pub pillar: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_authority: Option<AwsAuthorityRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRule {
    pub id: String,
    pub name: String,
    pub short_description: SarifText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_description: Option<SarifText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_uri: Option<String>,
    pub default_configuration: SarifDefaultConfiguration,
    pub properties: SarifRuleProperties,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifDriver {
    pub name: String,
    pub version: String,
    pub information_uri: String,
    pub rules: Vec<SarifRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifTool {
    pub driver: SarifDriver,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifArtifactLocation {
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifPhysicalLocation {
    pub artifact_location: SarifArtifactLocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLogicalLocation {
    pub fully_qualified_name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLocation {
    pub physical_location: SarifPhysicalLocation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logical_locations: Vec<SarifLogicalLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifSuppressionProperties {
    pub waiver_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifSuppression {
    pub kind: String,
    pub status: String,
    pub justification: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<SarifSuppressionProperties>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SarifResultProperties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding_id: Option<String>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pillar: Option<String>,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofix_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_waiver_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_read_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_default_severity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<FindingSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifResult {
    pub rule_id: String,
    pub level: SarifLevel,
    pub kind: SarifResultKind,
    pub message: SarifText,
    pub locations: Vec<SarifLocation>,
    pub properties: SarifResultProperties,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suppressions: Vec<SarifSuppression>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SarifRun {
    pub tool: SarifTool,
    pub results: Vec<SarifResult>,
    pub properties: BTreeMap<String, Value>,
}

/// Complete SARIF 2.1.0 report document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SarifReport {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub version: String,
    pub runs: Vec<SarifRun>,
}

impl SarifReport {
    pub fn to_json_value(&self) -> Result<Value, ExportError> {
        serde_json::to_value(self).map_err(|err| ExportError::InvalidInput {
            reason: format!("failed to serialize SARIF report to JSON value: {err}"),
        })
    }

    pub fn to_pretty_json(&self) -> Result<String, ExportError> {
        serde_json::to_string_pretty(self).map_err(|err| ExportError::InvalidInput {
            reason: format!("failed to serialize SARIF report to JSON: {err}"),
        })
    }

    pub fn to_pretty_json_bytes(&self) -> Result<Vec<u8>, ExportError> {
        serde_json::to_vec_pretty(self).map_err(|err| ExportError::InvalidInput {
            reason: format!("failed to serialize SARIF report to JSON bytes: {err}"),
        })
    }
}

/// Optional advisory budget metadata attached to `runs[0].properties`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SarifBudgetSummary {
    pub effective_monthly_budget_usd: Option<f64>,
    pub estimate_status: String,
    pub monthly_budget_estimate_enforced: bool,
    pub monthly_budget_enforced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_evaluation: Option<Value>,
}

/// Input payload for building a single-document SARIF 2.1.0 report.
#[derive(Debug, Clone)]
pub struct SarifReviewInput<'a> {
    pub review: &'a ArchitectureReviewReport,
    pub artifact_uri: &'a str,
    pub budget: Option<SarifBudgetSummary>,
}

impl<'a> SarifReviewInput<'a> {
    pub const fn new(review: &'a ArchitectureReviewReport, artifact_uri: &'a str) -> Self {
        Self {
            review,
            artifact_uri,
            budget: None,
        }
    }

    pub fn with_budget(mut self, budget: SarifBudgetSummary) -> Self {
        self.budget = Some(budget);
        self
    }
}

/// Evaluated review payload for a single entry inside a multi-file batch scan.
#[derive(Debug, Clone)]
pub struct SarifBatchReview<'a> {
    pub review: &'a ArchitectureReviewReport,
    pub budget: Option<SarifBudgetSummary>,
}

impl<'a> SarifBatchReview<'a> {
    pub const fn new(review: &'a ArchitectureReviewReport) -> Self {
        Self {
            review,
            budget: None,
        }
    }

    pub fn with_budget(mut self, budget: SarifBudgetSummary) -> Self {
        self.budget = Some(budget);
        self
    }
}

/// One scanned document or read/parse failure in a multi-file SARIF batch report.
#[derive(Debug, Clone)]
pub struct SarifBatchItem<'a> {
    pub artifact_uri: &'a str,
    pub outcome: Result<SarifBatchReview<'a>, &'a str>,
}
