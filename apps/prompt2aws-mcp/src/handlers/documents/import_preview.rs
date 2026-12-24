//! Preview-only Draw.io, Mermaid, and canonical `.p2a.yaml`/`.p2a.json` import MCP handlers (`P2-2`).
//!
//! Strictly bounded input (`<= 2 MiB`), validated via `p2a-schema` + `p2a-validator`,
//! persists ONLY `pending_approval` in `runtime_runs` with fidelity report & `review_handoff`,
//! and NEVER commits directly to `documents`.

use p2a_application::{
    ApplicationError, DocumentQueries, DrawioImportOptions, ImportArchitectureResult,
    ImportYamlOrJsonRequest, MermaidImportOptions, ProposalSubtype, ProposalWorkflowFacade,
    RenderArchitectureRequest, RenderExportFacade, MAX_IAC_PREVIEW_BYTES, MCP_PROPOSAL_RUN_KIND,
};
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument, ValidationReport};
use serde_json::{json, Value};

use crate::budget::sanitize_mcp_value;
use crate::handlers::proposal_store::{
    persist_typed_proposal_record, ProposalPersistenceDeps, TypedProposalRecordInput,
};
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::{McpEntropyView, McpPolicyView};
use crate::tools::{ImportDocumentPreviewArgs, ImportDrawioPreviewArgs, ImportMermaidPreviewArgs};

/// Narrow dependencies for Draw.io, Mermaid, and `.p2a` import preview tools (`S4-2`).
pub(crate) struct ImportPreviewDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub render_export: RenderExportFacade<'a>,
    pub policy_guard: McpPolicyView<'a>,
    pub nonce_source: McpEntropyView<'a>,
    pub actor: &'a ApprovalActor,
}

struct PersistImportPreviewInput<'a> {
    subtype: ProposalSubtype,
    subtype_label: &'a str,
    audit_action: &'a str,
    candidate: ArchitectureDocument,
    fidelity_report: Value,
    validation_warnings: usize,
    summary_label: &'a str,
}

fn validate_bounded_payload(payload: &str, label: &str) -> Result<(), ToolExecError> {
    if payload.len() > MAX_IAC_PREVIEW_BYTES {
        return Err(ToolExecError::invalid_input(
            "INPUT_TOO_LARGE",
            format!(
                "{label} payload ({} bytes) exceeds {} byte limit",
                payload.len(),
                MAX_IAC_PREVIEW_BYTES
            ),
        ));
    }
    if payload.trim().is_empty() {
        return Err(ToolExecError::invalid_input(
            "INVALID_INPUT",
            format!("{label} payload must not be empty"),
        ));
    }
    Ok(())
}

fn non_empty_or(raw: Option<&str>, default_val: &str) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_val)
        .to_string()
}

fn sanitized_issues(report: &ValidationReport) -> Vec<Value> {
    report
        .issues
        .iter()
        .map(|i| {
            let mut v = json!(i);
            sanitize_mcp_value(&mut v);
            v
        })
        .collect()
}

fn validation_failed_response(
    document_id: &str,
    report: &ValidationReport,
    fidelity_report: Value,
) -> Value {
    json!({
        "status": "validation_failed",
        "committed": false,
        "requires_approval": true,
        "proposal_id": Value::Null,
        "document_id": document_id,
        "validation_errors": report.errors().count(),
        "validation_warnings": report.warnings().count(),
        "issues": sanitized_issues(report),
        "fidelity_report": fidelity_report,
    })
}

fn handle_import_architecture_result(
    deps: ImportPreviewDeps<'_>,
    imported: ImportArchitectureResult,
    subtype: ProposalSubtype,
    subtype_label: &'static str,
    audit_action: &'static str,
    summary_label: &'static str,
) -> Result<Value, ToolExecError> {
    let sum = &imported.import.summary;
    let mapped_count = sum
        .containers_mapped
        .saturating_add(sum.nodes_mapped)
        .saturating_add(sum.edges_mapped)
        .saturating_add(sum.annotations_mapped);
    let unmapped_count = sum.opaque_cells_preserved.saturating_add(sum.cells_skipped);
    let opaque_warnings: Vec<Value> = imported
        .import
        .warnings
        .iter()
        .map(|w| serde_json::to_value(w).unwrap_or(Value::Null))
        .collect();
    let fidelity_report = json!({
        "fidelity": imported.import.fidelity,
        "mapped_count": mapped_count,
        "unmapped_count": unmapped_count,
        "containers_mapped": sum.containers_mapped,
        "nodes_mapped": sum.nodes_mapped,
        "edges_mapped": sum.edges_mapped,
        "annotations_mapped": sum.annotations_mapped,
        "opaque_cells_preserved": sum.opaque_cells_preserved,
        "opaque_pages_preserved": sum.opaque_pages_preserved,
        "cells_skipped": sum.cells_skipped,
        "opaque_warnings": opaque_warnings,
    });

    if imported.validation.has_errors() {
        return Ok(validation_failed_response(
            &imported.import.document.meta.id,
            &imported.validation,
            fidelity_report,
        ));
    }

    let validation_warnings = imported.validation.warnings().count();
    persist_import_preview_proposal(
        deps,
        PersistImportPreviewInput {
            subtype,
            subtype_label,
            audit_action,
            candidate: imported.import.document,
            fidelity_report,
            validation_warnings,
            summary_label,
        },
    )
}

