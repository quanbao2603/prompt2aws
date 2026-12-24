//! Document, patch, export/import, and AI HTTP DTOs for `/api/v1`.

use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use p2a_ai::ai_error_codes;
use p2a_ports::{AiImageAttachment, ApprovalToken};
use p2a_schema::{AiSelection, ArchitectureDocument, LayoutPatch, TopologyPatch};
use serde::{Deserialize, Serialize};

use crate::dto::ApiError;

#[derive(Debug, Deserialize)]
pub struct AiAskRequestDto {
    pub page_id: Option<String>,
    pub question: String,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(default)]
    pub selected_containers: Vec<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Serialize)]
pub struct AiAskResponseDto {
    pub api_version: &'static str,
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub answer_markdown: String,
    pub prompt_redactions: usize,
}

#[derive(Debug, Deserialize)]
pub struct SaveDocumentRequestDto {
    pub expected_document_revision: Option<u64>,
    pub summary: Option<String>,
    pub document: ArchitectureDocument,
    #[serde(default)]
    pub approve_destructive: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

#[derive(Debug, Deserialize)]
pub struct ReplacePreviewRequestDto {
    pub expected_document_revision: Option<u64>,
    pub document: ArchitectureDocument,
    #[serde(default)]
    pub issue_approval_token: bool,
}

#[derive(Debug, Deserialize)]
pub struct ReplaceCommitRequestDto {
    pub expected_document_revision: Option<u64>,
    pub summary: Option<String>,
    pub document: ArchitectureDocument,
    #[serde(default)]
    pub approve_destructive: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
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

#[derive(Debug, Deserialize)]
pub struct UndoRedoRequestDto {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryCursorDto {
    pub current_version_id: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub redo_count: usize,
}

#[derive(Debug, Deserialize)]
pub struct DeleteApprovalRequestDto {
    pub expected_document_revision: u64,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeleteDocumentQuery {
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeleteDocumentRequestDto {
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SaveCopyRequestDto {
    #[serde(default)]
    pub title: Option<String>,
}

/// Parses an `X-P2A-Approval-Token` header encoded as raw JSON or base64url JSON.
pub fn parse_approval_token_header(headers: &HeaderMap) -> Result<Option<ApprovalToken>, ApiError> {
    let Some(val) = headers.get("x-p2a-approval-token") else {
        return Ok(None);
    };
    let raw = val.to_str().map(str::trim).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_APPROVAL_TOKEN",
            "X-P2A-Approval-Token header must be valid UTF-8",
            false,
        )
    })?;
    if raw.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_APPROVAL_TOKEN",
            "X-P2A-Approval-Token header must not be empty",
            false,
        ));
    }
    if raw.starts_with('{') {
        let tok: ApprovalToken = serde_json::from_str(raw).map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_APPROVAL_TOKEN",
                format!("malformed X-P2A-Approval-Token JSON: {err}"),
                false,
            )
        })?;
        return Ok(Some(tok));
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(raw))
        .map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_APPROVAL_TOKEN",
                format!("malformed X-P2A-Approval-Token base64url: {err}"),
                false,
            )
        })?;
    let tok: ApprovalToken = serde_json::from_slice(&decoded).map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_APPROVAL_TOKEN",
            format!("malformed X-P2A-Approval-Token payload JSON: {err}"),
            false,
        )
    })?;
    Ok(Some(tok))
}

/// Extracts `(expected_document_revision, optional_approval_token)` from query, `X-P2A-Approval-Token`
/// header, and optional JSON body for `DELETE /api/v1/documents/{id}`.
pub fn resolve_delete_document_inputs(
    query: DeleteDocumentQuery,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(u64, Option<ApprovalToken>), ApiError> {
    let body_req: Option<DeleteDocumentRequestDto> = if body.iter().all(|b| b.is_ascii_whitespace())
    {
        None
    } else {
        Some(serde_json::from_slice(body).map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INPUT",
                format!("invalid delete request JSON: {err}"),
                false,
            )
        })?)
    };
    let header_token = parse_approval_token_header(headers)?;
    let body_rev = body_req.as_ref().and_then(|b| b.expected_document_revision);
    let expected_revision = match (query.expected_document_revision, body_rev) {
        (Some(qr), Some(br)) if qr != br => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INPUT",
                "query and body expected_document_revision mismatch",
                false,
            ));
        }
        (Some(qr), _) => qr,
        (_, Some(br)) => br,
        (None, None) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INPUT",
                "expected_document_revision is required",
                false,
            ));
        }
    };
    let approval_token = header_token.or_else(|| body_req.and_then(|b| b.approval_token));
    Ok((expected_revision, approval_token))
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
    /// Optional explicit intent override (`"auto" | "generate" | "patch"`).
    #[serde(default)]
    pub intent: Option<String>,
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
    #[serde(default)]
    pub block_on_errors: bool,
}

#[derive(Debug, Deserialize)]
pub struct ImportDrawioRequestDto {
    pub xml: String,
    pub document_id: Option<String>,
    pub page_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportMermaidRequestDto {
    pub mermaid: String,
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

#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteApprovalResponseDto {
    pub api_version: String,
    pub proposal_id: String,
    pub approval_token: ApprovalToken,
    pub topology_fingerprint: String,
    pub expires_at_epoch_secs: u64,
}
