//! Workbench, simulation, cloud discovery, BYOK/models, MCP, and governance HTTP DTOs.

use p2a_ports::{ApprovalToken, ReasoningEffort, SessionModelProfile};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct SimulateRequestDto {
    pub page_id: Option<String>,
    pub seed: Option<u64>,
    pub initial_requests: Option<u32>,
    pub max_events: Option<u64>,
    #[serde(default)]
    pub target_rps: Option<f64>,
    #[serde(default)]
    pub burst_multiplier: Option<f64>,
    #[serde(default)]
    pub include_control_flow: Option<bool>,
    #[serde(default)]
    pub routing_mode: Option<String>,
    #[serde(default)]
    pub node_overrides:
        Option<std::collections::BTreeMap<String, p2a_schema::model::NodeSimProfile>>,
}

#[derive(Deserialize)]
pub struct DiscoveryPreviewRequestDto {
    pub target: Option<String>,
    pub region: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub ministack_endpoint: Option<String>,
    #[serde(default)]
    pub aws_session_id: Option<String>,
    #[serde(default)]
    pub access_key_id: Option<String>,
    #[serde(default)]
    pub secret_access_key: Option<String>,
    #[serde(default)]
    pub session_token: Option<String>,
    #[serde(default)]
    pub requested_services: Option<Vec<String>>,
    pub document_id: Option<String>,
    pub merge_into_document_id: Option<String>,
    #[serde(default)]
    pub document_title: Option<String>,
    #[serde(default)]
    pub merge_page_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MinistackHealthRequestDto {
    pub endpoint: String,
}

impl std::fmt::Debug for DiscoveryPreviewRequestDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoveryPreviewRequestDto")
            .field("target", &self.target)
            .field("region", &self.region)
            .field("profile", &self.profile)
            .field("ministack_endpoint", &self.ministack_endpoint)
            .field("has_aws_session_id", &self.aws_session_id.is_some())
            .field(
                "access_key_id",
                &self.access_key_id.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "secret_access_key",
                &self.secret_access_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("requested_services", &self.requested_services)
            .field("document_id", &self.document_id)
            .field("merge_into_document_id", &self.merge_into_document_id)
            .field("document_title", &self.document_title)
            .field("merge_page_id", &self.merge_page_id)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryTargetDto {
    pub target: String,
    pub kind: p2a_ports::CloudTargetKind,
    pub available: bool,
    pub supports_local: bool,
    #[serde(default)]
    pub capabilities: std::collections::BTreeMap<String, p2a_schema::catalog::CapabilityMatrix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

impl From<p2a_ports::CloudDiscoveryTargetInfo> for DiscoveryTargetDto {
    fn from(i: p2a_ports::CloudDiscoveryTargetInfo) -> Self {
        Self {
            target: i.target,
            kind: i.kind,
            available: i.available,
            supports_local: i.supports_local,
            capabilities: i.capabilities,
            unavailable_reason: i.unavailable_reason,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryTargetsResponseDto {
    pub api_version: String,
    pub targets: Vec<DiscoveryTargetDto>,
    pub aws_profiles: Vec<String>,
    pub credential_source: String,
    pub redacted_status: String,
    #[serde(default)]
    pub aws_sso_available: bool,
}

#[derive(Debug, Deserialize)]
pub struct AwsSsoStartRequestDto {
    pub start_url: String,
    pub sso_region: String,
}

#[derive(Debug, Deserialize)]
pub struct AwsSsoPollRequestDto {
    pub device_session_id: String,
}

#[derive(Debug, Deserialize)]
pub struct AwsSsoRolesRequestDto {
    pub device_session_id: String,
    pub account_id: String,
}

#[derive(Debug, Deserialize)]
pub struct AwsSsoCredentialsRequestDto {
    pub device_session_id: String,
    pub account_id: String,
    pub role_name: String,
}

#[derive(Debug, Deserialize)]
pub struct AwsSsoClearRequestDto {
    pub session_id: String,
}

/// Custom serde deserializer distinguishing omitted field (`None`) from explicit JSON `null` (`Some(None)`).
fn deserialize_optional_nullable<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize)]
pub struct SessionByokRequestDto {
    pub provider: String,
    /// When omitted or empty, clears the volatile session key for `provider`.
    pub api_key: Option<String>,
    /// Optional custom HTTPS (or explicit localhost HTTP) base URL for `openai_compatible`.
    /// Distinguishes omitted (`None`) from explicit JSON `null` (`Some(None)`) or empty string
    /// so clearing the URL resets volatile RAM state cleanly.
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub base_url: Option<Option<String>>,
}

/// Request body for `POST /api/v1/session/byok/test`.
#[derive(Debug, Deserialize)]
pub struct SessionByokTestRequestDto {
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// Non-secret DTO for a persistent custom AI model profile (NEVER exposes `api_key`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionModelProfileDto {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    pub base_url: Option<String>,
    pub has_api_key: bool,
    pub storage_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
}

impl From<SessionModelProfile> for SessionModelProfileDto {
    fn from(profile: SessionModelProfile) -> Self {
        Self {
            id: profile.id,
            provider_preset: profile.provider_preset,
            protocol: profile.protocol,
            model_id: profile.model_id,
            base_url: profile.base_url,
            has_api_key: profile.has_api_key,
            storage_mode: profile.storage_mode.as_str().to_string(),
            reasoning_effort: profile.reasoning_effort,
            max_output_tokens: profile.max_output_tokens,
        }
    }
}

/// Request body for `POST /api/v1/session/models`.
#[derive(Debug, Deserialize)]
pub struct SaveSessionModelRequestDto {
    #[serde(default)]
    pub id: Option<String>,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: Option<bool>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
}

/// Request body for `POST /api/v1/session/models/test`.
#[derive(Debug, Deserialize)]
pub struct SessionModelTestRequestDto {
    #[serde(default)]
    pub profile_id: Option<String>,
    pub protocol: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<p2a_ports::ReasoningEffort>,
}

/// Request body for `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide` (`T3.2`).
#[derive(Debug, Deserialize)]
pub struct DecideMcpProposalRequestDto {
    /// `"approve"`, `"mark_approved"`, or `"reject"`.
    pub decision: String,
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
    #[serde(default)]
    pub expected_state_revision: Option<u64>,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

/// Query parameters for `GET /api/v1/mcp-proposals` (`SPEC.md §4.2`).
#[derive(Debug, Default, Deserialize)]
pub struct WorkspaceProposalsQuery {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub include_decided: Option<bool>,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Query parameters for `GET /api/v1/documents/{id}/review` (ECA-7).
#[derive(Debug, Default, Deserialize)]
pub struct ReviewQuery {
    pub budget: Option<f64>,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub include_not_applicable: bool,
}

/// Request body for `POST /api/v1/documents/{id}/iac/validate` (ECA-7).
#[derive(Debug, Default, Deserialize)]
pub struct IacValidateRequestDto {
    #[serde(default)]
    pub files: Option<std::collections::BTreeMap<String, String>>,
    pub page_id: Option<String>,
}

/// Request body for `POST /api/v1/documents/{id}/drift/compare` (ECA-7).
#[derive(Debug, Deserialize)]
pub struct DriftCompareRequestDto {
    /// `"terraform"` | `"tfjson"` | `"cloudformation"`
    pub source_kind: String,
    pub source_id: Option<String>,
    pub content: String,
    /// `"manual_approval_merge"` | `"diagram_primary"` | `"iac_primary"` | `"live_readonly_audit"`
    pub policy: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
}

/// Request body for `POST /api/v1/import/iac-preview` (ECA-7).
#[derive(Debug, Deserialize)]
pub struct IacImportPreviewRequestDto {
    pub source_kind: String,
    pub source_id: Option<String>,
    pub content: String,
}

/// Request body for `POST /api/v1/documents/{id}/export-bundle` (`WLP-4`).
#[derive(Debug, Deserialize)]
pub struct ExportBundleRequestDto {
    pub format: String,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct AwsWorkloadsQueryDto {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AwsLiveReviewRequestDto {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub sources: Vec<p2a_ports::LiveGovernanceSource>,
    #[serde(default)]
    pub wa_workload_id: Option<String>,
    #[serde(default)]
    pub wa_lens: Option<String>,
    #[serde(default)]
    pub max_findings: Option<usize>,
    #[serde(default)]
    pub budget: Option<f64>,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub include_not_applicable: bool,
    #[serde(default)]
    pub page_id: Option<String>,
}