pub(crate) fn import_drawio_preview(
    deps: ImportPreviewDeps<'_>,
    args: ImportDrawioPreviewArgs,
) -> Result<Value, ToolExecError> {
    validate_bounded_payload(&args.xml, "Draw.io XML")?;
    let target_doc_id = non_empty_or(args.document_id.as_deref(), "imported-drawio");
    let page_name = non_empty_or(args.page_name.as_deref(), "Page-1");
    let mut vopts = RenderArchitectureRequest::default().validator_options;
    vopts.strict_aws = args.strict_aws;
    let imported = deps
        .render_export
        .import_drawio_preview(
            args.xml.as_bytes(),
            &DrawioImportOptions {
                document_id: target_doc_id,
                page_name,
                ..DrawioImportOptions::default()
            },
            vopts,
        )
        .map_err(ToolExecError::from_app_err)?;

    handle_import_architecture_result(
        deps,
        imported,
        ProposalSubtype::ImportDrawio,
        "import_drawio",
        "mcp_import_drawio_preview",
        "Draw.io XML import preview",
    )
}

pub(crate) fn import_mermaid_preview(
    deps: ImportPreviewDeps<'_>,
    args: ImportMermaidPreviewArgs,
) -> Result<Value, ToolExecError> {
    validate_bounded_payload(&args.mermaid, "Mermaid")?;
    let target_doc_id = non_empty_or(args.document_id.as_deref(), "imported-mermaid");
    let page_name = non_empty_or(args.page_name.as_deref(), "Mermaid Import");
    let mut vopts = RenderArchitectureRequest::default().validator_options;
    vopts.strict_aws = args.strict_aws;
    let imported = deps
        .render_export
        .import_mermaid_preview(
            &args.mermaid,
            &MermaidImportOptions {
                document_id: target_doc_id,
                page_name,
                ..MermaidImportOptions::default()
            },
            vopts,
        )
        .map_err(ToolExecError::from_app_err)?;

    handle_import_architecture_result(
        deps,
        imported,
        ProposalSubtype::ImportMermaid,
        "import_mermaid",
        "mcp_import_mermaid_preview",
        "Mermaid import preview",
    )
}

pub(crate) fn import_document_preview(
    deps: ImportPreviewDeps<'_>,
    args: ImportDocumentPreviewArgs,
) -> Result<Value, ToolExecError> {
    validate_bounded_payload(&args.content, "document")?;
    let now = unix_now_secs();
    let outcome = match deps.render_export.preview_yaml_or_json(
        ImportYamlOrJsonRequest {
            content: args.content,
            format: args.format.map(|f| f.as_str().to_string()),
            document_id_override: args.document_id,
            save: false,
        },
        deps.actor,
        now,
    ) {
        Ok(out) => out,
        Err(ApplicationError::ValidationBlocked { report }) => {
            let issues = sanitized_issues(&report);
            return Ok(json!({
                "status": "validation_failed",
                "committed": false,
                "requires_approval": true,
                "proposal_id": Value::Null,
                "validation_errors": report.errors().count(),
                "validation_warnings": report.warnings().count(),
                "issues": issues,
                "fidelity_report": json!({
                    "fidelity": "lossless",
                    "mapped_count": 0,
                    "unmapped_count": 0,
                    "opaque_warnings": [],
                }),
            }));
        }
        Err(err) => return Err(ToolExecError::from_app_err(err)),
    };

    let (containers, nodes, edges, annotations) = count_doc_topology(&outcome.document);
    let mapped_count = containers
        .saturating_add(nodes)
        .saturating_add(edges)
        .saturating_add(annotations);
    let migration_warnings: Vec<Value> = serde_json::to_value(&outcome.migration)
        .ok()
        .and_then(|v| v.get("warnings").and_then(|w| w.as_array()).cloned())
        .unwrap_or_default();
    let fidelity_report = json!({
        "fidelity": "lossless",
        "mapped_count": mapped_count,
        "unmapped_count": 0usize,
        "containers_mapped": containers,
        "nodes_mapped": nodes,
        "edges_mapped": edges,
        "annotations_mapped": annotations,
        "opaque_cells_preserved": 0usize,
        "opaque_pages_preserved": 0usize,
        "cells_skipped": 0usize,
        "opaque_warnings": migration_warnings,
    });
    let val_warnings = outcome.validation.warnings().count();
    persist_import_preview_proposal(
        deps,
        PersistImportPreviewInput {
            subtype: ProposalSubtype::GeneratePreview,
            subtype_label: "import_document",
            audit_action: "mcp_import_document_preview",
            candidate: outcome.document,
            fidelity_report,
            validation_warnings: val_warnings,
            summary_label: "Canonical .p2a document import preview",
        },
    )
}

