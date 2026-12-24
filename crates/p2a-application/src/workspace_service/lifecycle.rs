//! Atomic commit transactions, instance-scoped audit IDs, and legacy delete helper for `DocumentLifecycleService`.

use p2a_ports::{
    ApprovalActor, AuditEventRecord, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSummary, RunCasSpec,
};
use p2a_schema::{canonicalize_document, fingerprint_full};
use sha2::{Digest, Sha256};

use super::{AtomicCommitSpec, DocumentLifecycleService};
use crate::ApplicationError;

pub(in crate::workspace_service) fn compute_version_id(
    doc_id: &str,
    rev: u64,
    full_fp: &str,
    created_at: u64,
) -> String {
    let mut h = Sha256::new();
    h.update(doc_id.as_bytes());
    h.update(b"|");
    h.update(rev.to_string().as_bytes());
    h.update(b"|");
    h.update(full_fp.as_bytes());
    h.update(b"|");
    h.update(created_at.to_string().as_bytes());
    let short: String = hex::encode(h.finalize()).chars().take(16).collect();
    format!("ver_{rev}_{short}")
}

impl<'a> DocumentLifecycleService<'a> {
    pub(crate) fn next_audit_event_id(&self, action: &str) -> Result<String, ApplicationError> {
        self.audit_seq.next_event_id(action, self.entropy)
    }

    /// Legacy un-gated delete helper retained strictly for internal/test usage.
    /// Production callers MUST use [`Self::delete_document_approved`].
    #[doc(hidden)]
    pub fn delete_document(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        self.doc_writes
            .delete_document(expected_revision, document_id)
            .map_err(ApplicationError::Port)?;
        self.record_audit(
            Some(document_id),
            actor,
            "delete_document",
            "succeeded",
            serde_json::json!({
                "expected_revision": expected_revision
            }),
            now_epoch_secs,
        )?;
        Ok(())
    }

    pub(crate) fn latest_version_id(&self, document_id: &str) -> Option<String> {
        if let Ok(Some(cursor)) = self.history_cursor.get_history_cursor(document_id) {
            return cursor.current_version_id;
        }
        self.versions
            .list_versions(document_id)
            .ok()
            .and_then(|v| v.first().map(|x| x.version_id.clone()))
    }

    /// Atomically commits a document mutation + immutable version snapshot + redacted audit event
    /// + `runtime_runs` status CAS in ONE persistence transaction (`P0-3`, `P1-5`).
    #[allow(dead_code)]
    pub(crate) fn commit_document_atomic_with_run_cas(
        &self,
        mut spec: AtomicCommitSpec<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(spec.document);
        let parent_ver = spec
            .parent_version_id
            .take()
            .or_else(|| self.latest_version_id(&canonical.meta.id));
        self.commit_document_atomic_with_audit(AtomicCommitSpec {
            document: &canonical,
            parent_version_id: parent_ver,
            ..spec
        })
    }

