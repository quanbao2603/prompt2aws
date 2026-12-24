//! Read-only official AWS governance ports and normalized DTOs.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ai::BoxFuture;
use crate::cloud::{is_valid_aws_profile_name, CloudDiscoveryTargetRequest, CloudTargetKind};
use crate::error::{PortError, PortErrorCategory};
use crate::runtime_workspace::CancellationCheck;

/// Official AWS source used by live governance reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveGovernanceSource {
    #[serde(rename = "securityhub", alias = "security_hub")]
    SecurityHub,
    #[serde(rename = "config", alias = "aws_config")]
    AwsConfig,
    #[serde(rename = "wa_tool", alias = "well_architected_tool")]
    WellArchitectedTool,
}

impl LiveGovernanceSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SecurityHub => "securityhub",
            Self::AwsConfig => "config",
            Self::WellArchitectedTool => "wa_tool",
        }
    }

    /// Parses a canonical source name or compatibility alias (case-insensitive, trimmed).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "securityhub" | "security-hub" | "security_hub" => Some(Self::SecurityHub),
            "config" | "aws-config" | "aws_config" => Some(Self::AwsConfig),
            "wa_tool" | "wellarchitected" | "well-architected" | "well_architected_tool" => {
                Some(Self::WellArchitectedTool)
            }
            _ => None,
        }
    }
}

/// Validates an AWS region identifier used by live governance scans (ASCII lowercase/digits/`-`, `<= 64` chars).
pub fn is_valid_live_governance_region(region: &str) -> bool {
    !region.is_empty()
        && region.len() <= 64
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Honest availability state for one live AWS governance source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveGovernanceSourceStatus {
    Connected,
    Disabled,
    AccessDenied,
    NotConfigured,
    Error,
}

/// Bounded request for a read-only live governance scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGovernanceScanRequest {
    pub region: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default)]
    pub sources: Vec<LiveGovernanceSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wa_workload_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wa_lens: Option<String>,
    pub max_findings: usize,
}

impl Default for LiveGovernanceScanRequest {
    fn default() -> Self {
        Self {
            region: "us-east-1".to_string(),
            profile: None,
            sources: vec![
                LiveGovernanceSource::SecurityHub,
                LiveGovernanceSource::AwsConfig,
                LiveGovernanceSource::WellArchitectedTool,
            ],
            wa_workload_id: None,
            wa_lens: None,
            max_findings: 500,
        }
    }
}

impl LiveGovernanceScanRequest {
    /// Parses a collection of source names/aliases into canonical [`LiveGovernanceSource`] values.
    pub fn parse_sources<I, S>(raw_sources: I) -> Result<Vec<LiveGovernanceSource>, PortError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut parsed = Vec::new();
        for raw in raw_sources {
            let value = raw.as_ref().trim();
            if value.is_empty() {
                continue;
            }
            let Some(source) = LiveGovernanceSource::parse(value) else {
                return Err(PortError::new(
                    "INVALID_LIVE_SOURCE",
                    PortErrorCategory::InvalidInput,
                    format!(
                        "unknown live AWS source '{value}'; expected securityhub, config, or wa_tool"
                    ),
                    false,
                ));
            };
            parsed.push(source);
        }
        Ok(parsed)
    }

    /// Validates region slug, optional profile name, and `max_findings` bounds (`1..=1000`).
    pub fn validated(self) -> Result<Self, PortError> {
        if !is_valid_live_governance_region(&self.region) {
            return Err(PortError::new(
                "INVALID_REGION",
                PortErrorCategory::InvalidInput,
                "invalid AWS region identifier",
                false,
            ));
        }
        if self
            .profile
            .as_deref()
            .is_some_and(|profile| !is_valid_aws_profile_name(profile))
        {
            return Err(PortError::new(
                "INVALID_PROFILE",
                PortErrorCategory::InvalidInput,
                "invalid AWS profile name; expected [A-Za-z0-9_.-]{1,64} without '..'",
                false,
            ));
        }
        if !(1..=1000).contains(&self.max_findings) {
            return Err(PortError::new(
                "INVALID_MAX_FINDINGS",
                PortErrorCategory::InvalidInput,
                "max_findings must be between 1 and 1000",
                false,
            ));
        }
        Ok(self)
    }
}

