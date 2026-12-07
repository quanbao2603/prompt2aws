//! Crash-safe reconciliation of incomplete `drift_sync_intents` (`ADR-013`, `SPEC.md §3.6`).

use p2a_ports::{
    AuditEventRecord, DriftSyncIntentRecord, PortError, ProposalTerminalReceipt, RunCasSpec,
    MAX_IAC_FILE_BYTES,
};

use super::{
    sha256_prefixed, DriftRecoveryItem, DriftRecoveryOutcome, DriftSyncDeps,
    DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use crate::workspace_service::next_audit_event_id;
use crate::ApplicationError;

pub(crate) fn recover_pending_drift_intents(
    deps: &DriftSyncDeps<'_>,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<DriftRecoveryOutcome, ApplicationError> {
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
            Ok(Some(item)) => {
                if item.status == "completed" {
                    out.completed.push(item);
                } else {
                    out.recovery_required.push(item);
                }
            }
            Ok(None) => {}
            Err(err) => {
                let _ = drift_intents.update_drift_intent_state(
                    &intent.intent_id,
                    &intent.intent_state,
                    "recovery_required",
                    now_epoch_secs,
                );
                out.recovery_required.push(DriftRecoveryItem {
                    intent_id: intent.intent_id,
                    proposal_id: intent.proposal_id,
                    document_id: intent.document_id,
                    status: "recovery_required".to_string(),
                    message: format!("DRIFT_RECOVERY_REQUIRED: {err}"),
                });
            }
        }
    }
    Ok(out)
}

fn reconcile_single_intent(
    deps: &DriftSyncDeps<'_>,
    drift_intents: &dyn p2a_ports::DriftIntentRepository,
    intent: &DriftSyncIntentRecord,
    now_epoch_secs: u64,
) -> Result<Option<DriftRecoveryItem>, ApplicationError> {
    let Some(entries) = intent
        .bundle_manifest_json
        .get("files")
        .and_then(|v| v.as_array())
    else {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            &intent.intent_state,
            "recovery_required",
            now_epoch_secs,
        )?;
        return Ok(Some(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "recovery_required".to_string(),
            message: "DRIFT_RECOVERY_REQUIRED: missing bundle manifest".to_string(),
        }));
    };

    let mut all_match = !entries.is_empty();
    let mut paths = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(rel_path) = entry.get("rel_path").and_then(|v| v.as_str()) else {
            all_match = false;
            break;
        };
        let Some(expected_sha) = entry.get("sha256").and_then(|v| v.as_str()) else {
            all_match = false;
            break;
        };
        paths.push(rel_path.to_string());
        match deps
            .workspace_iac
            .read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES)
        {
            Ok(live) if sha256_prefixed(live.as_bytes()) == expected_sha => {}
            _ => {
                all_match = false;
                break;
            }
        }
    }

    if !all_match {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            &intent.intent_state,
            "recovery_required",
            now_epoch_secs,
        )?;
        return Ok(Some(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "recovery_required".to_string(),
            message: "DRIFT_RECOVERY_REQUIRED: workspace files do not match promoted manifest"
                .to_string(),
        }));
    }

    let Some(run) = deps.runs.get_proposal(&intent.proposal_id)? else {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            &intent.intent_state,
            "recovery_required",
            now_epoch_secs,
        )?;
        return Ok(Some(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "recovery_required".to_string(),
            message: "DRIFT_RECOVERY_REQUIRED: persisted proposal missing".to_string(),
        }));
    };

    if run.status == "applied" {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            &intent.intent_state,
            "completed",
            now_epoch_secs,
        )?;
        return Ok(Some(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "completed".to_string(),
            message: "reconciled already-applied drift proposal".to_string(),
        }));
    }

    if run.state_revision != intent.expected_state_revision
        || (run.status != "pending_approval" && run.status != "approved_by_human")
    {
        drift_intents.update_drift_intent_state(
            &intent.intent_id,
            &intent.intent_state,
            "recovery_required",
            now_epoch_secs,
        )?;
        return Ok(Some(DriftRecoveryItem {
            intent_id: intent.intent_id.clone(),
            proposal_id: intent.proposal_id.clone(),
            document_id: intent.document_id.clone(),
            status: "recovery_required".to_string(),
            message: format!(
                "DRIFT_RECOVERY_REQUIRED: proposal state changed (status='{}', state_revision={})",
                run.status, run.state_revision
            ),
        }));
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
        event_id: next_audit_event_id(
            Some(&intent.document_id),
            "system",
            "drift_sync_recover",
            now_epoch_secs,
        ),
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
        &intent.intent_state,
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
    Ok(Some(DriftRecoveryItem {
        intent_id: intent.intent_id.clone(),
        proposal_id: intent.proposal_id.clone(),
        document_id: intent.document_id.clone(),
        status: "completed".to_string(),
        message: "completed DB CAS and audit for promoted drift bundle".to_string(),
    }))
}
