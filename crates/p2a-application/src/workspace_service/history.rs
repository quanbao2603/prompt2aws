//! Version snapshots, non-destructive restore, and approved AI proposal commits for `WorkspaceDocumentService`.

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort,
    DocumentVersionSummary, PortError, ProposedAction, RunCasSpec, WorkspaceLeaseGuard,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ArchitecturePage,
    DocumentMeta, FlowDirection, Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

use super::{AtomicCommitSpec, RestoreVersionResult, WorkspaceDocumentService};
use crate::{
    AiArchitectureService, AiProposalPreview, ApplicationError, CommitProposalRequest,
    CommitProposalResult,
};

struct RestoreApprovalCheck<'a> {
    document_id: &'a str,
    version_id: &'a str,
    expected_revision: u64,
    target_version_revision: u64,
    live_fp: &'a str,
    actor: &'a ApprovalActor,
    approval_token: &'a ApprovalToken,
    verifier: &'a dyn ApprovalTokenVerifierPort,
    now_epoch_secs: u64,
}

impl<'a> WorkspaceDocumentService<'a> {
    pub fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        self.versions
            .list_versions(document_id)
            .map_err(ApplicationError::Port)
    }

    /// Creates an immutable version snapshot for `doc` and records a redacted audit entry.
    pub fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let canonical = canonicalize_document(doc);
        let ver = self
            .versions
            .create_version(
                &canonical,
                parent_version_id,
                &actor.audit_label(),
                summary,
                now_epoch_secs,
            )
            .map_err(ApplicationError::Port)?;
        self.record_audit(
            Some(&canonical.meta.id),
            actor,
            "create_version",
            "succeeded",
            serde_json::json!({
                "document_revision": canonical.document_revision,
                "version_id": ver.version_id,
                "summary": summary
            }),
            now_epoch_secs,
        )?;
        Ok(ver)
    }

    /// Non-destructive version restore guarded by Edit Gate, `PolicyPort`, AND cryptographic
    /// `ApprovalTokenVerifierPort` verification (`AGENTS.md` §8 & §16.0, `P0-2`).
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        self.restore_version_with_run_cas(
            document_id,
            version_id,
            expected_revision,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
            None,
        )
    }

    /// Non-destructive version restore with optional atomic `runtime_runs` status CAS
    /// `(run_id, expected_status, new_status, updated_at_epoch_secs)` executed inside the same
    /// persistence transaction as the document update, version snapshot, and audit event (`P0-2`, `P0-3`).
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version_with_run_cas(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let v6_cas = run_cas.map(|(id, exp, new_st, ts)| RunCasSpec {
            run_id: id,
            expected_status: exp,
            expected_state_revision: 0,
            new_status: new_st,
            now_epoch_secs: ts,
            terminal_receipt: None,
        });
        self.restore_version_with_v6_cas(
            document_id,
            version_id,
            expected_revision,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
            v6_cas,
            None,
        )
    }

    /// DB v6 non-destructive restore supporting typed `mcp_restore_request` proposal binding
    /// (`proposal_id = run_id` OR legacy `version_id`), `state_revision` CAS, and terminal receipt.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version_with_v6_cas(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
        run_cas: Option<RunCasSpec<'_>>,
        proposal_run_id: Option<&str>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        self.restore_version_with_v6_cas_inner(
            document_id,
            version_id,
            expected_revision,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
            run_cas,
            proposal_run_id,
            lease.as_ref(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn restore_version_with_v6_cas_inner(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
        run_cas: Option<RunCasSpec<'_>>,
        proposal_run_id: Option<&str>,
        _lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let Some(current) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };
        let live_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: live_fp.clone(),
                actual_fingerprint: live_fp,
            });
        }

        let Some(target_snapshot) = self
            .versions
            .get_version_snapshot(document_id, version_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "version '{version_id}' not found for document '{document_id}'"
            ))));
        };
        let target_version_revision = target_snapshot.meta.document_revision;

        self.verify_restore_approval(
            &RestoreApprovalCheck {
                document_id,
                version_id,
                expected_revision,
                target_version_revision,
                live_fp: &live_fp,
                actor,
                approval_token,
                verifier,
                now_epoch_secs,
            },
            proposal_run_id,
        )?;

        let mut restored = target_snapshot.document;
        restored.meta.id = document_id.to_string();
        restored.document_revision = expected_revision.saturating_add(1);
        let document = canonicalize_document(&restored);
        let summary_text = format!("Restored snapshot '{version_id}'");
        let full_fp = p2a_schema::fingerprint_full(&document)?;
        let computed_ver_id = super::compute_version_id(
            &document.meta.id,
            document.document_revision,
            &full_fp,
            now_epoch_secs,
        );
        let actor_label = actor.audit_label();
        let ver_record = p2a_ports::DocumentVersionRecord {
            version_id: Some(computed_ver_id.clone()),
            parent_version_id: Some(version_id.to_string()),
            actor: actor_label.clone(),
            summary: summary_text.clone(),
            created_at_epoch_secs: now_epoch_secs,
        };
        let audit_event = p2a_ports::AuditEventRecord {
            event_id: super::next_audit_event_id("restore_version", self.entropy)?,
            document_id: Some(document.meta.id.clone()),
            actor: actor_label.clone(),
            action: "restore_version".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "restored_from_version_id": version_id,
                "target_version_revision": target_version_revision,
                "new_revision": document.document_revision,
                "new_version_id": computed_ver_id
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        self.docs
            .commit_document_change_with_cas_v6(
                &document,
                Some(expected_revision),
                Some(&ver_record),
                Some(&audit_event),
                run_cas,
            )
            .map_err(ApplicationError::Port)?;
        let version = DocumentVersionSummary {
            version_id: computed_ver_id,
            document_id: document.meta.id.clone(),
            document_revision: document.document_revision,
            parent_version_id: Some(version_id.to_string()),
            actor: actor_label,
            summary: summary_text,
            topology_fingerprint: fingerprint_topology(&document)?,
            full_fingerprint: full_fp,
            created_at_epoch_secs: now_epoch_secs,
        };
        Ok(RestoreVersionResult {
            document,
            version,
            target_version_revision,
        })
    }

    /// Commits a validated AI proposal into `DocumentRepository` + `VersionRepository` + `AuditLogPort`
    /// with mandatory cryptographic `ApprovalTokenVerifierPort` enforcement (`P0-2`).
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
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        self.commit_approved_proposal_with_run_cas(
            ai_service,
            document_id,
            preview,
            expected_revision,
            expected_topology_fingerprint,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_approved_proposal_with_run_cas(
        &self,
        ai_service: &AiArchitectureService<'_>,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
        expected_topology_fingerprint: String,
        actor: ApprovalActor,
        approval_token: Option<ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        self.commit_approved_proposal_with_run_cas_inner(
            ai_service,
            document_id,
            preview,
            expected_revision,
            expected_topology_fingerprint,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
            run_cas,
            lease.as_ref(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_approved_proposal_with_run_cas_inner(
        &self,
        ai_service: &AiArchitectureService<'_>,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
        expected_topology_fingerprint: String,
        actor: ApprovalActor,
        approval_token: Option<ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
        run_cas: Option<(&str, &str, &str, u64)>,
        _lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let (live_doc, is_new_doc) =
            self.load_or_build_proposal_base_doc(document_id, preview, expected_revision)?;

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
            verifier,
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
        let canonical = canonicalize_document(&committed.document);
        let parent_ver = self.latest_version_id(&canonical.meta.id);
        let topo_fp = fingerprint_topology(&canonical)?;
        let (_doc_sum, ver) = self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision: cas_expected,
            document: &canonical,
            actor: &actor,
            summary: summary_text,
            parent_version_id: parent_ver,
            audit_action: "commit_ai_proposal",
            audit_details: serde_json::json!({
                "proposal_id": preview.provenance.proposal_id,
                "provider_id": preview.provenance.provider_id,
                "model_id": preview.provenance.model_id,
                "document_revision": canonical.document_revision,
                "topology_fingerprint": topo_fp,
                "summary": summary_text
            }),
            run_cas,
            now_epoch_secs,
        })?;
        Ok((committed, ver))
    }

    fn verify_restore_approval(
        &self,
        ctx: &RestoreApprovalCheck<'_>,
        proposal_run_id: Option<&str>,
    ) -> Result<(), ApplicationError> {
        let decision = self.policy.evaluate_approval(
            ctx.actor,
            &ProposedAction::RestoreVersion {
                document_id: ctx.document_id.to_string(),
                target_version: ctx.target_version_revision,
            },
        );
        if decision.is_denied() {
            self.record_audit(
                Some(ctx.document_id),
                ctx.actor,
                "restore_version",
                "denied",
                serde_json::json!({
                    "target_version_id": ctx.version_id,
                    "target_version_revision": ctx.target_version_revision
                }),
                ctx.now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected {
                reason: format!("policy denied restoring version '{}'", ctx.version_id),
            });
        }
        if decision.requires_approval() {
            let expected_proposal_id = match proposal_run_id {
                Some(run_id) if ctx.approval_token.proposal_id == run_id => run_id,
                _ => ctx.version_id,
            };
            let verify_actor = if proposal_run_id.is_some() {
                &ctx.approval_token.actor
            } else {
                ctx.actor
            };
            if let Err(err) = ctx.verifier.verify_and_consume(
                ctx.approval_token,
                expected_proposal_id,
                ApprovalAction::RestoreVersion,
                verify_actor,
                ctx.document_id,
                ctx.expected_revision,
                ctx.live_fp,
                ctx.now_epoch_secs,
            ) {
                self.record_audit(
                    Some(ctx.document_id),
                    ctx.actor,
                    "restore_version",
                    "approval_rejected",
                    serde_json::json!({
                        "target_version_id": ctx.version_id,
                        "target_version_revision": ctx.target_version_revision,
                        "reason": err.message
                    }),
                    ctx.now_epoch_secs,
                )?;
                return Err(ApplicationError::ApprovalRejected {
                    reason: err.message,
                });
            }
        }
        Ok(())
    }

    fn load_or_build_proposal_base_doc(
        &self,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
    ) -> Result<(ArchitectureDocument, bool), ApplicationError> {
        match self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        {
            Some(existing) => Ok((existing, false)),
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
                Ok((starter, true))
            }
            None => Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            )))),
        }
    }
}
