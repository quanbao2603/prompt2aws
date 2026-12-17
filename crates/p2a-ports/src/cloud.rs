//! Pure read-only AWS Discovery & Cloud Logs port contracts (`AGENTS.md` §8 & §12).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_schema::catalog::CapabilityMatrix;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ai::BoxFuture;
use crate::cancellation::CancellationCheck;
use crate::error::PortError;

/// Hard upper bound on resources discovered per scan to prevent OOM (`phase-7` §1.5).
pub const MAX_DISCOVERED_RESOURCES: usize = 2_000;
/// Hard upper bound on log events returned per query (`phase-7` §2.2).
pub const MAX_LOG_EVENTS: usize = 200;
/// Hard upper bound on serialized log payload bytes (`256 KiB`).
pub const MAX_LOG_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudTargetKind {
    AwsLive,
    MiniStack,
    Mock,
}

impl CloudTargetKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::AwsLive => "aws_live",
            Self::MiniStack => "ministack",
            Self::Mock => "mock",
        }
    }
}

/// Bounded read-only discovery request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRequest {
    pub region: String,
    pub account_alias: Option<String>,
    /// Requested AWS service slugs or catalog entry IDs (empty = all supported services).
    pub requested_services: Vec<String>,
    pub max_resources: usize,
}

impl Default for DiscoveryRequest {
    fn default() -> Self {
        Self {
            region: "us-east-1".to_string(),
            account_alias: None,
            requested_services: Vec::new(),
            max_resources: MAX_DISCOVERED_RESOURCES,
        }
    }
}

/// Attribute key storing the canonical `(service, kind)` discovery pair on [`DiscoveredResource`].
pub const CLOUD_RESOURCE_KIND_ATTR: &str = "p2a_cloud_resource_kind";

/// Canonical `(service, kind)` resource identifier emitted by cloud discovery adapters so
/// application mapping resolves `entry_id` and AWS placement scope from `CatalogRegistry` (`S3-1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudResourceKind {
    pub service: String,
    pub kind: String,
}

impl CloudResourceKind {
    pub fn new(service: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            kind: kind.into(),
        }
    }
}

/// Normalized read-only cloud resource emitted by an AWS or MiniStack adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredResource {
    pub resource_id: String,
    pub arn: Option<String>,
    /// Logical kind: `vpc | subnet | ec2 | alb | rds | lambda | s3 | dynamodb | sqs | sns | ecs | fargate | cloudfront | unknown`
    pub resource_kind: String,
    /// Optional catalog `entry_id` when known.
    pub catalog_entry_id: Option<String>,
    pub name: String,
    pub region: String,
    pub vpc_id: Option<String>,
    pub subnet_id: Option<String>,
    /// For `subnet` resources: true when route table has an IGW default route.
    pub is_public_subnet: Option<bool>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
}

impl DiscoveredResource {
    /// Attaches canonical `(service, kind)` metadata resolved centrally by `CatalogRegistry` (`S3-1`).
    pub fn with_cloud_resource_kind(
        mut self,
        service: impl Into<String>,
        kind: impl Into<String>,
    ) -> Self {
        self.set_cloud_resource_kind(service, kind);
        self
    }

    pub fn set_cloud_resource_kind(&mut self, service: impl Into<String>, kind: impl Into<String>) {
        self.attributes.insert(
            CLOUD_RESOURCE_KIND_ATTR.to_string(),
            serde_json::json!({
                "service": service.into(),
                "kind": kind.into(),
            }),
        );
    }

    pub fn cloud_resource_kind(&self) -> Option<CloudResourceKind> {
        let raw = self.attributes.get(CLOUD_RESOURCE_KIND_ATTR)?;
        serde_json::from_value(raw.clone()).ok()
    }
}

/// Inferred runtime relationship discovered from target groups, event sources, or routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRelation {
    pub from_resource_id: String,
    pub to_resource_id: String,
    pub label: Option<String>,
    pub protocol: Option<String>,
}