fn persist_import_preview_proposal(
    deps: ImportPreviewDeps<'_>,
    input: PersistImportPreviewInput<'_>,
) -> Result<Value, ToolExecError> {
    let now = unix_now_secs();
    let doc_id = input.candidate.meta.id.clone();
    let existing = deps
        .queries
        .get_document(&doc_id)
        .map_err(ToolExecError::from_app_err)?;
    let (is_pre_doc, base_rev, base_fp) = match existing {
        Some(live_doc) => {
            let fp = fingerprint_topology(&live_doc)
                .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
            (false, live_doc.document_revision, fp)
        }
        None => {
            let fp = fingerprint_topology(&input.candidate)
                .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
            (true, 0, fp)
        }
    };

    let cand_topo_fp = fingerprint_topology(&input.candidate)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let cand_full_fp = fingerprint_full(&input.candidate)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let mut doc_summary = json!({
        "id": doc_id,
        "title": input.candidate.meta.title,
        "schema_version": input.candidate.schema_version,
        "spec_revision": input.candidate.spec_revision,
        "document_revision": input.candidate.document_revision,
        "topology_fingerprint": cand_topo_fp,
        "full_fingerprint": cand_full_fp,
        "page_count": input.candidate.pages.len(),
    });
    sanitize_mcp_value(&mut doc_summary);
    let diff_val = json!({
        "import_subtype": input.subtype_label,
        "is_pre_document_draft": is_pre_doc,
        "fidelity_report": input.fidelity_report,
        "document_summary": doc_summary,
    });
    let persist_deps = ProposalPersistenceDeps {
        proposals: deps.proposals,
        nonce_source: deps.nonce_source,
        actor: deps.actor,
    };
    let summary = format!("{} ({doc_id})", input.summary_label);
    let (proposal_id, expires_at) = persist_typed_proposal_record(
        &persist_deps,
        TypedProposalRecordInput {
            subtype: input.subtype,
            is_pre_document_draft: is_pre_doc,
            base_doc_id: &doc_id,
            base_rev,
            base_fp: &base_fp,
            candidate: input.candidate,
            diff_val,
            summary: &summary,
            now,
        },
    )?;

    deps.policy_guard.audit(
        deps.actor,
        (!is_pre_doc).then_some(doc_id.as_str()),
        input.audit_action,
        "pending_approval",
        json!({
            "proposal_id": proposal_id,
            "document_id": doc_id,
            "is_pre_document_draft": is_pre_doc,
        }),
        now,
    )?;

    let review_handoff = deps
        .policy_guard
        .build_review_handoff(Some(&doc_id), &proposal_id);
    Ok(json!({
        "status": "pending_approval",
        "committed": false,
        "requires_approval": true,
        "proposal_id": proposal_id,
        "kind": MCP_PROPOSAL_RUN_KIND,
        "proposal_subtype": input.subtype_label,
        "state_revision": 0,
        "expires_at_epoch_secs": expires_at,
        "document_id": doc_id,
        "base_revision": base_rev,
        "validation_errors": 0,
        "validation_warnings": input.validation_warnings,
        "fidelity_report": input.fidelity_report,
        "document_summary": doc_summary,
        "review_handoff": review_handoff,
    }))
}

fn count_doc_topology(doc: &ArchitectureDocument) -> (usize, usize, usize, usize) {
    doc.pages.iter().fold((0, 0, 0, 0), |acc, p| {
        (
            acc.0.saturating_add(p.topology.containers.len()),
            acc.1.saturating_add(p.topology.nodes.len()),
            acc.2.saturating_add(p.topology.edges.len()),
            acc.3.saturating_add(p.topology.annotations.len()),
        )
    })
}
