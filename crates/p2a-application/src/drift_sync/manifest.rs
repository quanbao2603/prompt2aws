//! Manifest digest capture, live disk verification, and redacted audit warnings for `drift_sync` (`ADR-017`).

use p2a_ports::{AuditEventRecord, PortErrorCategory, WorkspaceIacFilePort, MAX_IAC_FILE_BYTES};
use serde_json::Value;

use super::{sha256_prefixed, DriftSyncDeps};
use crate::workspace_service::next_audit_event_id;
use crate::ApplicationError;

/// Captures `prior_manifest` SHA-256 digests (or `existed: false`) for every target path
/// before `write_iac_files_atomic` touches the filesystem.
pub(crate) fn capture_prior_manifest(
    iac: &dyn WorkspaceIacFilePort,
    staged_files: &[(String, String)],
) -> Result<Vec<Value>, ApplicationError> {
    let mut prior = Vec::with_capacity(staged_files.len());
    for (rel_path, _) in staged_files {
        match iac.read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES) {
            Ok(existing) => {
                prior.push(serde_json::json!({
                    "rel_path": rel_path,
                    "existed": true,
                    "sha256": sha256_prefixed(existing.as_bytes()),
                }));
            }
            Err(err) if err.category == PortErrorCategory::NotFound => {
                prior.push(serde_json::json!({
                    "rel_path": rel_path,
                    "existed": false,
                    "sha256": Value::Null,
                }));
            }
            Err(err) => return Err(ApplicationError::Port(err)),
        }
    }
    Ok(prior)
}

/// Verifies live workspace files match every entry in `bundle_manifest_json.files`.
pub(crate) fn verify_disk_matches_files(
    iac: &dyn WorkspaceIacFilePort,
    entries: &[Value],
) -> (bool, Vec<String>) {
    if entries.is_empty() {
        return (false, Vec::new());
    }
    let mut paths = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(rel_path) = entry.get("rel_path").and_then(Value::as_str) else {
            return (false, paths);
        };
        let Some(expected_sha) = entry.get("sha256").and_then(Value::as_str) else {
            return (false, paths);
        };
        paths.push(rel_path.to_string());
        match iac.read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES) {
            Ok(live) if sha256_prefixed(live.as_bytes()) == expected_sha => {}
            _ => return (false, paths),
        }
    }
    (true, paths)
}

/// Verifies live workspace files match every entry in `bundle_manifest_json.prior_manifest`.
pub(crate) fn verify_disk_matches_prior(iac: &dyn WorkspaceIacFilePort, entries: &[Value]) -> bool {
    if entries.is_empty() {
        return false;
    }
    for entry in entries {
        let Some(rel_path) = entry.get("rel_path").and_then(Value::as_str) else {
            return false;
        };
        let Some(existed) = entry.get("existed").and_then(Value::as_bool) else {
            return false;
        };
        if existed {
            let Some(expected_sha) = entry.get("sha256").and_then(Value::as_str) else {
                return false;
            };
            match iac.read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES) {
                Ok(live) if sha256_prefixed(live.as_bytes()) == expected_sha => {}
                _ => return false,
            }
        } else {
            match iac.read_bounded_iac_file(rel_path, MAX_IAC_FILE_BYTES) {
                Err(err) if err.category == PortErrorCategory::NotFound => {}
                _ => return false,
            }
        }
    }
    true
}

pub(crate) struct DriftAuditWarning<'a> {
    pub intent_id: &'a str,
    pub proposal_id: &'a str,
    pub document_id: &'a str,
    pub actor_label: &'a str,
    pub action: &'a str,
    pub status: &'a str,
    pub reason: &'a str,
    pub now_epoch_secs: u64,
}

/// Best-effort redacted audit warning emitted when drift sync requires manual recovery.
pub(crate) fn record_drift_audit_warning(deps: &DriftSyncDeps<'_>, warn: DriftAuditWarning<'_>) {
    let Ok(event_id) = next_audit_event_id(warn.action, deps.entropy) else {
        return;
    };
    let _ = deps.audit.record_event(&AuditEventRecord {
        event_id,
        document_id: Some(warn.document_id.to_string()),
        actor: warn.actor_label.to_string(),
        action: warn.action.to_string(),
        status: warn.status.to_string(),
        details_redacted: serde_json::json!({
            "intent_id": warn.intent_id,
            "proposal_id": warn.proposal_id,
            "reason": warn.reason,
        }),
        created_at_epoch_secs: warn.now_epoch_secs,
    });
}
