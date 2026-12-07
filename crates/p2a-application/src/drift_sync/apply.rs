//! Approval-gated drift sync execution with source digest recheck, immutable direction/target
//! binding, and durable multi-file Terraform bundle staging (`ADR-013`, `SPEC.md §3.6`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, AuditEventRecord, DriftSyncIntentRecord, NeverCancelled,
    PortError, ProposalRecord, ProposalTerminalReceipt, ProposedAction, RunCasSpec,
    MAX_IAC_FILE_BYTES,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::{
    sha256_prefixed, DriftSyncApplyOutcome, DriftSyncApplyRequest, DriftSyncDeps,
    DriftSyncDirection, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use crate::iac_service::IacService;
use crate::render_export_service::{LayoutService, RenderArchitectureRequest};
use crate::workspace_service::{next_audit_event_id, AtomicCommitSpec, WorkspaceDocumentService};
use crate::ApplicationError;

pub(crate) fn apply_drift_sync(
    deps: &DriftSyncDeps<'_>,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    if matches!(
        req.actor,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    ) {
        return Err(ApplicationError::ApprovalRejected {
            reason: "MCP/AI agents cannot approve or apply drift sync proposals".to_string(),
        });
    }

    let run =
        deps.runs
            .get_proposal(&req.proposal_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("drift proposal '{}' not found", req.proposal_id),
            })?;
    if run.kind != DRIFT_SYNC_PROPOSAL_RUN_KIND || run.target_document_id != req.document_id {
        return Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: format!(
                "drift proposal '{}' does not belong to document",
                req.proposal_id
            ),
        });
    }
    if run.status != "pending_approval" && run.status != "approved_by_human" {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!("drift proposal already finalized (status='{}')", run.status),
        });
    }
    if run
        .expires_at_epoch_secs
        .is_some_and(|exp| req.now_epoch_secs >= exp)
    {
        return Err(ApplicationError::InvalidInput {
            code: "PROPOSAL_EXPIRED",
            message: "drift proposal expired".to_string(),
        });
    }

    verify_immutable_drift_binding(&run, req)?;
    verify_live_source_digest(deps, &run)?;

    let ws = WorkspaceDocumentService::new(deps.docs, deps.versions, deps.audit, deps.policy);
    let live_doc =
        ws.open_document(&req.document_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            })?;
    let live_fp = fingerprint_topology(&live_doc)?;
    if live_doc.document_revision != req.expected_document_revision
        || live_fp != req.base_topology_fingerprint
    {
        return Err(ApplicationError::EditGateConflict {
            expected_revision: req.expected_document_revision,
            actual_revision: live_doc.document_revision,
            expected_fingerprint: req.base_topology_fingerprint.clone(),
            actual_fingerprint: live_fp,
        });
    }

    let target_label = req
        .target_rel_path
        .as_deref()
        .or_else(|| run.artifact.get("target_rel_path").and_then(|v| v.as_str()))
        .or_else(|| run.artifact.get("source_rel_path").and_then(|v| v.as_str()))
        .unwrap_or(&req.document_id);
    if deps
        .policy
        .evaluate_approval(
            &req.actor,
            &ProposedAction::DriftSyncApply {
                direction: req.direction.as_str().to_string(),
                target: target_label.to_string(),
            },
        )
        .is_denied()
    {
        return Err(ApplicationError::ApprovalRejected {
            reason: "policy denied drift_sync_apply for this actor".to_string(),
        });
    }

    deps.verifier
        .verify_and_consume(
            &req.approval_token,
            &req.proposal_id,
            ApprovalAction::DriftSyncApply,
            &req.approval_token.actor,
            &req.document_id,
            req.expected_document_revision,
            &req.base_topology_fingerprint,
            req.now_epoch_secs,
        )
        .map_err(|err| ApplicationError::ApprovalRejected {
            reason: err.message,
        })?;

    match req.direction {
        DriftSyncDirection::IacToDiagram => apply_iac_to_diagram(deps, &ws, &run, &live_doc, req),
        DriftSyncDirection::DiagramToIac => {
            apply_diagram_to_iac(deps, &run, &live_doc, &live_fp, req)
        }
    }
}