/// Raw bounded graph returned by a `CloudDiscoveryPort` adapter before canonical mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredGraph {
    pub scan_id: String,
    pub target_kind: CloudTargetKind,
    pub region: String,
    pub account_alias: Option<String>,
    pub scanned_at_epoch_secs: u64,
    pub resources: Vec<DiscoveredResource>,
    pub relations: Vec<DiscoveredRelation>,
    pub partial_failures: Vec<String>,
    pub truncated_at_limit: bool,
}

/// Read-only cloud discovery port shared by AWS Live, MiniStack, and Mock adapters.
pub trait CloudDiscoveryPort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;

    /// Honest capability matrix keyed by catalog `entry_id` (or short service key).
    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix>;

    fn discover<'a>(
        &'a self,
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>>;
}

/// Request identifying which cloud discovery target adapter to instantiate (`P1-3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudDiscoveryTargetRequest {
    /// Target name: `"aws"` / `"aws-live"`, `"ministack"`, `"ministack-live"`, or `"mock"`.
    pub target: String,
    pub region: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ministack_endpoint: Option<String>,
}

impl CloudDiscoveryTargetRequest {
    pub fn new(target: impl Into<String>, region: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            region: region.into(),
            profile: None,
            ministack_endpoint: None,
        }
    }
}

/// Honest capability metadata for a supported cloud discovery target (`AGENTS.md` §8, `P1-3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudDiscoveryTargetInfo {
    pub target: String,
    pub kind: CloudTargetKind,
    pub available: bool,
    pub supports_local: bool,
    #[serde(default)]
    pub capabilities: BTreeMap<String, CapabilityMatrix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

/// Single-purpose factory port constructing `Arc<dyn CloudDiscoveryPort>` by target name
/// (`"aws-live"`, `"ministack"`, `"mock"`) along with honest capability metadata (`P1-3`).
pub trait CloudDiscoveryFactoryPort: Send + Sync {
    fn build_discovery(
        &self,
        req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError>;

    /// Lists available discovery targets and their honest capability matrices.
    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo>;
}

/// Redacted non-secret AWS credential profile discovery result (`B4-1A`, `R12`).
///
/// Never contains access keys, secret keys, session tokens, or raw credential file paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableAwsProfiles {
    pub names: Vec<String>,
    /// `"shared_credentials_file"` | `"env_only"` | `"unavailable"`
    pub source: String,
    /// `"ok"` | `"missing"` | `"is_directory"` | `"permission_denied"` | `"invalid_profile"`
    pub redacted_status: String,
}

/// Single-purpose pure ISP port for enumerating non-secret local AWS profile names (`B4-1A`, `R12`).
pub trait AwsProfileDiscoveryPort: Send + Sync {
    fn list_available_profiles(&self) -> AvailableAwsProfiles;
}

/// Returns `true` when `name` is a safe AWS CLI/INI profile identifier
/// (`[A-Za-z0-9_.-]{1,64}`, rejecting `..`, path separators, whitespace, and control chars).
pub fn is_valid_aws_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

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

/// Bounded read-only cloud logs port (`AGENTS.md` §4 & §12).
pub trait CloudLogsPort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;
    fn can_read_logs(&self) -> bool;

    fn query_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, PortError>>;
}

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

/// Request for an online unit price quote for an AWS service (`T4.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceQuoteRequest {
    pub region: String,
    pub service_code: String,
    pub instance_type_hint: Option<String>,
}

/// Online cloud price quote returned by `CloudPricingPort`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceQuote {
    pub service_code: String,
    pub region: String,
    pub hourly_usd: f64,
    pub monthly_usd_est: f64,
    pub source: String,
    pub effective_date: String,
}

/// Optional read-only online cloud pricing port (`AGENTS.md` §4 & §8).
pub trait CloudPricingPort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;
    fn can_price(&self) -> bool;

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>>;
}
