//! Workbench, simulation, cloud discovery, BYOK/models, MCP, and governance HTTP DTOs.

use p2a_ports::{ApprovalToken, ReasoningEffort, SessionModelProfile};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct SimulateRequestDto {
    pub page_id: Option<String>,
    pub seed: Option<u64>,
    pub initial_requests: Option<u32>,
    pub max_events: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct DiscoveryPreviewRequestDto {
    pub target: Option<String>,
    pub region: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub ministack_endpoint: Option<String>,
    #[serde(default)]
    pub requested_services: Option<Vec<String>>,
    pub document_id: Option<String>,
    pub merge_into_document_id: Option<String>,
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