fn verify_immutable_drift_binding(
    run: &ProposalRecord,
    req: &DriftSyncApplyRequest,
) -> Result<(), ApplicationError> {
    if let Some(persisted_dir) = run.artifact.get("direction").and_then(|v| v.as_str()) {
        if persisted_dir != "both" && persisted_dir != req.direction.as_str() {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!(
                    "drift direction '{}' does not match persisted proposal direction '{persisted_dir}'",
                    req.direction.as_str()
                ),
            });
        }
    }
    if let Some(requested_target) = req
        .target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let persisted_target = run
            .artifact
            .get("target_rel_path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(expected_target) = persisted_target {
            if requested_target != expected_target {
                return Err(ApplicationError::ApprovalRejected {
                    reason: format!(
                        "target_rel_path '{requested_target}' does not match persisted target '{expected_target}'"
                    ),
                });
            }
        }
    }
    Ok(())
}

fn verify_live_source_digest(
    deps: &DriftSyncDeps<'_>,
    run: &ProposalRecord,
) -> Result<(), ApplicationError> {
    let Some(rel_path) = run.artifact.get("source_rel_path").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let Some(expected_fp) = run
        .artifact
        .get("source_fingerprint")
        .and_then(|v| v.as_str())
    else {
        return Ok(());
    };
    let content = deps
        .workspace_iac
        .read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES)
        .map_err(|err| ApplicationError::Conflict {
            code: "DRIFT_SOURCE_STALE",
            message: format!("workspace IaC source '{rel_path}' could not be re-read: {err}"),
        })?;
    let live_fp = sha256_prefixed(content.as_bytes());
    if live_fp != expected_fp {
        return Err(ApplicationError::Conflict {
            code: "DRIFT_SOURCE_STALE",
            message: format!(
                "workspace IaC source '{rel_path}' changed after proposal creation (expected {expected_fp}, found {live_fp})"
            ),
        });
    }
    Ok(())
}

fn apply_iac_to_diagram(
    deps: &DriftSyncDeps<'_>,
    ws: &WorkspaceDocumentService<'_>,
    run: &ProposalRecord,
    live_doc: &ArchitectureDocument,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let raw_patch = run.artifact.get("topology_patch").cloned().ok_or_else(|| {
        ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing topology_patch in drift proposal".to_string(),
        }
    })?;
    let patch: TopologyPatch =
        serde_json::from_value(raw_patch).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: format!("invalid topology_patch in drift proposal: {e}"),
        })?;
    let mut next_doc = match apply_topology_patch(live_doc, &patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
        Ok(PatchApplyOutcome::Conflict { conflict }) => {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: req.expected_document_revision,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: req.base_topology_fingerprint.clone(),
                actual_fingerprint: conflict.message,
            });
        }
        Err(err) => return Err(ApplicationError::Schema(err)),
    };

    let catalog_snap = deps.catalog.snapshot();
    let validation =
        ArchitectureValidator::new(&catalog_snap).validate(&next_doc, ValidatorOptions::default());
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    next_doc.document_revision = live_doc.document_revision.saturating_add(1);
    let next_doc = canonicalize_document(&next_doc);
    LayoutService::new(&catalog_snap).render_architecture_cancellable(
        &next_doc,
        &RenderArchitectureRequest {
            page_id: Some(patch.target_page_id.clone()),
            ..Default::default()
        },
        &NeverCancelled,
    )?;

    let new_fp = fingerprint_topology(&next_doc)?;
    let proposer = run
        .artifact
        .get("proposer_actor")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let receipt = ProposalTerminalReceipt {
        run_id: req.proposal_id.clone(),
        target_document_id: req.document_id.clone(),
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        terminal_status: "applied".to_string(),
        state_revision: run.state_revision.saturating_add(1),
        proposer_actor: proposer,
        reviewer_actor: Some(req.actor.audit_label()),
        executor_actor: Some(req.actor.audit_label()),
        summary_redacted: format!("Drift sync (IaC -> Diagram): {}", patch.summary),
        result_metadata_json: serde_json::json!({
            "document_id": req.document_id,
            "document_revision": next_doc.document_revision,
            "topology_fingerprint": new_fp,
            "direction": "iac_to_diagram",
        }),
        created_at_epoch_secs: run.created_at_epoch_secs,
        decided_at_epoch_secs: req.now_epoch_secs,
        retain_until_epoch_secs: req.now_epoch_secs.saturating_add(7 * 86_400),
    };
    let (summary, version) = ws.commit_document_atomic_with_v6_run_cas(
        AtomicCommitSpec {
            expected_revision: Some(live_doc.document_revision),
            document: &next_doc,
            actor: &req.actor,
            summary: &format!("Drift sync (IaC -> Diagram): {}", patch.summary),
            parent_version_id: None,
            audit_action: "drift_sync_apply",
            audit_details: serde_json::json!({
                "proposal_id": req.proposal_id,
                "direction": "iac_to_diagram",
                "request_id": req.request_id,
                "document_revision": next_doc.document_revision,
            }),
            run_cas: None,
            now_epoch_secs: req.now_epoch_secs,
        },
        RunCasSpec {
            run_id: &req.proposal_id,
            expected_status: &run.status,
            expected_state_revision: run.state_revision,
            new_status: "applied",
            now_epoch_secs: req.now_epoch_secs,
            terminal_receipt: Some(&receipt),
        },
    )?;

    Ok(DriftSyncApplyOutcome {
        proposal_id: req.proposal_id.clone(),
        direction: DriftSyncDirection::IacToDiagram,
        document_id: req.document_id.clone(),
        document_revision: next_doc.document_revision,
        topology_fingerprint: new_fp,
        approval_token_id: req.approval_token.token_id.clone(),
        committed_document: Some(next_doc),
        summary: Some(summary),
        version: Some(version),
        written_rel_paths: Vec::new(),
    })
}

