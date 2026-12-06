//! Versioned `/api/v1` HTTP DTOs and stable error envelope (`phase-5` §0.1).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_ai::ai_error_codes;
use p2a_application::ApplicationError;
use p2a_ports::{AiImageAttachment, ApprovalToken, PortErrorCategory, SessionModelProfile};
use p2a_schema::{AiSelection, ArchitectureDocument, LayoutPatch, TopologyPatch};
use serde::{Deserialize, Serialize};

pub const API_CONTRACT_VERSION: &str = "v1";

/// Stable machine-readable error envelope returned by all `/api/v1/*` routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorEnvelope {
    pub api_version: String,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub envelope: ApiErrorEnvelope,
}

impl ApiError {
    pub fn new(
        status: StatusCode,
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            status,
            envelope: ApiErrorEnvelope {
                api_version: API_CONTRACT_VERSION.to_string(),
                code: code.into(),
                message: message.into(),
                retryable,
            },
        }
    }

    pub fn from_app(err: ApplicationError) -> Self {
        let status = match &err {
            ApplicationError::ValidationBlocked { .. }
            | ApplicationError::Schema(_)
            | ApplicationError::Iac(_)
            | ApplicationError::Drift(_)
            | ApplicationError::WellArchitected(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApplicationError::Security(_) => StatusCode::FORBIDDEN,
            ApplicationError::PageNotFound { .. } | ApplicationError::NotFound { .. } => {
                StatusCode::NOT_FOUND
            }
            ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => {
                StatusCode::CONFLICT
            }
            ApplicationError::InvalidInput { code, .. } => match *code {
                "PROPOSAL_EXPIRED" => StatusCode::GONE,
                "VALIDATOR_INVALID_CONTAINER_HIERARCHY" => StatusCode::UNPROCESSABLE_ENTITY,
                "CORRUPT_PROPOSAL" | "SERIALIZE_ERROR" => StatusCode::INTERNAL_SERVER_ERROR,
                _ => StatusCode::BAD_REQUEST,
            },
            ApplicationError::ApprovalRejected { reason } => {
                let lower = reason.to_ascii_lowercase();
                if lower.contains("replay") || lower.contains("already been consumed") {
                    StatusCode::CONFLICT
                } else if lower.contains("signature")
                    || lower.contains("mismatch")
                    || lower.contains("expired")
                    || lower.contains("nonce")
                    || lower.contains("policy denied")
                    || lower.contains("invalid approval token")
                {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::PRECONDITION_REQUIRED
                }
            }
            ApplicationError::Ai(ai_err) if ai_err.code() == ai_error_codes::INVALID_IMAGE => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            ApplicationError::Port(pe) => match pe.category {
                PortErrorCategory::NotFound => StatusCode::NOT_FOUND,
                PortErrorCategory::Conflict => StatusCode::CONFLICT,
                PortErrorCategory::PolicyDenied => StatusCode::FORBIDDEN,
                PortErrorCategory::Auth => StatusCode::UNAUTHORIZED,
                PortErrorCategory::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                PortErrorCategory::Network => StatusCode::BAD_GATEWAY,
                PortErrorCategory::SizeLimit => StatusCode::PAYLOAD_TOO_LARGE,
                PortErrorCategory::NotConfigured
                | PortErrorCategory::NotSupported
                | PortErrorCategory::InvalidInput => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            _ => StatusCode::BAD_REQUEST,
        };
        Self::new(
            status,
            err.error_code(),
            err.to_string(),
            err.is_retryable(),
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.envelope)).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct SaveDocumentRequestDto {
    pub expected_document_revision: Option<u64>,
    pub summary: Option<String>,
    pub document: ArchitectureDocument,
}

#[derive(Debug, Deserialize)]
pub struct ApplyLayoutPatchRequestDto {
    pub expected_document_revision: u64,
    pub patch: LayoutPatch,
}

#[derive(Debug, Deserialize)]
pub struct RestoreVersionRequestDto {
    pub expected_document_revision: u64,
    pub approved: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

/// HTTP selection DTO accepting both canonical (`node_ids`/`container_ids`) and frontend
/// (`selected_nodes`/`selected_containers`) field names.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AiSelectionDto {
    #[serde(default, alias = "selected_containers")]
    pub container_ids: Vec<String>,
    #[serde(default, alias = "selected_nodes")]
    pub node_ids: Vec<String>,
    #[serde(default, alias = "selected_edges")]
    pub edge_ids: Vec<String>,
}

impl From<AiSelectionDto> for AiSelection {
    fn from(dto: AiSelectionDto) -> Self {
        Self {
            container_ids: dto.container_ids,
            node_ids: dto.node_ids,
            edge_ids: dto.edge_ids,
        }
    }
}

/// Optional Vision / Image-to-Architecture attachment DTO.
#[derive(Debug, Clone, Deserialize)]
pub struct AiImageAttachmentDto {
    pub mime_type: String,
    pub base64_data: String,
}

impl AiImageAttachmentDto {
    pub fn into_validated_port(self) -> Result<AiImageAttachment, ApiError> {
        let attachment = AiImageAttachment {
            mime_type: self.mime_type,
            base64_data: self.base64_data,
        };
        attachment.normalized().map_err(|err| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ai_error_codes::INVALID_IMAGE,
                err.message,
                false,
            )
        })
    }
}

pub use crate::routes::ai_ask::{AiAskRequestDto, AiAskResponseDto};

#[derive(Debug, Deserialize)]
pub struct AiProposeRequestDto {
    pub page_id: Option<String>,
    pub prompt: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub selection: AiSelectionDto,
    pub max_heal_rounds: Option<u8>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub image: Option<AiImageAttachmentDto>,
}

#[derive(Debug, Deserialize)]
pub struct AiCommitRequestDto {
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub expected_topology_fingerprint: String,
    pub approved: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

#[derive(Debug, Deserialize)]
pub struct ExportRequestDto {
    pub format: String,
    pub page_id: Option<String>,
    pub theme: Option<String>,
    pub scale: Option<f32>,
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Deserialize)]
pub struct ImportDrawioRequestDto {
    pub xml: String,
    pub document_id: Option<String>,
    pub page_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CatalogSearchQuery {
    pub q: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ApplyTopologyPatchRequestDto {
    pub expected_document_revision: u64,
    pub patch: TopologyPatch,
    #[serde(default)]
    pub approve_destructive: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

#[derive(Debug, Deserialize)]
pub struct AiGenerateRequestDto {
    pub prompt: String,
    pub document_id: Option<String>,
    pub document_title: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    pub max_heal_rounds: Option<u8>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub image: Option<AiImageAttachmentDto>,
    #[serde(default)]
    pub spec_mode: Option<String>,
    #[serde(default)]
    pub max_pages: Option<u8>,
}

#[derive(Debug, Deserialize)]
pub struct ImportYamlRequestDto {
    pub content: String,
    /// `"yaml"` (default) or `"json"`.
    pub format: Option<String>,
    pub document_id_override: Option<String>,
    #[serde(default)]
    pub save: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateFromSampleRequestDto {
    /// `"aws_workload_discovery"` | `"logical_architecture"` | `"shorthand_single_page"`
    pub sample_id: String,
    pub document_id: Option<String>,
    pub title: Option<String>,
}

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
    pub approval_token: Option<ApprovalToken>,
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
