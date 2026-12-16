//! Crash-safe 3-way reconciliation of incomplete `drift_sync_intents` (`ADR-013`, `ADR-017`).

use p2a_ports::{
    AuditEventRecord, DriftIntentRepository, DriftSyncIntentRecord, PortError,
    ProposalTerminalReceipt, RunCasSpec, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

use super::manifest::{
    record_drift_audit_warning, verify_disk_matches_files, verify_disk_matches_prior,
    DriftAuditWarning,
};
use super::{DriftRecoveryItem, DriftRecoveryOutcome, DriftSyncDeps, DRIFT_SYNC_PROPOSAL_RUN_KIND};
use crate::ApplicationError;

pub(crate) fn recover_pending_drift_intents(
    deps: &DriftSyncDeps<'_>,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<DriftRecoveryOutcome, ApplicationError> {
    let _lease = match deps.workspace_lease {
        Some(lease_port) => Some(lease_port.try_acquire_write_lease(
            "system-drift-recovery",
            now_epoch_secs,
            DEFAULT_WORKSPACE_LEASE_TTL_SECS,
        )?),
        None => None,
    };
    let Some(drift_intents) = deps.drift_intents else {
        return Err(ApplicationError::Port(PortError::not_configured(
            "DriftIntentRepository is required for drift intent recovery",
        )));
    };
    let pending = drift_intents.list_pending_drift_intents(limit)?;
    let mut out = DriftRecoveryOutcome::default();

    for intent in pending {
        if intent.intent_state == "recovery_required" {
            out.recovery_required.push(DriftRecoveryItem {
                intent_id: intent.intent_id,
                proposal_id: intent.proposal_id,
                document_id: intent.document_id,
                status: "recovery_required".to_string(),
                message: "DRIFT_RECOVERY_REQUIRED: manual inspection required".to_string(),
            });
            continue;
        }
        match reconcile_single_intent(deps, drift_intents, &intent, now_epoch_secs) {
            Ok(Some(item)) => match item.status.as_str() {
                "completed" => out.completed.push(item),
                "rolled_back" => out.rolled_back.push(item),
                _ => out.recovery_required.push(item),
            },
            Ok(None) => {}
            Err(err) => {
                let _ = drift_intents.update_drift_intent_state(
                    &intent.intent_id,
                    &intent.intent_state,
                    "recovery_required",
                    now_epoch_secs,
                );
                let msg = format!("DRIFT_RECOVERY_REQUIRED: {err}");
                record_drift_audit_warning(
                    deps,
                    DriftAuditWarning {
                        intent_id: &intent.intent_id,
                        proposal_id: &intent.proposal_id,
                        document_id: &intent.document_id,
                        actor_label: "system",
                        action: "drift_sync_recovery_required",
                        status: "warning",
                        reason: &msg,
                        now_epoch_secs,
                    },
                );
                out.recovery_required.push(DriftRecoveryItem {
                    intent_id: intent.intent_id,
                    proposal_id: intent.proposal_id,
                    document_id: intent.document_id,
                    status: "recovery_required".to_string(),
                    message: msg,
                });
            }
        }
    }
    Ok(out)
}

fn mark_recovery_required(
    deps: &DriftSyncDeps<'_>,
    drift_intents: &dyn DriftIntentRepository,
    intent: &DriftSyncIntentRecord,
    current_state: &str,
    now_epoch_secs: u64,
    message: &str,
) -> Result<DriftRecoveryItem, ApplicationError> {
    drift_intents.update_drift_intent_state(
        &intent.intent_id,
        current_state,
        "recovery_required",
        now_epoch_secs,
    )?;
    record_drift_audit_warning(
        deps,
        DriftAuditWarning {
            intent_id: &intent.intent_id,
            proposal_id: &intent.proposal_id,
            document_id: &intent.document_id,
            actor_label: "system",
            action: "drift_sync_recovery_required",
            status: "warning",
            reason: message,
            now_epoch_secs,
        },
    );
    Ok(DriftRecoveryItem {
        intent_id: intent.intent_id.clone(),
        proposal_id: intent.proposal_id.clone(),
        document_id: intent.document_id.clone(),
        status: "recovery_required".to_string(),
        message: message.to_string(),
    })
}

fn reconcile_single_intent(
    deps: &DriftSyncDeps<'_>,
    drift_intents: &dyn DriftIntentRepository,
    intent: &DriftSyncIntentRecord,
    now_epoch_secs: u64,
) -> Result<Option<DriftRecoveryItem>, ApplicationError> {
    let Some(entries) = intent
        .bundle_manifest_json
        .get("files")
        .and_then(|v| v.as_array())
    else {
        return Ok(Some(mark_recovery_required(
            deps,
            drift_intents,
            intent,
            &intent.intent_state,
            now_epoch_secs,
            "DRIFT_RECOVERY_REQUIRED: missing bundle manifest",
        )?));
    };

    let (disk_matches_files, paths) = verify_disk_matches_files(deps.iac_reader, entries);

    if intent.intent_state == "pending_fs" {
        if disk_matches_files {
            // Promotion already succeeded prior to crash; advance pending_fs -> fs_promoted and complete CAS.
            drift_intents.update_drift_intent_state(
                &intent.intent_id,
                "pending_fs",
                "fs_promoted",
                now_epoch_secs,
            )?;
            return complete_promoted_intent(
                deps,
                drift_intents,
                intent,
                "fs_promoted",
                &paths,
                now_epoch_secs,
            )
            .map(Some);
        }

        let prior_matches = intent
            .bundle_manifest_json
            .get("prior_manifest")
            .and_then(|v| v.as_array())
            .is_some_and(|prior| verify_disk_matches_prior(deps.iac_reader, prior));
        if prior_matches {
            // Crash occurred cleanly before FS promotion; transition to rolled_back without touching disk.
            drift_intents.update_drift_intent_state(
                &intent.intent_id,
                "pending_fs",
                "rolled_back",
                now_epoch_secs,
            )?;
            let audit_event = AuditEventRecord {
                event_id: deps
                    .audit_seq
                    .next_event_id("drift_sync_recover", deps.entropy)?,
                document_id: Some(intent.document_id.clone()),
                actor: "system".to_string(),
                action: "drift_sync_recover".to_string(),
                status: "rolled_back".to_string(),
                details_redacted: serde_json::json!({
                    "intent_id": intent.intent_id,
                    "proposal_id": intent.proposal_id,
                    "reason": "pending_fs crash before FS promotion; disk matches prior_manifest",
                }),
                created_at_epoch_secs: now_epoch_secs,
            };
            let _ = deps.audit.record_event(&audit_event);
            return Ok(Some(DriftRecoveryItem {
                intent_id: intent.intent_id.clone(),
                proposal_id: intent.proposal_id.clone(),
                document_id: intent.document_id.clone(),
                status: "rolled_back".to_string(),
                message: "pending_fs crashed before FS promotion; marked rolled_back without modifying disk".to_string(),
            }));
        }

        return Ok(Some(mark_recovery_required(
            deps,
            drift_intents,
            intent,
            "pending_fs",
            now_epoch_secs,
            "DRIFT_RECOVERY_REQUIRED: pending_fs workspace files match neither target nor prior_manifest",
        )?));
    }

    if intent.intent_state != "fs_promoted" {
        return Ok(Some(mark_recovery_required(
            deps,
            drift_intents,
            intent,
            &intent.intent_state,
            now_epoch_secs,
            &format!(
                "DRIFT_RECOVERY_REQUIRED: unsupported intent_state '{}'",
                intent.intent_state
            ),
        )?));
    }

    if !disk_matches_files {
        return Ok(Some(mark_recovery_required(
            deps,
            drift_intents,
            intent,
            "fs_promoted",
            now_epoch_secs,
            "DRIFT_RECOVERY_REQUIRED: workspace files do not match promoted manifest",
        )?));
    }

    complete_promoted_intent(
        deps,
        drift_intents,
        intent,
        "fs_promoted",
        &paths,
        now_epoch_secs,
    )
    .map(Some)
}

fn complete_promoted_intent(
    deps: &DriftSyncDeps<'_>,
    drift_intents: &dyn DriftIntentRepository,
    intent: &DriftSyncIntentRecord,
    current_intent_state: &str,
    paths: &[String],
    now_epoch_secs: u64,
) -> Result<DriftRecoveryItem, ApplicationError> {
    let Some(run) = deps.proposal_lifecycle.get_proposal(&intent.proposal_id)? else {
        return mark_recovery_required(
            deps,
            drift_intents,
            intent,
            current_intent_state,
            now_epoch_secs,
            "DRIFT_RECOVERY_REQUIRED: persisted proposal missing",
        );
    };

    if run.status == "applied" {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            current_intent_state,
            "completed",
            now_epoch_secs,
        )?;
        return Ok(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "completed".to_string(),
            message: "reconciled already-applied drift proposal".to_string(),
        });
    }

    if run.state_revision != intent.expected_state_revision
        || (run.status != "pending_approval" && run.status != "approved_by_human")
    {
        return mark_recovery_required(
            deps,
            drift_intents,
            intent,
            current_intent_state,
            now_epoch_secs,
            &format!(
                "DRIFT_RECOVERY_REQUIRED: proposal state changed (status='{}', state_revision={})",
                run.status, run.state_revision
            ),
        );
    }

    let proposer = run
        .artifact
        .get("proposer_actor")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let receipt = ProposalTerminalReceipt {
        run_id: intent.proposal_id.clone(),
        target_document_id: intent.document_id.clone(),
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        terminal_status: "applied".to_string(),
        state_revision: run.state_revision.saturating_add(1),
        proposer_actor: proposer,
        reviewer_actor: Some("system".to_string()),
        executor_actor: Some("system".to_string()),
        summary_redacted: format!(
            "Recovered drift sync (Diagram -> IaC): verified {} file(s)",
            paths.len()
        ),
        result_metadata_json: serde_json::json!({
            "document_id": intent.document_id,
            "direction": "diagram_to_iac",
            "written_rel_paths": paths,
            "recovered_intent_id": intent.intent_id,
        }),
        created_at_epoch_secs: run.created_at_epoch_secs,
        decided_at_epoch_secs: now_epoch_secs,
        retain_until_epoch_secs: now_epoch_secs.saturating_add(7 * 86_400),
    };
    let audit_event = AuditEventRecord {
        event_id: deps
            .audit_seq
            .next_event_id("drift_sync_recover", deps.entropy)?,
        document_id: Some(intent.document_id.clone()),
        actor: "system".to_string(),
        action: "drift_sync_recover".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({
            "intent_id": intent.intent_id,
            "proposal_id": intent.proposal_id,
            "written_rel_paths": paths,
        }),
        created_at_epoch_secs: now_epoch_secs,
    };
    drift_intents.complete_drift_intent_with_run_cas(
        &intent.intent_id,
        current_intent_state,
        RunCasSpec {
            run_id: &intent.proposal_id,
            expected_status: &run.status,
            expected_state_revision: run.state_revision,
            new_status: "applied",
            now_epoch_secs,
            terminal_receipt: Some(&receipt),
        },
        &audit_event,
    )?;
    Ok(DriftRecoveryItem {
        intent_id: intent.intent_id.clone(),
        proposal_id: intent.proposal_id.clone(),
        document_id: intent.document_id.clone(),
        status: "completed".to_string(),
        message: "completed DB CAS and audit for promoted drift bundle".to_string(),
    })
}
