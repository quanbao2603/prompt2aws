//! Pure read-only AWS Discovery port contracts (`AGENTS.md` §8 & §12):
//! - Discovery, profile enumeration, and target factory contracts live here.
//! - Cloud Logs and Live Governance port contracts are re-exported from `cloud_logs` and `cloud_governance`.

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_schema::catalog::CapabilityMatrix;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ai::BoxFuture;
use crate::error::PortError;
use crate::runtime_workspace::CancellationCheck;
use crate::security::SecretString;

/// Hard upper bound on resources discovered per scan to prevent OOM (`phase-7` §1.5).
pub const MAX_DISCOVERED_RESOURCES: usize = 2_000;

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

/// Ephemeral RAM-only AWS credentials (from AWS SSO role assumption or manual modal entry).
///
/// Intentionally does NOT implement `Serialize`/`Deserialize` and uses a redacted `Debug`.
#[derive(Clone)]
pub struct EphemeralAwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: SecretString,
    pub session_token: Option<SecretString>,
}

impl std::fmt::Debug for EphemeralAwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EphemeralAwsCredentials")
            .field("access_key_id", &"[REDACTED_KEY_ID]")
            .field("secret_access_key", &"[REDACTED]")
            .field("has_session_token", &self.session_token.is_some())
            .finish()
    }
}

impl PartialEq for EphemeralAwsCredentials {
    fn eq(&self, other: &Self) -> bool {
        self.access_key_id == other.access_key_id
            && self.secret_access_key.expose_secret() == other.secret_access_key.expose_secret()
            && self.session_token.as_ref().map(SecretString::expose_secret)
                == other
                    .session_token
                    .as_ref()
                    .map(SecretString::expose_secret)
    }
}

impl Eq for EphemeralAwsCredentials {}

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
    /// Optional volatile RAM credentials overriding env/profile resolution (never serialized).
    #[serde(skip)]
    pub ephemeral_credentials: Option<EphemeralAwsCredentials>,
}

impl CloudDiscoveryTargetRequest {
    pub fn new(target: impl Into<String>, region: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            region: region.into(),
            profile: None,
            ministack_endpoint: None,
            ephemeral_credentials: None,
        }
    }

    pub fn with_ephemeral_credentials(mut self, creds: EphemeralAwsCredentials) -> Self {
        self.ephemeral_credentials = Some(creds);
        self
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

/// Structured reachability report for a local MiniStack/LocalStack loopback endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinistackHealthReport {
    pub reachable: bool,
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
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

    /// Probes a loopback MiniStack endpoint's health route without performing discovery.
    fn probe_ministack_endpoint<'a>(
        &'a self,
        _endpoint: &'a str,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<MinistackHealthReport, PortError>> {
        Box::pin(async {
            Err(PortError::not_supported(
                "MiniStack health probe is not supported by this discovery factory",
            ))
        })
    }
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
