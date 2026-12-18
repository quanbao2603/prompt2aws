//! Workbench & creation MCP tool argument schemas and descriptors (`MCP-0`, `S3-5`).

use p2a_application::SampleDocumentService;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use super::enums::{DiscoveryTargetArg, DocumentFormatArg, IacFormatArg};
use super::output_schemas::{
    CreateDocumentOutput, DiscoverPreviewOutput, EstimatePricingOutput, GenerateTerraformOutput,
    ImportPreviewOutput, RenderLayoutSummaryOutput, RunSimulationOutput,
};
use super::profiles::ToolProfile;
use super::types::{
    build_tool, schema_value, ActionScope, McpToolAnnotationsSpec, McpToolEntry, McpToolHandlerFn,
    RegisteredTool, ToolExecutionPolicy, ToolToolset,
};
use crate::handlers::{discovery, documents, iac_sim, import_preview};
use crate::protocol::mcp_apps::{UI_URI_DIAGRAM_VIEWER, UI_URI_PROPOSAL_DIFF};
use crate::protocol::tool_router::ToolReplyPayload;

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

/// Run bounded discrete-event simulation.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunSimulationArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Deterministic PRNG seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Initial synthetic request volume (`1..=50_000`, default `200`).
    #[serde(default)]
    pub initial_requests: Option<u32>,
    /// Hard discrete-event step cap (`1..=500_000`, default `50_000`).
    #[serde(default)]
    pub max_events: Option<u64>,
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

fn create_document_description() -> String {
    let sample_list_str = SampleDocumentService::list_sample_keys().join(" | ");
    format!(
        "Create a new blank or Golden AWS sample architecture document in the local workspace (samples: {sample_list_str})."
    )
}

fn create_document_input_schema() -> Value {
    let sample_keys = SampleDocumentService::list_sample_keys();
    let sample_list_str = sample_keys.join(" | ");
    let mut schema = schema_value::<CreateDocumentArgs>();
    if let Some(sample_prop) = schema
        .get_mut("properties")
        .and_then(|p| p.get_mut("sample_id"))
        .and_then(|s| s.as_object_mut())
    {
        sample_prop.insert(
            "description".to_string(),
            json!(format!("Built-in sample template key: {sample_list_str}")),
        );
        sample_prop.insert("enum".to_string(), json!(sample_keys));
    }
    schema
}

pub(crate) const WORKBENCH_TOOL_ENTRIES: &[McpToolEntry] = &[
    build_tool::<CreateDocumentArgs>(
        "p2a_create_document",
        "Create a new blank or Golden AWS sample architecture document in the local workspace.",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Create Document",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::create_document(&c.commands(), c.ctx.actor(), args)
        }),
    )
    .with_description_fn(create_document_description)
    .with_input_schema_fn(create_document_input_schema)
    .with_output_schema::<CreateDocumentOutput>()
    .with_profiles(&[ToolProfile::Minimal, ToolProfile::Architect])
    .with_scopes(&[ActionScope::WorkspaceWrite]),
    build_tool::<GenerateTerraformArgs>(
        "p2a_generate_terraform",
        "Generate deterministic offline Terraform HCL baseline preview + provenance (always requires_approval=true; never executes terraform apply).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Generate Terraform Preview",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            iac_sim::generate_terraform(&c.queries(), &c.governance(), args)
        }),
    )
    .with_output_schema::<GenerateTerraformOutput>()
    .with_profiles(&[ToolProfile::Iac]),
    build_tool::<EstimatePricingArgs>(
        "p2a_estimate_pricing",
        "Run offline monthly AWS cost estimation returning itemized costs, container totals, and unpriced node IDs.",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Estimate Pricing",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                iac_sim::estimate_pricing(
                    &c.queries(),
                    &c.proposals(),
                    &c.pricing(),
                    c.ctx.policy(),
                    args,
                    c.cancel.as_check(),
                )
                .await
                .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<EstimatePricingOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Architect]),
    build_tool::<RunSimulationArgs>(
        "p2a_run_simulation",
        "Run deterministic bounded discrete-event simulation returning p50/p95/p99 latency metrics and bottleneck node IDs.",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Run Architecture Simulation",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            iac_sim::run_simulation(&c.queries(), &c.governance(), args, c.cancel)
        }),
    )
    .with_output_schema::<RunSimulationOutput>()
    .with_profiles(&[ToolProfile::Architect]),
    build_tool::<DiscoverPreviewArgs>(
        "p2a_discover_preview",
        "Run cloud/MiniStack/mock discovery preview and persist durable pending_approval proposal (requires_approval=true; never auto-commits or returns approval secrets).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Discover Cloud Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                discovery::discover_preview(c.discover_preview_deps(), args, c.cancel.as_check())
                    .await
                    .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<DiscoverPreviewOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_scopes(&[
        ActionScope::WorkspaceWrite,
        ActionScope::NetworkRead,
        ActionScope::ApprovalRequired,
    ])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<RenderLayoutSummaryArgs>(
        "p2a_render_layout_summary",
        "Compute deterministic compound layout and return bounds, hard/soft quality metrics, and validation summary.",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Render Layout Summary",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::render_layout_summary(&c.queries(), &c.render_export(), args, c.cancel)
        }),
    )
    .with_output_schema::<RenderLayoutSummaryOutput>()
    .with_ui_resource(UI_URI_DIAGRAM_VIEWER),
    build_tool::<ImportDrawioPreviewArgs>(
        "p2a_import_drawio_preview",
        "Parse and validate Draw.io mxfile XML into a canonical preview with fidelity report, persisting ONLY a pending_approval proposal (requires_approval=true; never auto-commits).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Import Draw.io Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            import_preview::import_drawio_preview(c.import_preview_deps(), args)
        }),
    )
    .with_output_schema::<ImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ImportDocumentPreviewArgs>(
        "p2a_import_document_preview",
        "Parse and validate canonical .p2a.yaml/.p2a.json content into a preview with fidelity report, persisting ONLY a pending_approval proposal (requires_approval=true; never auto-commits).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Import Document Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            import_preview::import_document_preview(c.import_preview_deps(), args)
        }),
    )
    .with_output_schema::<ImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
];

pub(super) fn workbench_registered_tools() -> Vec<RegisteredTool> {
    WORKBENCH_TOOL_ENTRIES
        .iter()
        .map(McpToolEntry::to_registered_tool)
        .collect()
}
