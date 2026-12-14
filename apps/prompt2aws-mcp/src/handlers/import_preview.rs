//! Preview-only Draw.io XML and canonical `.p2a.yaml`/`.p2a.json` import MCP handlers (`P2-2`).
//!
//! Strictly bounded input (`<= 2 MiB`), validated via `p2a-schema` + `p2a-validator`,
//! persists ONLY `pending_approval` in `runtime_runs` with fidelity report & `review_handoff`,
//! and NEVER commits directly to `documents`.

use p2a_application::{
    ApplicationError, DrawioImportOptions, ImportYamlOrJsonRequest, ProposalSubtype,
    RenderArchitectureRequest, MAX_IAC_PREVIEW_BYTES, MCP_PROPOSAL_RUN_KIND,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};

use crate::protocol::budget::sanitize_mcp_value;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{ImportDocumentPreviewArgs, ImportDrawioPreviewArgs};

impl McpExecutionContext {
    pub(crate) fn tool_import_drawio_preview(
        &self,
        args: ImportDrawioPreviewArgs,
    ) -> Result<Value, ToolExecError> {
        if args.xml.len() > MAX_IAC_PREVIEW_BYTES {
            return Err(ToolExecError::invalid_input(
                "INPUT_TOO_LARGE",
                format!(
                    "Draw.io XML payload ({} bytes) exceeds {} byte limit",
                    args.xml.len(),
                    MAX_IAC_PREVIEW_BYTES
                ),
            ));
        }
        if args.xml.trim().is_empty() {
            return Err(ToolExecError::invalid_input(
                "INVALID_INPUT",
                "Draw.io XML payload must not be empty",
            ));
        }
        let target_doc_id = args
            .document_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("imported-drawio")
            .to_string();
        let page_name = args
            .page_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Page-1")
            .to_string();
        let mut vopts = RenderArchitectureRequest::default().validator_options;
        vopts.strict_aws = args.strict_aws;

        let imported = self
            .shared
            .services
            .import_drawio_preview(
                args.xml.as_bytes(),
                &DrawioImportOptions {
                    document_id: target_doc_id.clone(),
                    page_name,
                    ..DrawioImportOptions::default()
                },
                vopts,
            )
            .map_err(ToolExecError::from_app_err)?;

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

        let has_errors = imported.validation.has_errors();
        let val_warnings = imported.validation.warnings().count();
        let val_errors = imported.validation.errors().count();
        let issues: Vec<Value> = imported
            .validation
            .issues
            .iter()
            .map(|i| {
                let mut v = json!(i);
                sanitize_mcp_value(&mut v);
                v
            })
            .collect();

        if has_errors {
            return Ok(json!({
                "status": "validation_failed",
                "committed": false,
                "requires_approval": true,
                "proposal_id": Value::Null,
                "document_id": imported.import.document.meta.id,
                "validation_errors": val_errors,
                "validation_warnings": val_warnings,
                "issues": issues,
                "fidelity_report": fidelity_report,
            }));
        }

        self.persist_import_preview_proposal(
            ProposalSubtype::ImportDrawio,
            "import_drawio",
            "mcp_import_drawio_preview",
            imported.import.document,
            fidelity_report,
            val_warnings,
            "Draw.io XML import preview",
        )
    }

    pub(crate) fn tool_import_document_preview(
        &self,
        args: ImportDocumentPreviewArgs,
    ) -> Result<Value, ToolExecError> {
        if args.content.len() > MAX_IAC_PREVIEW_BYTES {
            return Err(ToolExecError::invalid_input(
                "INPUT_TOO_LARGE",
                format!(
                    "document payload ({} bytes) exceeds {} byte limit",
                    args.content.len(),
                    MAX_IAC_PREVIEW_BYTES
                ),
            ));
        }
        if args.content.trim().is_empty() {
            return Err(ToolExecError::invalid_input(
                "INVALID_INPUT",
                "document payload must not be empty",
            ));
        }

        let now = unix_now_secs();
        let outcome = match self.shared.services.samples.import_yaml_or_json(
            None,
            ImportYamlOrJsonRequest {
                content: args.content,
                format: args.format.map(|f| f.as_str().to_string()),
                document_id_override: args.document_id,
                save: false,
            },
            &self.actor,
            now,
        ) {
            Ok(out) => out,
            Err(ApplicationError::ValidationBlocked { report }) => {
                let issues: Vec<Value> = report
                    .issues
                    .iter()
                    .map(|i| {
                        let mut v = json!(i);
                        sanitize_mcp_value(&mut v);
                        v
                    })
                    .collect();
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

        self.persist_import_preview_proposal(
            ProposalSubtype::GeneratePreview,
            "import_document",
            "mcp_import_document_preview",
            outcome.document,
            fidelity_report,
            val_warnings,
            "Canonical .p2a document import preview",
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_import_preview_proposal(
        &self,
        subtype: ProposalSubtype,
        subtype_label: &str,
        audit_action: &str,
        candidate: ArchitectureDocument,
        fidelity_report: Value,
        validation_warnings: usize,
        summary_label: &str,
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let doc_id = candidate.meta.id.clone();
        let existing = self
            .shared
            .services
            .workspace()
            .open_document(&doc_id)
            .map_err(ToolExecError::from_app_err)?;
        let (is_pre_doc, base_rev, base_fp) = match existing {
            Some(live_doc) => {
                let fp = fingerprint_topology(&live_doc)
                    .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
                (false, live_doc.document_revision, fp)
            }
            None => {
                let fp = fingerprint_topology(&candidate)
                    .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
                (true, 0, fp)
            }
        };

        let cand_topo_fp = fingerprint_topology(&candidate)
            .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
        let cand_full_fp = fingerprint_full(&candidate)
            .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
        let mut doc_summary = json!({
            "id": doc_id,
            "title": candidate.meta.title,
            "schema_version": candidate.schema_version,
            "spec_revision": candidate.spec_revision,
            "document_revision": candidate.document_revision,
            "topology_fingerprint": cand_topo_fp,
            "full_fingerprint": cand_full_fp,
            "page_count": candidate.pages.len(),
        });
        sanitize_mcp_value(&mut doc_summary);
        let diff_val = json!({
            "import_subtype": subtype_label,
            "is_pre_document_draft": is_pre_doc,
            "fidelity_report": fidelity_report,
            "document_summary": doc_summary,
        });
        let (proposal_id, expires_at) = self.persist_typed_proposal_record(
            subtype,
            is_pre_doc,
            &doc_id,
            base_rev,
            &base_fp,
            candidate,
            diff_val,
            &format!("{summary_label} ({doc_id})"),
            now,
        )?;

        self.audit(
            (!is_pre_doc).then_some(doc_id.as_str()),
            audit_action,
            "pending_approval",
            json!({
                "proposal_id": proposal_id,
                "document_id": doc_id,
                "is_pre_document_draft": is_pre_doc,
            }),
            now,
        )?;

        let review_handoff = self.build_review_handoff(Some(&doc_id), &proposal_id);
        Ok(json!({
            "status": "pending_approval",
            "committed": false,
            "requires_approval": true,
            "proposal_id": proposal_id,
            "kind": MCP_PROPOSAL_RUN_KIND,
            "proposal_subtype": subtype_label,
            "state_revision": 0,
            "expires_at_epoch_secs": expires_at,
            "document_id": doc_id,
            "base_revision": base_rev,
            "validation_errors": 0,
            "validation_warnings": validation_warnings,
            "fidelity_report": fidelity_report,
            "document_summary": doc_summary,
            "review_handoff": review_handoff,
        }))
    }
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
