//! Diagram -> IaC atomic bundle staging, promotion, and digest verification (`ADR-017`).

use std::sync::Arc;

use p2a_ports::{
    AuditEventRecord, DriftSyncIntentRecord, PortError, PortErrorCategory, ProposalRecord,
    ProposalTerminalReceipt, RunCasSpec, WorkspaceLeaseGuard,
};
use p2a_schema::ArchitectureDocument;

use super::manifest::{
    capture_prior_manifest, record_drift_audit_warning, verify_disk_matches_files,
    verify_disk_matches_prior, DriftAuditWarning,
};
use super::{
    sha256_prefixed, DriftSyncApplyOutcome, DriftSyncApplyRequest, DriftSyncDeps,
    DriftSyncDirection, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use crate::catalog_service::CatalogService;
use crate::render_export::iac_service::IacService;
use crate::ApplicationError;

pub(crate) fn is_terraform_hcl_source_kind(source_kind: &str) -> bool {
    matches!(
        source_kind.trim().to_ascii_lowercase().as_str(),
        "terraform" | "terraform_hcl" | "terraform_source" | "hcl"
    )
}

pub(crate) fn resolve_bundle_target_paths(
    file_names: impl IntoIterator<Item = String>,
    target_rel_path: &str,
) -> Vec<String> {
    let prefix = resolve_target_dir_prefix(target_rel_path);
    let custom_main_target = target_rel_path
        .rsplit('/')
        .next()
        .is_some_and(|leaf| leaf.ends_with(".tf") && leaf != "main.tf");
    file_names
        .into_iter()
        .map(|fname| {
            if fname == "main.tf" && custom_main_target {
                target_rel_path.to_string()
            } else if prefix.is_empty() {
                fname
            } else {
                format!("{prefix}/{fname}")
            }
        })
        .collect()
}

pub(crate) fn preview_diagram_to_iac_target_files(
    catalog: &Arc<CatalogService>,
    doc: &ArchitectureDocument,
    source_kind: &str,
    target_rel_path: &str,
    page_id: Option<&str>,
) -> Vec<String> {
    if !is_terraform_hcl_source_kind(source_kind) {
        return Vec::new();
    }
    let iac_svc = IacService::new(Arc::clone(catalog), None);
    let Ok(bundle) = iac_svc.generate_terraform_bundle(doc, page_id, Default::default()) else {
        return Vec::new();
    };
    resolve_bundle_target_paths(bundle.files.into_keys(), target_rel_path)
}

pub(crate) fn apply_diagram_to_iac(
    deps: &DriftSyncDeps<'_>,
    run: &ProposalRecord,
    live_doc: &ArchitectureDocument,
    live_fp: &str,
    req: &DriftSyncApplyRequest,
    _lease: Option<&WorkspaceLeaseGuard>,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let source_kind = run
        .artifact
        .get("source_kind")
        .and_then(|v| v.as_str())
        .unwrap_or("terraform");
    if !is_terraform_hcl_source_kind(source_kind) {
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

    let target_page_id = run
        .artifact
        .get("page_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let iac_svc = IacService::new(Arc::clone(deps.catalog), None);
    let bundle = iac_svc.generate_terraform_bundle(live_doc, target_page_id, Default::default())?;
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

    let staged_files: Vec<(String, String)> =
        resolve_bundle_target_paths(bundle.files.keys().cloned(), &target_rel_path)
            .into_iter()
            .zip(bundle.files.into_values())
            .collect();
    let mut manifest_files = Vec::with_capacity(staged_files.len());
    for (rel, content) in &staged_files {
        let digest = sha256_prefixed(content.as_bytes());
        manifest_files.push(serde_json::json!({
            "rel_path": rel,
            "sha256": digest,
            "bytes": content.len(),
        }));
    }
    let written_rel_paths: Vec<String> = staged_files.iter().map(|(p, _)| p.clone()).collect();

    let Some(iac_writer) = deps.iac_writer else {
        return Err(ApplicationError::Port(PortError::not_configured(
            "WorkspaceIacWriter is required for durable diagram_to_iac sync",
        )));
    };
    let Some(drift_intents) = deps.drift_intents else {
        return Err(ApplicationError::Port(PortError::not_configured(
            "DriftIntentRepository is required for durable diagram_to_iac sync",
        )));
    };

    let prior_manifest = capture_prior_manifest(deps.iac_reader, &staged_files)?;
    let intent_id = format!("dint_{}_{}", req.proposal_id, req.now_epoch_secs);
    let actor_label = req.actor.audit_label();
    let intent = DriftSyncIntentRecord {
        intent_id: intent_id.clone(),
        proposal_id: req.proposal_id.clone(),
        document_id: req.document_id.clone(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: target_rel_path.clone(),
        expected_state_revision: run.state_revision,
        bundle_manifest_json: serde_json::json!({
            "schema_version": 2,
            "files": manifest_files,
            "prior_manifest": prior_manifest,
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: req.now_epoch_secs,
        updated_at_epoch_secs: req.now_epoch_secs,
    };
    drift_intents.save_drift_intent(&intent)?;

    if let Err(err) = iac_writer.write_iac_files_atomic(&staged_files) {
        if verify_disk_matches_prior(deps.iac_reader, &prior_manifest) {
            let _ = drift_intents.update_drift_intent_state(
                &intent_id,
                "pending_fs",
                "rolled_back",
                req.now_epoch_secs,
            );
        } else {
            let _ = drift_intents.update_drift_intent_state(
                &intent_id,
                "pending_fs",
                "recovery_required",
                req.now_epoch_secs,
            );
            record_drift_audit_warning(
                deps,
                DriftAuditWarning {
                    intent_id: &intent_id,
                    proposal_id: &req.proposal_id,
                    document_id: &req.document_id,
                    actor_label: &actor_label,
                    action: "drift_sync_recovery_required",
                    status: "warning",
                    reason:
                        "atomic IaC write failed and live workspace files no longer match prior_manifest",
                    now_epoch_secs: req.now_epoch_secs,
                },
            );
        }
        return Err(ApplicationError::Port(err));
    }

    if let Err(err) = drift_intents.update_drift_intent_state(
        &intent_id,
        "pending_fs",
        "fs_promoted",
        req.now_epoch_secs,
    ) {
        let (matches_files, _) = verify_disk_matches_files(deps.iac_reader, &manifest_files);
        let reason = if matches_files {
            "DB failed advancing pending_fs -> fs_promoted after atomic FS promotion; pending recovery"
        } else {
            "DB failed advancing pending_fs -> fs_promoted and live workspace files diverged"
        };
        record_drift_audit_warning(
            deps,
            DriftAuditWarning {
                intent_id: &intent_id,
                proposal_id: &req.proposal_id,
                document_id: &req.document_id,
                actor_label: &actor_label,
                action: "drift_sync_recovery_required",
                status: "warning",
                reason,
                now_epoch_secs: req.now_epoch_secs,
            },
        );
        return Err(ApplicationError::Port(err));
    }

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
        event_id: deps
            .audit_seq
            .next_event_id("drift_sync_apply", deps.entropy)?,
        document_id: Some(req.document_id.clone()),
        actor: actor_label.clone(),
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

    if let Err(err) = drift_intents.complete_drift_intent_with_run_cas(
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
    ) {
        let (matches_files, _) = verify_disk_matches_files(deps.iac_reader, &manifest_files);
        if !matches_files {
            let _ = drift_intents.update_drift_intent_state(
                &intent_id,
                "fs_promoted",
                "recovery_required",
                req.now_epoch_secs,
            );
            record_drift_audit_warning(
                deps,
                DriftAuditWarning {
                    intent_id: &intent_id,
                    proposal_id: &req.proposal_id,
                    document_id: &req.document_id,
                    actor_label: &actor_label,
                    action: "drift_sync_recovery_required",
                    status: "warning",
                    reason: "DB CAS failed after fs_promoted and live workspace files diverged from manifest; disk left untouched",
                    now_epoch_secs: req.now_epoch_secs,
                },
            );
        } else if err.category == PortErrorCategory::Conflict {
            let already_applied = deps
                .proposal_lifecycle
                .get_proposal(&req.proposal_id)
                .ok()
                .flatten()
                .is_some_and(|p| p.status == "applied");
            if !already_applied {
                let _ = drift_intents.update_drift_intent_state(
                    &intent_id,
                    "fs_promoted",
                    "recovery_required",
                    req.now_epoch_secs,
                );
                record_drift_audit_warning(
                    deps,
                    DriftAuditWarning {
                        intent_id: &intent_id,
                        proposal_id: &req.proposal_id,
                        document_id: &req.document_id,
                        actor_label: &actor_label,
                        action: "drift_sync_recovery_required",
                        status: "warning",
                        reason: "permanent CAS mismatch completing fs_promoted drift intent; disk left untouched",
                        now_epoch_secs: req.now_epoch_secs,
                    },
                );
            }
        } else {
            record_drift_audit_warning(
                deps,
                DriftAuditWarning {
                    intent_id: &intent_id,
                    proposal_id: &req.proposal_id,
                    document_id: &req.document_id,
                    actor_label: &actor_label,
                    action: "drift_sync_recovery_pending",
                    status: "warning",
                    reason: "DB error completing fs_promoted drift intent; live files verified intact for recovery",
                    now_epoch_secs: req.now_epoch_secs,
                },
            );
        }
        return Err(ApplicationError::Port(err));
    }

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
