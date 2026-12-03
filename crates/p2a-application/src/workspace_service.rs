//! Pure application use cases for persisted documents, layout commands, and version history.
//!
//! Zero SQLite/HTTP/Tokio dependencies: interacts strictly through `p2a-ports` traits
//! (`DocumentRepository`, `VersionRepository`, `AuditLogPort`, `PolicyPort`).

use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, ApprovalToken, AuditEventRecord, AuditLogPort, DocumentRepository,
    DocumentSummary, DocumentVersionSummary, PolicyPort, PortError, ProposedAction,
    VersionRepository,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    apply_layout_patch, apply_topology_patch, canonicalize_document, fingerprint_full,
    fingerprint_topology, ArchitectureDocument, ArchitecturePage, DocumentMeta, FlowDirection,
    LayoutPatch, PatchApplyOutcome, Topology, TopologyPatch, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use sha2::{Digest, Sha256};

use crate::{
    AiArchitectureService, AiProposalPreview, ApplicationError, CommitProposalRequest,
    CommitProposalResult,
};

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
}

/// Application service orchestrating document persistence, version history, and audit logging.
pub struct WorkspaceDocumentService<'a> {
    docs: &'a dyn DocumentRepository,
    versions: &'a dyn VersionRepository,
    audit: &'a dyn AuditLogPort,
    policy: &'a dyn PolicyPort,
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

    /// Saves a document using optimistic concurrency (`expected_revision`) and records
    /// an immutable version snapshot + redacted audit entry.
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(doc);
        let saved = self
            .docs
            .save_document(expected_revision, &canonical, now_epoch_secs)
            .map_err(ApplicationError::Port)?;
        let parent_ver = self
            .versions
            .list_versions(&canonical.meta.id)
            .ok()
            .and_then(|v| v.first().map(|x| x.version_id.clone()));
        let ver = self
            .versions
            .create_version(
                &canonical,
                parent_ver.as_deref(),
                &actor.audit_label(),
                summary,
                now_epoch_secs,
            )
            .map_err(ApplicationError::Port)?;
        self.record_audit(
            Some(&canonical.meta.id),
            actor,
            "save_document",
            "succeeded",
            serde_json::json!({
                "document_revision": canonical.document_revision,
                "version_id": ver.version_id,
                "topology_fingerprint": saved.topology_fingerprint,
                "summary": summary
            }),
            now_epoch_secs,
        );
        Ok((saved, ver))
    }

    /// Applies a `LayoutPatch` to a stored document using optimistic concurrency.
    /// Guarantees `topology_fingerprint` never changes (`AGENTS.md` §5.2).
    pub fn apply_layout_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyLayoutCommandResult, ApplicationError> {
        let Some(current) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let before_topo_fp = fingerprint_topology(&current)
            .map_err(|e| ApplicationError::Port(PortError::conflict(e.to_string())))?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: before_topo_fp.clone(),
                actual_fingerprint: before_topo_fp,
            });
        }

        let mut next_doc = match apply_layout_patch(&current, patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                let actual_full = fingerprint_full(&current).unwrap_or_default();
                return Err(ApplicationError::EditGateConflict {
                    expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: patch.base_full_fingerprint.clone(),
                    actual_fingerprint: format!("{actual_full} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Port(PortError::conflict(err.to_string())));
            }
        };

        // Invariant check: layout command MUST NOT mutate topology_fingerprint.
        let after_topo_fp = fingerprint_topology(&next_doc)
            .map_err(|e| ApplicationError::Port(PortError::conflict(e.to_string())))?;
        if after_topo_fp != before_topo_fp {
            return Err(ApplicationError::ApprovalRejected {
                reason: "layout command unexpectedly altered topology_fingerprint".to_string(),
            });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = self.save_document(
            Some(expected_revision),
            &next_doc,
            actor,
            "Layout override update",
            now_epoch_secs,
        )?;
        Ok(ApplyLayoutCommandResult {
            document: next_doc,
            summary,
            version,
        })
    }

    /// Applies a manual semantic `TopologyPatch` (e.g., from Web Properties Panel or Catalog Palette)
    /// enforcing optimistic CAS `expected_revision`, full 4-layer `p2a-validator`, and preservation
    /// of unrelated pinned `layout_overrides` (`AGENTS.md` §3.3 & §5).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_topology_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let Some(current) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let current_topo_fp = fingerprint_topology(&current)
            .map_err(|e| ApplicationError::Port(PortError::conflict(e.to_string())))?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: current_topo_fp.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }

        let mut next_doc = match apply_topology_patch(&current, patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: patch.base_topology_fingerprint.clone(),
                    actual_fingerprint: format!("{current_topo_fp} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Port(PortError::conflict(err.to_string())));
            }
        };

        let validator = ArchitectureValidator::new(catalog);
        let validation = validator.validate(&next_doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let summary_text = if patch.summary.trim().is_empty() {
            "Topology update"
        } else {
            patch.summary.as_str()
        };
        let (summary, version) = self.save_document(
            Some(expected_revision),
            &next_doc,
            actor,
            summary_text,
            now_epoch_secs,
        )?;
        Ok(ApplyTopologyCommandResult {
            document: next_doc,
            summary,
            version,
            validation,
        })
    }

    pub fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        self.versions
            .list_versions(document_id)
            .map_err(ApplicationError::Port)
    }

    /// Non-destructive version restore guarded by `PolicyPort` + explicit approval flag/token
    /// and optimistic `expected_revision`.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approved: bool,
        now_epoch_secs: u64,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let decision = self.policy.evaluate_approval(
            actor,
            &ProposedAction::RestoreVersion {
                document_id: document_id.to_string(),
                target_version: expected_revision,
            },
        );
        if decision.is_denied() || (decision.requires_approval() && !approved) {
            self.record_audit(
                Some(document_id),
                actor,
                "restore_version",
                "requires_approval",
                serde_json::json!({ "target_version_id": version_id }),
                now_epoch_secs,
            );
            return Err(ApplicationError::ApprovalRejected {
                reason: format!("restoring version '{version_id}' requires explicit user approval"),
            });
        }

        let (document, version) = self
            .versions
            .restore_version(
                expected_revision,
                document_id,
                version_id,
                &actor.audit_label(),
                now_epoch_secs,
            )
            .map_err(ApplicationError::Port)?;

        self.record_audit(
            Some(document_id),
            actor,
            "restore_version",
            "succeeded",
            serde_json::json!({
                "restored_from_version_id": version_id,
                "new_version_id": version.version_id,
                "new_revision": document.document_revision
            }),
            now_epoch_secs,
        );
        Ok(RestoreVersionResult { document, version })
    }

    /// Commits a validated AI proposal into `DocumentRepository` + `VersionRepository` + `AuditLogPort`.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_approved_proposal(
        &self,
        ai_service: &AiArchitectureService<'_>,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
        expected_topology_fingerprint: String,
        actor: ApprovalActor,
        approval_token: Option<ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let (live_doc, is_new_doc) = match self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        {
            Some(existing) => (existing, false),
            None if expected_revision == 0
                && preview.provenance.base_document_revision == 0
                && preview.provenance.document_id == document_id =>
            {
                let starter = canonicalize_document(&ArchitectureDocument {
                    schema_version: CURRENT_SCHEMA_VERSION,
                    spec_revision: CURRENT_SPEC_REVISION.to_string(),
                    document_revision: 0,
                    meta: DocumentMeta {
                        id: document_id.to_string(),
                        title: preview
                            .proposed_document
                            .as_ref()
                            .map(|d| d.meta.title.clone())
                            .unwrap_or_else(|| "AI Generated Architecture".to_string()),
                        description: Some(
                            "Generated via prompt2aws semantic AI engine".to_string(),
                        ),
                        default_region: Some("us-east-1".to_string()),
                        aws_account_alias: None,
                        catalog_ref: None,
                        tags: vec!["ai-generated".to_string()],
                    },
                    pages: vec![ArchitecturePage {
                        id: preview.provenance.page_id.clone(),
                        name: "Main Architecture".to_string(),
                        direction: FlowDirection::Lr,
                        profiles: vec!["aws".to_string()],
                        topology: Topology::default(),
                        layout_overrides: LayoutOverrides::default(),
                        projections: Default::default(),
                    }],
                    profiles: DocumentProfiles::default(),
                    extensions: Default::default(),
                });
                (starter, true)
            }
            None => {
                return Err(ApplicationError::Port(PortError::not_found(format!(
                    "document '{document_id}' not found"
                ))));
            }
        };

        let committed = ai_service.commit_proposal(
            &live_doc,
            preview,
            &CommitProposalRequest {
                expected_document_revision: expected_revision,
                expected_topology_fingerprint,
                actor: actor.clone(),
                approval_token,
                now_epoch_secs,
            },
        )?;

        let summary_text = preview
            .diff
            .as_ref()
            .map(|d| d.patch_summary.as_str())
            .unwrap_or("Committed AI proposal");
        let cas_expected = if is_new_doc {
            None
        } else {
            Some(expected_revision)
        };
        let (_doc_sum, ver) = self.save_document(
            cas_expected,
            &committed.document,
            &actor,
            summary_text,
            now_epoch_secs,
        )?;
        self.record_audit(
            Some(document_id),
            &actor,
            "commit_ai_proposal",
            "succeeded",
            serde_json::json!({
                "proposal_id": preview.provenance.proposal_id,
                "provider_id": preview.provenance.provider_id,
                "model_id": preview.provenance.model_id,
                "version_id": ver.version_id
            }),
            now_epoch_secs,
        );
        Ok((committed, ver))
    }

    fn record_audit(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        details: serde_json::Value,
        now_epoch_secs: u64,
    ) {
        let mut h = Sha256::new();
        h.update(document_id.unwrap_or("-").as_bytes());
        h.update(actor.audit_label().as_bytes());
        h.update(action.as_bytes());
        h.update(now_epoch_secs.to_string().as_bytes());
        h.update(details.to_string().as_bytes());
        let id = format!(
            "evt_{}",
            hex::encode(h.finalize())
                .chars()
                .take(16)
                .collect::<String>()
        );
        let _ = self.audit.record_event(&AuditEventRecord {
            event_id: id,
            document_id: document_id.map(str::to_string),
            actor: actor.audit_label(),
            action: action.to_string(),
            status: status.to_string(),
            details_redacted: details,
            created_at_epoch_secs: now_epoch_secs,
        });
    }
}