    /// Atomically commits a document mutation + immutable version snapshot + redacted audit event
    /// + DB v6 `runtime_runs` `state_revision` CAS + `proposal_terminal_receipts` (`ADR-013`).
    pub(crate) fn commit_document_atomic_with_v6_run_cas(
        &self,
        mut spec: AtomicCommitSpec<'_>,
        run_cas: RunCasSpec<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(spec.document);
        let parent_ver = spec
            .parent_version_id
            .take()
            .or_else(|| self.latest_version_id(&canonical.meta.id));
        let full_fp = fingerprint_full(&canonical)?;
        let version_id = compute_version_id(
            &canonical.meta.id,
            canonical.document_revision,
            &full_fp,
            spec.now_epoch_secs,
        );
        if let Some(obj) = spec.audit_details.as_object_mut() {
            obj.entry("version_id".to_string())
                .or_insert_with(|| serde_json::Value::String(version_id.clone()));
        }
        let actor_label = spec.actor.audit_label();
        let ver_record = DocumentVersionRecord {
            version_id: Some(version_id.clone()),
            parent_version_id: parent_ver.clone(),
            actor: actor_label.clone(),
            summary: spec.summary.to_string(),
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let audit_event = AuditEventRecord {
            event_id: self.next_audit_event_id(spec.audit_action)?,
            document_id: Some(canonical.meta.id.clone()),
            actor: actor_label.clone(),
            action: spec.audit_action.to_string(),
            status: "succeeded".to_string(),
            details_redacted: spec.audit_details,
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let saved = self
            .doc_writes
            .commit_atomic(
                &canonical,
                spec.expected_revision,
                Some(&ver_record),
                Some(&audit_event),
                Some(run_cas),
            )
            .map_err(ApplicationError::Port)?;

        let ver_summary = DocumentVersionSummary {
            version_id,
            document_id: saved.id.clone(),
            document_revision: saved.document_revision,
            parent_version_id: parent_ver,
            actor: actor_label,
            summary: spec.summary.to_string(),
            topology_fingerprint: saved.topology_fingerprint.clone(),
            full_fingerprint: saved.full_fingerprint.clone(),
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        Ok((saved, ver_summary))
    }

    pub(super) fn commit_document_atomic_with_audit(
        &self,
        mut spec: AtomicCommitSpec<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = spec.document;
        let full_fp = fingerprint_full(canonical)?;
        let version_id = compute_version_id(
            &canonical.meta.id,
            canonical.document_revision,
            &full_fp,
            spec.now_epoch_secs,
        );
        if let Some(obj) = spec.audit_details.as_object_mut() {
            if spec.audit_action == "restore_version" {
                obj.entry("new_version_id".to_string())
                    .or_insert_with(|| serde_json::Value::String(version_id.clone()));
            } else {
                obj.entry("version_id".to_string())
                    .or_insert_with(|| serde_json::Value::String(version_id.clone()));
            }
        }
        let actor_label = spec.actor.audit_label();
        let ver_record = DocumentVersionRecord {
            version_id: Some(version_id.clone()),
            parent_version_id: spec.parent_version_id.clone(),
            actor: actor_label.clone(),
            summary: spec.summary.to_string(),
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let audit_event = AuditEventRecord {
            event_id: self.next_audit_event_id(spec.audit_action)?,
            document_id: Some(canonical.meta.id.clone()),
            actor: actor_label.clone(),
            action: spec.audit_action.to_string(),
            status: "succeeded".to_string(),
            details_redacted: spec.audit_details,
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let saved = self
            .doc_writes
            .commit_atomic(
                canonical,
                spec.expected_revision,
                Some(&ver_record),
                Some(&audit_event),
                spec.run_cas,
            )
            .map_err(ApplicationError::Port)?;

        let ver_summary = DocumentVersionSummary {
            version_id,
            document_id: saved.id.clone(),
            document_revision: saved.document_revision,
            parent_version_id: spec.parent_version_id,
            actor: actor_label,
            summary: spec.summary.to_string(),
            topology_fingerprint: saved.topology_fingerprint.clone(),
            full_fingerprint: saved.full_fingerprint.clone(),
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        Ok((saved, ver_summary))
    }

    pub(super) fn record_audit(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        let actor_label = actor.audit_label();
        let id = self.next_audit_event_id(action)?;
        self.audit
            .record_event(&AuditEventRecord {
                event_id: id,
                document_id: document_id.map(str::to_string),
                actor: actor_label,
                action: action.to_string(),
                status: status.to_string(),
                details_redacted: details,
                created_at_epoch_secs: now_epoch_secs,
            })
            .map_err(ApplicationError::Port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_policy::audit_trail::AuditSequenceCounter;
    use p2a_ports::{port_error_codes, EntropySourcePort, PortError};
    use std::sync::atomic::{AtomicU8, Ordering};

    struct SeqEntropy(AtomicU8);
    impl EntropySourcePort for SeqEntropy {
        fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
            let v = self.0.fetch_add(1, Ordering::Relaxed);
            dest.fill(v);
            Ok(())
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            let mut buf = [0u8; 16];
            self.fill_bytes(&mut buf)?;
            Ok(buf)
        }
    }

    struct FailingEntropySource;
    impl EntropySourcePort for FailingEntropySource {
        fn fill_bytes(&self, _dest: &mut [u8]) -> Result<(), PortError> {
            Err(PortError::csprng_unavailable("simulated CSPRNG failure"))
        }

        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            Err(PortError::csprng_unavailable("simulated CSPRNG failure"))
        }
    }

    #[test]
    fn instance_audit_event_id_is_unique_and_hard_fails_when_entropy_unavailable() {
        let counter = AuditSequenceCounter::new();
        let entropy = SeqEntropy(AtomicU8::new(1));
        let a = counter.next_event_id("save", &entropy).ok();
        let b = counter.next_event_id("save", &entropy).ok();
        assert!(a.is_some());
        assert!(b.is_some());
        assert_ne!(a, b);
        assert!(a.as_deref().is_some_and(|s| s.starts_with("evt_")));

        let err = counter.next_event_id("save", &FailingEntropySource);
        assert!(matches!(
            err,
            Err(ApplicationError::Port(ref pe)) if pe.code() == port_error_codes::CSPRNG_UNAVAILABLE
        ));
    }
}
