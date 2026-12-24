//! Core MCP tool argument structs (`MCP-0`, `M-P1-1`, `M-P1-2`).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::super::enums::{
    EdgeRoutingArg, ExportFormatArg, FlowDirectionArg, PageActionArg, SpecModeArg, ThemePresetArg,
    TopologySectionArg,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocumentsArgs {
    /// Maximum documents per page (`1..=200`, default `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Legacy zero-based item offset (mutually exclusive with `cursor`).
    #[serde(default)]
    pub offset: Option<usize>,
    /// Opaque pagination cursor from a previous `p2a_list_documents` call.
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTopologyArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional section pagination (strips layout overrides).
    #[serde(default)]
    pub section: Option<TopologySectionArg>,
    /// Opaque section pagination cursor.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Maximum elements per section page (`1..=250`, default `100`).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchCatalogArgs {
    /// AWS service name, slug, acronym, or alias search query.
    pub query: String,
    /// Maximum matching catalog entries (`1..=50`, default `15`).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateArchitectureArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Enable strict AWS profile validation rules.
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeTopologyPatchArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Raw JSON string representing a `TopologyPatch` (provide either `patch` or `patch_json`, mutually exclusive).
    #[serde(default)]
    pub patch_json: Option<String>,
    /// Structured `TopologyPatch` JSON object (read `p2a://schemas/topology-patch` for full schema).
    #[serde(default)]
    pub patch: Option<Value>,
}

/// Generate a validated single- or multi-page architecture preview
/// (persists pending proposal with 15m TTL; never auto-commits or returns approval secrets).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateArchitecturePreviewArgs {
    /// Natural-language architecture specification or PRD prompt.
    pub prompt: String,
    /// Optional target document ID (auto-generated if omitted).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional human-readable document title.
    #[serde(default)]
    pub document_title: Option<String>,
    /// Optional primary page ID for single-page synthesis.
    #[serde(default)]
    pub page_id: Option<String>,
    /// Multi-page synthesis mode (`auto` chooses based on prompt scope).
    #[serde(default)]
    pub spec_mode: Option<SpecModeArg>,
    /// Maximum pages to synthesize in multi-page mode.
    #[serde(default)]
    pub max_pages: Option<u8>,
    /// Optional AI provider preset override.
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional provider model ID override.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional saved model profile ID override.
    #[serde(default)]
    pub model_profile_id: Option<String>,
    /// Optional zero-based page index when inspecting a paginated multi-page preview.
    #[serde(default)]
    pub page_index: Option<usize>,
}

/// Commit a human-approved `mcp_proposal` or `long_spec_preview` proposal (`status=approved_by_human`).
/// Not for `mcp_restore_request`, `mcp_delete_request`, or `drift_sync_proposal`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitProposalArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Proposal ID (`mcp_proposal` or `long_spec_preview`) previously approved by human reviewer.
    pub proposal_id: String,
    /// Expected live document revision for optimistic CAS verification (`0` for pre-document drafts).
    pub expected_document_revision: u64,
    /// Optional approval token ID when supplied explicitly; omit after Web Canvas or CLI `proposals approve --mark-only`.
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportArchitectureArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Target export format.
    pub format: ExportFormatArg,
    /// Workspace-relative output path (absolute paths and `..` traversal are rejected).
    pub out_relative_path: String,
    /// Optional page ID for single-page formats (`svg`, `png`, `pdf`, `drawio`, `mermaid`).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Visual theme (`aws_official` only for `drawio_multipage`, `yaml`, `json`, `mermaid`).
    #[serde(default)]
    pub theme: Option<ThemePresetArg>,
    /// Edge routing style (default `orthogonal`).
    #[serde(default)]
    pub edge_routing: Option<EdgeRoutingArg>,
    /// Raster scale factor (`1.0..=4.0`, valid for `png`, `pdf`, and `pdf_multipage`; vector/text formats reject `scale != 1.0`).
    #[serde(default)]
    pub scale: Option<f32>,
    /// Enable strict AWS scope/profile checks prior to export.
    #[serde(default)]
    pub strict_aws: Option<bool>,
    /// Block export if validation reports any blocking error.
    #[serde(default)]
    pub block_on_errors: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListVersionsArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Maximum versions per page (`1..=200`, default `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Legacy zero-based item offset (mutually exclusive with `cursor`).
    #[serde(default)]
    pub offset: Option<usize>,
    /// Opaque pagination cursor.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Request or execute a human-approved historical version restore (`M-P1-2`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestRestoreVersionArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Historical version ID to restore (required when creating a new restore request; optional when executing `proposal_id`).
    #[serde(default)]
    pub version_id: Option<String>,
    /// Expected live document revision for optimistic CAS check.
    pub expected_document_revision: u64,
    /// Existing `mcp_restore_request` proposal ID to execute once human-approved via Web Canvas or CLI `proposals approve --mark-only`.
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// Optional approval token ID when supplied explicitly; omit when executing via `proposal_id`.
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListPagesArgs {
    /// Target architecture document ID.
    pub document_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiffVersionArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Historical version ID to diff against live state.
    pub version_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DuplicateDocumentArgs {
    /// Source architecture document ID to duplicate.
    pub document_id: String,
    /// Optional title override for the duplicated document.
    #[serde(default)]
    pub title: Option<String>,
}

/// Read-only logical Undo/Redo cursor status.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetHistoryStatusArgs {
    /// Target architecture document ID.
    pub document_id: String,
}

/// Propose adding, renaming, or deleting a page via human-approval proposal (never auto-commits).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposePageChangeArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Page mutation action.
    pub action: PageActionArg,
    /// Target page ID (required for `rename`/`delete`; optional safe slug for `add`).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Page display name (`1..=120` chars; required for `add`/`rename`).
    #[serde(default)]
    pub page_name: Option<String>,
    /// Optional flow direction for `add` (default `LR`).
    #[serde(default)]
    pub direction: Option<FlowDirectionArg>,
    /// Optional expected document revision for optimistic CAS pre-check.
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
}

/// Render bounded offline PNG visual preview for a live document or pending proposal (read-only).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RenderPreviewImageArgs {
    /// Live document ID to render (mutually exclusive with `proposal_id`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Pending or human-approved proposal ID to render (mutually exclusive with `document_id`).
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// Optional page ID within the target document (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Visual theme preset.
    #[serde(default)]
    pub theme: Option<ThemePresetArg>,
    /// Edge routing style (default `orthogonal`).
    #[serde(default)]
    pub edge_routing: Option<EdgeRoutingArg>,
    /// Raster scale factor in `0.5..=2.0` (auto-downscales if needed to fit <= 512 KiB frame).
    #[serde(default)]
    pub scale: Option<f32>,
}