/// Normalized finding from Security Hub or a Config-managed rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGovernanceFinding {
    pub source: LiveGovernanceSource,
    pub finding_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_rule_id: Option<String>,
    pub title: String,
    pub description: String,
    pub severity: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation_url: Option<String>,
}

/// Normalized compliance item from AWS Config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveConfigComplianceItem {
    pub config_rule_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    pub compliance_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

/// Summary of one Well-Architected Tool lens review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaLensReviewSummary {
    pub workload_id: String,
    pub lens_alias: String,
    pub high_risk_count: usize,
    pub medium_risk_count: usize,
    pub none_risk_count: usize,
    pub unanswered_count: usize,
    #[serde(default)]
    pub improvements: Vec<WaImprovementItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaImprovementItem {
    pub question_id: String,
    pub pillar_id: String,
    pub risk: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub improvement_plan_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaWorkloadSummary {
    pub workload_id: String,
    pub workload_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

/// Result for one source; a failed source never discards successful source results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveGovernanceSourceReport {
    pub source: LiveGovernanceSource,
    pub status: LiveGovernanceSourceStatus,
    #[serde(default)]
    pub findings: Vec<LiveGovernanceFinding>,
    #[serde(default)]
    pub compliance_items: Vec<LiveConfigComplianceItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wa_summary: Option<WaLensReviewSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Bounded partial-failure-tolerant report from official AWS governance APIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveGovernanceReport {
    pub target_kind: CloudTargetKind,
    pub region: String,
    #[serde(default)]
    pub source_reports: BTreeMap<String, LiveGovernanceSourceReport>,
    #[serde(default)]
    pub findings: Vec<LiveGovernanceFinding>,
    #[serde(default)]
    pub compliance_items: Vec<LiveConfigComplianceItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wa_summary: Option<WaLensReviewSummary>,
    #[serde(default)]
    pub partial_failures: Vec<String>,
    pub truncated_at_limit: bool,
}

/// Read-only governance port for official AWS Security Hub, Config, and WA Tool APIs.
pub trait CloudGovernancePort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;

    fn scan<'a>(
        &'a self,
        request: LiveGovernanceScanRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LiveGovernanceReport, PortError>>;

    fn list_wa_workloads<'a>(
        &'a self,
        request: LiveGovernanceScanRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<WaWorkloadSummary>, PortError>> {
        Box::pin(async {
            let _ = request;
            let _ = cancel;
            Err(PortError::not_configured(
                "Well-Architected workload listing is not configured",
            ))
        })
    }
}

/// Request-scoped factory for governance adapters; credentials/profile are never startup-global.
pub trait CloudGovernanceFactoryPort: Send + Sync {
    fn build_governance(
        &self,
        target: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudGovernancePort>, PortError>;
}

/// Hard upper bound on log events returned per query (`phase-7` Â§2.2).
pub const MAX_LOG_EVENTS: usize = 200;
/// Hard upper bound on serialized log payload bytes (`256 KiB`).
pub const MAX_LOG_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogQueryRequest {
    pub region: String,
    pub log_group: String,
    pub filter_pattern: Option<String>,
    pub max_events: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEvent {
    pub timestamp_ms: u64,
    pub stream_name: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogQueryResponse {
    pub target_kind: CloudTargetKind,
    pub region: String,
    pub log_group: String,
    pub events: Vec<LogEvent>,
    pub truncated: bool,
    pub redactions_applied: usize,
}

/// Bounded read-only cloud logs port (`AGENTS.md` Â§4 & Â§12).
pub trait CloudLogsPort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;
    fn can_read_logs(&self) -> bool;

    fn query_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, PortError>>;
}
