//! Workbench & creation MCP tool argument schemas and descriptors (`MCP-0`, `S3-5`).

use p2a_application::SampleDocumentService;
use serde_json::{json, Value};

use super::args::workbench::{
    GenerateSpecArgs, ImportMermaidPreviewArgs, MiniStackSandboxArgs, RunSimulationArgs,
};
pub use super::args::workbench_core::*;
use super::registry_entry::{build_tool, McpToolEntry};
use super::schemas::{
    CreateDocumentOutput, DiscoverPreviewOutput, EstimatePricingOutput, GenerateSpecOutput,
    GenerateTerraformOutput, ImportPreviewOutput, MiniStackSandboxOutput,
    RenderLayoutSummaryOutput, RunSimulationOutput,
};
use super::types::{
    schema_value, ActionScope, McpToolAnnotationsSpec, RegisteredTool, ToolExecutionPolicy,
    ToolProfile, ToolToolset, UI_URI_DIAGRAM_VIEWER, UI_URI_PROPOSAL_DIFF,
};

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
        false,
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
        false,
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
        true,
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
        false,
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
        true,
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
        false,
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
        false,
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
        false,
    )
    .with_output_schema::<ImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ImportMermaidPreviewArgs>(
        "p2a_import_mermaid_preview",
        "Parse and validate Mermaid flowchart/sequenceDiagram source into a canonical preview with fidelity report, persisting ONLY a pending_approval proposal (requires_approval=true; never auto-commits).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Import Mermaid Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        false,
    )
    .with_output_schema::<ImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Architect, ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<GenerateSpecArgs>(
        "p2a_generate_spec",
        "Generate a deterministic offline Markdown Architecture Specification (overview, topology, flows, Well-Architected review, and monthly BOM) from a document (read-only).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Generate Architecture Specification",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        false,
    )
    .with_output_schema::<GenerateSpecOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Architect]),
    build_tool::<MiniStackSandboxArgs>(
        "p2a_ministack_sandbox",
        "Plan, idempotently deploy, tear down, run an interactive console action, or hybrid-simulate local MiniStack sandbox resources (strictly loopback-only 127.0.0.1/localhost/[::1]).",
        &[ToolToolset::Workbench],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "MiniStack Local Sandbox",
            read_only_hint: false,
            destructive_hint: true,
            idempotent_hint: false,
            open_world_hint: true,
        },
        true,
    )
    .with_output_schema::<MiniStackSandboxOutput>()
    .with_profiles(&[ToolProfile::Architect, ToolProfile::Iac])
    .with_scopes(&[ActionScope::WorkspaceWrite, ActionScope::NetworkRead]),
];

pub(super) fn workbench_registered_tools() -> Vec<RegisteredTool> {
    WORKBENCH_TOOL_ENTRIES
        .iter()
        .map(McpToolEntry::to_registered_tool)
        .collect()
}