fn apply_diagram_to_iac(
    deps: &DriftSyncDeps<'_>,
    run: &ProposalRecord,
    live_doc: &ArchitectureDocument,
    live_fp: &str,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let source_kind = run
        .artifact
        .get("source_kind")
        .and_then(|v| v.as_str())
        .unwrap_or("terraform");
    if !matches!(
        source_kind.trim().to_ascii_lowercase().as_str(),
        "terraform" | "terraform_hcl" | "terraform_source" | "hcl"
    ) {
        return Err(ApplicationError::Port(PortError::not_supported(format!(
            "UNSUPPORTED: diagram_to_iac sync apply currently supports only Terraform HCL targets (got '{source_kind}')"
        ))));
    }

    let target_rel_path = req
        .target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| run.artifact.get("target_rel_path").and_then(|v| v.as_str()))
        .or_else(|| run.artifact.get("source_rel_path").and_then(|v| v.as_str()))
        .unwrap_or("main.tf")
        .to_string();

    let iac_svc = IacService::new(Arc::clone(deps.catalog), None);
    let bundle = iac_svc.generate_terraform_bundle(live_doc, None, Default::default())?;
    let hcl_report = iac_svc.validate_hcl_offline(&bundle.files);
    if !hcl_report.valid {
        return Err(ApplicationError::InvalidInput {
            code: "IAC_BUNDLE_INVALID",
            message: format!(
                "generated Terraform bundle failed offline HCL validation with {} diagnostic(s)",
                hcl_report.diagnostics.len()
            ),
        });
    }

    let prefix = resolve_target_dir_prefix(&target_rel_path);
    let custom_main_target = target_rel_path
        .rsplit('/')
        .next()
        .is_some_and(|leaf| leaf.ends_with(".tf") && leaf != "main.tf");
    let mut staged_files: Vec<(String, String)> = Vec::with_capacity(bundle.files.len());
    let mut manifest_files = Vec::with_capacity(bundle.files.len());
    for (fname, content) in bundle.files {
        let rel = if fname == "main.tf" && custom_main_target {
            target_rel_path.clone()
        } else if prefix.is_empty() {
            fname
        } else {
            format!("{prefix}/{fname}")
        };
        let digest = sha256_prefixed(content.as_bytes());
        manifest_files.push(serde_json::json!({
            "rel_path": rel,
            "sha256": digest,
            "bytes": content.len(),
        }));
        staged_files.push((rel, content));
    }
    let written_rel_paths: Vec<String> = staged_files.iter().map(|(p, _)| p.clone()).collect();

    let Some(drift_intents) = deps.drift_intents else {
        return Err(ApplicationError::Port(PortError::not_configured(
            "DriftIntentRepository is required for durable diagram_to_iac sync",
        )));
    };

    let intent_id = format!("dint_{}_{}", req.proposal_id, req.now_epoch_secs);
    let intent = DriftSyncIntentRecord {
        intent_id: intent_id.clone(),
        proposal_id: req.proposal_id.clone(),
        document_id: req.document_id.clone(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: target_rel_path.clone(),
        expected_state_revision: run.state_revision,
        bundle_manifest_json: serde_json::json!({ "files": manifest_files }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: req.now_epoch_secs,
        updated_at_epoch_secs: req.now_epoch_secs,
    };
    drift_intents.save_drift_intent(&intent)?;

    if let Err(err) = deps.workspace_iac.write_iac_files_atomic(&staged_files) {
        let _ = drift_intents.update_drift_intent_state(
            &intent_id,
            "pending_fs",
            "rolled_back",
            req.now_epoch_secs,
        );
        return Err(ApplicationError::Port(err));
    }

    drift_intents.update_drift_intent_state(
        &intent_id,
        "pending_fs",
        "fs_promoted",
        req.now_epoch_secs,
    )?;

    let actor_label = req.actor.audit_label();
    let proposer = run
        .artifact
        .get("proposer_actor")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let receipt = ProposalTerminalReceipt {
        run_id: req.proposal_id.clone(),
        target_document_id: req.document_id.clone(),
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        terminal_status: "applied".to_string(),
        state_revision: run.state_revision.saturating_add(1),
        proposer_actor: proposer,
        reviewer_actor: Some(actor_label.clone()),
        executor_actor: Some(actor_label.clone()),
        summary_redacted: format!(
            "Drift sync (Diagram -> IaC): wrote {} file(s)",
            written_rel_paths.len()
        ),
        result_metadata_json: serde_json::json!({
            "document_id": req.document_id,
            "document_revision": live_doc.document_revision,
            "topology_fingerprint": live_fp,
            "direction": "diagram_to_iac",
            "written_rel_paths": written_rel_paths,
        }),
        created_at_epoch_secs: run.created_at_epoch_secs,
        decided_at_epoch_secs: req.now_epoch_secs,
        retain_until_epoch_secs: req.now_epoch_secs.saturating_add(7 * 86_400),
    };
    let audit_event = AuditEventRecord {
        event_id: next_audit_event_id(
            Some(&req.document_id),
            &actor_label,
            "drift_sync_apply",
            req.now_epoch_secs,
        ),
        document_id: Some(req.document_id.clone()),
        actor: actor_label,
        action: "drift_sync_apply".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({
            "proposal_id": req.proposal_id,
            "direction": "diagram_to_iac",
            "request_id": req.request_id,
            "written_rel_paths": written_rel_paths,
        }),
        created_at_epoch_secs: req.now_epoch_secs,
    };

    drift_intents.complete_drift_intent_with_run_cas(
        &intent_id,
        "fs_promoted",
        RunCasSpec {
            run_id: &req.proposal_id,
            expected_status: &run.status,
            expected_state_revision: run.state_revision,
            new_status: "applied",
            now_epoch_secs: req.now_epoch_secs,
            terminal_receipt: Some(&receipt),
        },
        &audit_event,
    )?;

    Ok(DriftSyncApplyOutcome {
        proposal_id: req.proposal_id.clone(),
        direction: DriftSyncDirection::DiagramToIac,
        document_id: req.document_id.clone(),
        document_revision: live_doc.document_revision,
        topology_fingerprint: live_fp.to_string(),
        approval_token_id: req.approval_token.token_id.clone(),
        committed_document: None,
        summary: None,
        version: None,
        written_rel_paths,
    })
}

fn resolve_target_dir_prefix(target_rel_path: &str) -> String {
    let normalized = target_rel_path.trim().replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return String::new();
    }
    if trimmed.to_ascii_lowercase().ends_with(".tf") {
        match trimmed.rsplit_once('/') {
            Some((parent, _)) => parent.to_string(),
            None => String::new(),
        }
    } else {
        trimmed.to_string()
    }
}
