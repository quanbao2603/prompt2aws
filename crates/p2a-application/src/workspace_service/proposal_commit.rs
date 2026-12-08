//! Approved AI proposal commit orchestration for `WorkspaceDocumentService` (`P0-2`, `P0-3`).

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, PortError, WorkspaceLeaseGuard,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ArchitecturePage,
    DocumentMeta, FlowDirection, Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

use super::{AtomicCommitSpec, WorkspaceDocumentService};
use crate::{
    AiArchitectureService, AiProposalPreview, ApplicationError, CommitProposalRequest,
    CommitProposalResult,
};

impl<'a> WorkspaceDocumentService<'a> {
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
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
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
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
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
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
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
