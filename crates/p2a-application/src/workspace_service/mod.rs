//! Pure application use cases for persisted documents, layout commands, and version history.
//!
//! Zero SQLite/HTTP/Tokio dependencies: interacts strictly through `p2a-ports` traits
//! (`DocumentRepository`, `VersionRepository`, `AuditLogPort`, `PolicyPort`).

mod atomic_canvas;
mod auto_layout;
mod commands;
mod container_builder;
mod document_lifecycle;
mod element_builder;
mod history;
mod import_replace;
mod move_parent;
mod pages;
mod version_diff;
mod version_diff_types;

pub use atomic_canvas::{
    AddElementRequest, AddElementResult, AddElementType, AutoLayoutRequest, AutoLayoutResult,
    QuickConnectFrom,
};
pub use document_lifecycle::{
    delete_document_fingerprint, delete_document_proposal_id, DeleteDocumentApprovalChallenge,
};
pub use move_parent::{MoveNodeParentRequest, MoveNodeParentResult};
pub use pages::{delete_page_proposal_id, PageMutationResult};
pub use version_diff::{PageVersionDiff, VersionDiffBundle, VersionDiffSummary};

use std::sync::atomic::{AtomicU64, Ordering};

use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, DocumentRepository, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSummary, PolicyPort, RunCasSpec, VersionRepository,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
};
use sha2::{Digest, Sha256};

use crate::ApplicationError;

static AUDIT_EVENT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Generates a cross-process unique audit `event_id` by combining a monotonic per-process sequence
/// number with 128-bit CSPRNG entropy so concurrent processes emitting identical events within the
/// same second never collide on `audit_events.event_id`.
pub fn next_audit_event_id(
    document_id: Option<&str>,
    actor: &str,
    action: &str,
    now_epoch_secs: u64,
) -> String {
    let seq = AUDIT_EVENT_SEQ.fetch_add(1, Ordering::Relaxed);
    format_audit_event_id(document_id, actor, action, now_epoch_secs, seq)
}

fn format_audit_event_id(
    document_id: Option<&str>,
    actor: &str,
    action: &str,
    now_epoch_secs: u64,
    seq: u64,
) -> String {
    let nonce = p2a_security_core::random_nonce_128();
    let mut h = Sha256::new();
    h.update(document_id.unwrap_or("-").as_bytes());
    h.update(b"|");
    h.update(actor.as_bytes());
    h.update(b"|");
    h.update(action.as_bytes());
    h.update(b"|");
    h.update(now_epoch_secs.to_le_bytes());
    h.update(b"|");
    h.update(seq.to_le_bytes());
    h.update(b"|");
    h.update(nonce);
    let short: String = hex::encode(h.finalize()).chars().take(16).collect();
    format!("evt_{now_epoch_secs}_{seq}_{short}")
}

fn compute_version_id(doc_id: &str, rev: u64, full_fp: &str, created_at: u64) -> String {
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

/// Result of applying a canvas `LayoutPatch` (guarantees `topology_fingerprint` is invariant!).
#[derive(Debug, Clone)]
pub struct ApplyLayoutCommandResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
}

/// Result of applying a manual semantic `TopologyPatch` (validates via `p2a-validator` + preserves pins).
#[derive(Debug, Clone)]
pub struct ApplyTopologyCommandResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: p2a_schema::ValidationReport,
}

/// Result of restoring a historical snapshot (always creates a new revision without deleting history).
#[derive(Debug, Clone)]
pub struct RestoreVersionResult {
    pub document: ArchitectureDocument,
    pub version: DocumentVersionSummary,
    /// Actual historical `document_revision` of the restored target version snapshot (`P0-2`).
    pub target_version_revision: u64,
}

/// Cohesive internal specification for atomic document + version + audit + optional run-CAS commits.
pub(crate) struct AtomicCommitSpec<'a> {
    pub expected_revision: Option<u64>,
    pub document: &'a ArchitectureDocument,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub parent_version_id: Option<String>,
    pub audit_action: &'a str,
    pub audit_details: serde_json::Value,
    pub run_cas: Option<(&'a str, &'a str, &'a str, u64)>,
    pub now_epoch_secs: u64,
}

/// Application service orchestrating document persistence, version history, and audit logging.
pub struct WorkspaceDocumentService<'a> {
    pub(super) docs: &'a dyn DocumentRepository,
    pub(super) versions: &'a dyn VersionRepository,
    pub(super) audit: &'a dyn AuditLogPort,
    pub(super) policy: &'a dyn PolicyPort,
}

impl std::fmt::Debug for WorkspaceDocumentService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceDocumentService").finish()
    }
}

impl<'a> WorkspaceDocumentService<'a> {
    pub fn new(
        docs: &'a dyn DocumentRepository,
        versions: &'a dyn VersionRepository,
        audit: &'a dyn AuditLogPort,
        policy: &'a dyn PolicyPort,
    ) -> Self {
        Self {
            docs,
            versions,
            audit,
            policy,
        }
    }

    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.docs.list_documents().map_err(ApplicationError::Port)
    }

    pub fn open_document(
        &self,
        id: &str,
    ) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.docs.get_document(id).map_err(ApplicationError::Port)
    }

    /// Saves a document using optimistic concurrency (`expected_revision`) and atomically records
    /// an immutable version snapshot + redacted audit entry in ONE transaction (`P0-3`, `P1-5`).
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(doc);
        let parent_ver = self.latest_version_id(&canonical.meta.id);
        let topo_fp = fingerprint_topology(&canonical)?;
        self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision,
            document: &canonical,
            actor,
            summary,
            parent_version_id: parent_ver,
            audit_action: "save_document",
            audit_details: serde_json::json!({
                "document_revision": canonical.document_revision,
                "topology_fingerprint": topo_fp,
                "summary": summary
            }),
            run_cas: None,
            now_epoch_secs,
        })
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
        self.docs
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

    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.audit
            .list_events(document_id, limit)
            .map_err(ApplicationError::Port)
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
            event_id: next_audit_event_id(
                Some(&canonical.meta.id),
                &actor_label,
                spec.audit_action,
                spec.now_epoch_secs,
            ),
            document_id: Some(canonical.meta.id.clone()),
            actor: actor_label.clone(),
            action: spec.audit_action.to_string(),
            status: "succeeded".to_string(),
            details_redacted: spec.audit_details,
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let saved = self
            .docs
            .commit_document_change_with_cas_v6(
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

    pub(super) fn latest_version_id(&self, document_id: &str) -> Option<String> {
        self.versions
            .list_versions(document_id)
            .ok()
            .and_then(|v| v.first().map(|x| x.version_id.clone()))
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
            event_id: next_audit_event_id(
                Some(&canonical.meta.id),
                &actor_label,
                spec.audit_action,
                spec.now_epoch_secs,
            ),
            document_id: Some(canonical.meta.id.clone()),
            actor: actor_label.clone(),
            action: spec.audit_action.to_string(),
            status: "succeeded".to_string(),
            details_redacted: spec.audit_details,
            created_at_epoch_secs: spec.now_epoch_secs,
        };
        let saved = self
            .docs
            .commit_document_change_atomic(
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
        let id = next_audit_event_id(document_id, &actor_label, action, now_epoch_secs);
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

    #[test]
    fn next_audit_event_id_is_unique_across_processes_with_identical_inputs() {
        let a = format_audit_event_id(Some("doc"), "cli", "save", 1_700_000_000, 1);
        let b = format_audit_event_id(Some("doc"), "cli", "save", 1_700_000_000, 1);
        assert_ne!(a, b);
        assert!(a.starts_with("evt_1700000000_1_"));
    }
}
