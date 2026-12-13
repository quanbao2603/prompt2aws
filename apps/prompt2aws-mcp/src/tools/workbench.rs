//! Workbench & creation MCP tool argument schemas and descriptors (`MCP-0`).

use p2a_application::SampleDocumentService;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::output_schemas::{
    CreateDocumentOutput, DiscoverPreviewOutput, EstimatePricingOutput, GenerateTerraformOutput,
    RenderLayoutSummaryOutput, RunSimulationOutput,
};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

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
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub strict_aws: bool,
    /// Target format: `terraform | cloudformation | cdk` (default `terraform`).
    #[serde(default)]
    pub format: Option<String>,
}

/// Optional per-node What-If SKU or quantity override for `p2a_estimate_pricing`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PricingWhatIfArg {
    pub node_id: String,
    #[serde(default)]
    pub sku: Option<String>,
    /// Non-negative finite quantity in `0.0..=10_000.0`.
    #[serde(default)]
    pub quantity: Option<f64>,
}

/// Run offline AWS monthly cost estimate with optional page filter and What-If overrides.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EstimatePricingArgs {
    pub document_id: String,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub what_if_overrides: Vec<PricingWhatIfArg>,
}

/// Run bounded discrete-event simulation.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunSimulationArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub initial_requests: Option<u32>,
    #[serde(default)]
    pub max_events: Option<u64>,
}

/// Read-only cloud discovery preview (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiscoverPreviewArgs {
    /// Target: `mock | ministack | ministack-live | aws-live`.
    #[serde(default)]
    pub target: Option<String>,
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
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub merge_into_document_id: Option<String>,
}

/// Compute layout quality summary (bounds + hard/soft metrics).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenderLayoutSummaryArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub strict_aws: bool,
}

pub(super) fn workbench_registered_tools() -> Vec<RegisteredTool> {
    let sample_keys = SampleDocumentService::list_sample_keys();
    let sample_list_str = sample_keys.join(" | ");

    let mut create_doc = build_tool::<CreateDocumentArgs>(
        "p2a_create_document",
        format!(
            "Create a new blank or Golden AWS sample architecture document in the local SQLite workspace (samples: {sample_list_str})."
        ),
        vec![ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotations {
            title: "Create Document".to_string(),
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
    );
    if let Some(sample_prop) = create_doc
        .descriptor
        .input_schema
        .get_mut("properties")
        .and_then(|p| p.get_mut("sample_id"))
        .and_then(|s| s.as_object_mut())
    {
        sample_prop.insert(
            "description".to_string(),
            json!(format!("Built-in sample template key: {sample_list_str}")),
        );
        sample_prop.insert("x-p2a-sample-keys".to_string(), json!(sample_keys));
    }

    vec![
        create_doc.with_output_schema::<CreateDocumentOutput>(),
        build_tool::<GenerateTerraformArgs>(
            "p2a_generate_terraform",
            "Generate deterministic offline Terraform HCL baseline preview + provenance (always requires_approval=true; never executes terraform apply).",
            vec![ToolToolset::Workbench],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Generate Terraform Preview".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<GenerateTerraformOutput>(),
        build_tool::<EstimatePricingArgs>(
            "p2a_estimate_pricing",
            "Run offline monthly AWS cost estimation returning itemized costs, container totals, and unpriced node IDs.",
            vec![ToolToolset::Workbench],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Estimate Pricing".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<EstimatePricingOutput>(),
        build_tool::<RunSimulationArgs>(
            "p2a_run_simulation",
            "Run deterministic bounded discrete-event simulation returning p50/p95/p99 latency metrics and bottleneck node IDs.",
            vec![ToolToolset::Workbench],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Run Architecture Simulation".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<RunSimulationOutput>(),
        build_tool::<DiscoverPreviewArgs>(
            "p2a_discover_preview",
            "Run cloud/MiniStack/mock discovery preview and persist durable pending_approval proposal (requires_approval=true; never auto-commits or returns approval secrets).",
            vec![ToolToolset::Workbench],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Discover Cloud Preview".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: true,
            },
        )
        .with_output_schema::<DiscoverPreviewOutput>(),
        build_tool::<RenderLayoutSummaryArgs>(
            "p2a_render_layout_summary",
            "Compute deterministic compound layout and return bounds, hard/soft quality metrics, and validation summary.",
            vec![ToolToolset::Workbench],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Render Layout Summary".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<RenderLayoutSummaryOutput>(),
    ]
}
