//! Core workbench MCP tool argument schemas (`MCP-0`, `S3-5`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::super::enums::{DiscoveryTargetArg, DocumentFormatArg, IacFormatArg};

/// Create a blank or AWS-sample architecture document.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDocumentArgs {
    /// Optional document ID (defaults to sample ID or generated slug).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Human-readable architecture title.
    #[serde(default)]
    pub title: Option<String>,
    /// Canonical sample key from `SampleDocumentService::list_sample_keys()`.
    #[serde(default)]
    pub sample_id: Option<String>,
}

/// Generate deterministic offline IaC baseline preview (`terraform | cloudformation | cdk`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateTerraformArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Enforce strict AWS scope checks prior to generation.
    #[serde(default)]
    pub strict_aws: bool,
    /// Target IaC output format (defaults to `terraform`).
    #[serde(default)]
    pub format: Option<IacFormatArg>,
}

/// Optional per-node What-If SKU or quantity override for `p2a_estimate_pricing`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PricingWhatIfArg {
    /// Target topology node ID.
    pub node_id: String,
    /// Optional SKU / instance-type override (e.g. `t3.medium`).
    #[serde(default)]
    pub sku: Option<String>,
    /// Non-negative finite quantity in `0.0..=10_000.0`.
    #[serde(default)]
    pub quantity: Option<f64>,
}

/// Run offline AWS monthly cost estimate with optional page filter and What-If overrides.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EstimatePricingArgs {
    /// Target live architecture document ID (mutually exclusive with `proposal_id`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional pending/approved proposal ID to estimate candidate cost read-only (mutually exclusive with `document_id`).
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// Optional AWS region override (defaults to document AWS profile or `us-east-1`).
    #[serde(default)]
    pub region: Option<String>,
    /// Optional page ID filter.
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional RAM-only per-node What-If SKU/quantity overrides.
    #[serde(default)]
    pub what_if_overrides: Vec<PricingWhatIfArg>,
    /// Optional workload preset (`dev_mvp` | `staging` | `production` | `custom`).
    #[serde(default)]
    pub workload_preset: Option<String>,
    /// Optional monthly USD budget threshold (tightened fail-closed against workspace policy ceiling).
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    /// Query live AWS Price List API online instead of offline baseline.
    #[serde(default)]
    pub online: bool,
    /// Optional AWS CLI profile name when `online=true`.
    #[serde(default)]
    pub profile: Option<String>,
    /// Bypass SQLite v9 quote cache when `online=true`.
    #[serde(default)]
    pub force_refresh: bool,
}

/// Read-only cloud discovery preview (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiscoverPreviewArgs {
    /// Discovery target source (defaults to `mock`).
    #[serde(default)]
    pub target: Option<DiscoveryTargetArg>,
    /// AWS region to scan (defaults to `us-east-1`).
    #[serde(default)]
    pub region: Option<String>,
    /// Optional AWS CLI profile name (`[A-Za-z0-9_.-]{1,64}`) for `aws-live` discovery.
    #[serde(default)]
    pub profile: Option<String>,
    /// Optional AWS service slugs to discover (empty = all supported services).
    #[serde(default)]
    pub requested_services: Option<Vec<String>>,
    /// Optional loopback MiniStack HTTP endpoint (`http://127.0.0.1:4566`, `localhost`, or `[::1]`).
    #[serde(default)]
    pub ministack_endpoint: Option<String>,
    /// Target document ID for pre-document discovery preview.
    #[serde(default)]
    pub document_id: Option<String>,
    /// Existing document ID to merge discovered resources into without removing pinned nodes.
    #[serde(default)]
    pub merge_into_document_id: Option<String>,
}

/// Compute layout quality summary (bounds + hard/soft metrics).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenderLayoutSummaryArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID scope (defaults to all pages).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Enable strict AWS profile validation prior to layout.
    #[serde(default)]
    pub strict_aws: bool,
}

/// Preview-only Draw.io `mxfile` XML import (`requires_approval: true`; persists `pending_approval` proposal only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportDrawioPreviewArgs {
    /// Draw.io `mxfile` XML payload (bounded <= 2 MiB).
    pub xml: String,
    /// Optional target document ID (creates pre-doc draft or overwrite proposal when existing).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional default page name when importing single-page XML.
    #[serde(default)]
    pub page_name: Option<String>,
    /// Enable strict AWS scope/profile validation rules on imported nodes.
    #[serde(default)]
    pub strict_aws: bool,
}

/// Preview-only canonical `.p2a.yaml` or `.p2a.json` import (`requires_approval: true`; persists `pending_approval` proposal only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportDocumentPreviewArgs {
    /// Canonical `.p2a.yaml` or `.p2a.json` document content (bounded <= 2 MiB).
    pub content: String,
    /// Optional explicit format (`yaml` or `json`, defaults to `yaml`).
    #[serde(default)]
    pub format: Option<DocumentFormatArg>,
    /// Optional target document ID override.
    #[serde(default)]
    pub document_id: Option<String>,
}
