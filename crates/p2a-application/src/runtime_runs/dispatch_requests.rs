//! Typed proposal creation & internally signed `approval_binding` minting for `ProposalDispatchService` (`MCP-1`, `MCP-3`, `F-R17-08`).

use p2a_ports::{ApprovalAction, ProposalRecord, RuntimeRunRecord};
use p2a_schema::fingerprint_topology;

use super::dispatch_service::ProposalDispatchService;
use super::handoff_helpers::{
    build_pending_proposal_record, count_doc_elements, insert_approval_binding,
    PendingProposalRecordInput,
};
use super::proposal_dtos::{
    CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateSignedDiagramToIacProposalRequest, CreateTypedMcpProposalRequest,
    MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::runtime_runs::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::workspace_service::{delete_document_fingerprint, delete_document_proposal_id};
use crate::ApplicationError;

impl ProposalDispatchService {
    /// Persists a typed `mcp_proposal` envelope (`schema_version = 2`) enforcing pre-doc draft rules.
    pub fn create_typed_mcp_proposal(
        &self,
        req: CreateTypedMcpProposalRequest,
    ) -> Result<ProposalRecord, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.proposer_actor.audit_label(), req.created_at_epoch_secs)?;
        if req.is_pre_document_draft && !req.subtype.is_pre_doc_creation_allowed() {
            return Err(ApplicationError::InvalidInput {
                code: "PRE_DOC_DRAFT_FORBIDDEN",
                message: format!(
                    "proposal subtype '{}' cannot be created as a pre-document draft",
                    req.subtype.as_str()
                ),
            });
        }
        let is_overwrite = !req.is_pre_document_draft;
        let mut artifact = serde_json::json!({
            "schema_version": 2,
            "proposal_subtype": req.subtype.as_str(),
            "target_action": req.subtype.target_action(is_overwrite),
            "proposer_actor": req.proposer_actor.audit_label(),
            "proposed_doc": req.proposed_document,
            "diff": req.diff,
        });
        insert_approval_binding(&mut artifact, req.approval_binding)?;
        let record = build_pending_proposal_record(PendingProposalRecordInput {
            proposal_id: req.proposal_id,
            document_id: req.document_id,
            is_pre_document_draft: req.is_pre_document_draft,
            kind: MCP_PROPOSAL_RUN_KIND,
            document_revision: req.base_document_revision,
            fingerprint: req.base_topology_fingerprint,
            engine_version: req.engine_version,
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            ttl_secs: req.ttl_secs,
        });
        self.proposal_lifecycle.save_proposal(&record)?;
        Ok(record)
    }

    /// Persists a typed `mcp_proposal` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_typed_mcp_proposal(
        &self,
        mut req: CreateTypedMcpProposalRequest,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let action = if !req.is_pre_document_draft
                && req.subtype.target_action(true) == "import_overwrite"
            {
                ApprovalAction::ImportOverwrite
            } else {
                ApprovalAction::CommitAiProposal
            };
            let token = ApprovalTokenService::issue_signed_action_token_req(
                IssueActionTokenRequest {
                    proposal_id: &req.proposal_id,
                    action,
                    actor: req.proposer_actor.clone(),
                    document_id: &req.document_id,
                    expected_revision: req.base_document_revision,
                    topology_fingerprint: &req.base_topology_fingerprint,
                    now_epoch_secs: req.created_at_epoch_secs,
                    ttl_secs: req.ttl_secs,
                    nonce,
                },
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_typed_mcp_proposal(req)
    }

    /// Validates snapshot existence and live document CAS BEFORE persisting `mcp_restore_request`.
    pub fn create_restore_request_proposal(
        &self,
        req: CreateRestoreRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.proposer_actor.audit_label(), req.created_at_epoch_secs)?;
        let Some(live_doc) = self.doc_reads.get_document(&req.document_id)? else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            });
        };
        let live_fp = fingerprint_topology(&live_doc)?;
        if live_doc.document_revision != req.expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: req.expected_revision,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: live_fp.clone(),
                actual_fingerprint: live_fp,
            });
        }
        let Some(snapshot) = self
            .versions
            .get_version_snapshot(&req.document_id, &req.version_id)?
        else {
            return Err(ApplicationError::NotFound {
                code: "VERSION_NOT_FOUND",
                message: format!(
                    "version '{}' not found for document '{}'",
                    req.version_id, req.document_id
                ),
            });
        };
        let snap_counts = count_doc_elements(&snapshot.document);
        let mut artifact = serde_json::json!({
            "schema_version": 2,
            "document_id": req.document_id,
            "version_id": req.version_id,
            "target_version_revision": snapshot.meta.document_revision,
            "expected_revision": req.expected_revision,
            "proposer_actor": req.proposer_actor.audit_label(),
            "snapshot_summary": snap_counts,
        });
        insert_approval_binding(&mut artifact, req.approval_binding)?;
        let record = build_pending_proposal_record(PendingProposalRecordInput {
            proposal_id: req.proposal_id,
            document_id: req.document_id,
            is_pre_document_draft: false,
            kind: MCP_RESTORE_REQUEST_RUN_KIND,
            document_revision: req.expected_revision,
            fingerprint: live_fp,
            engine_version: "p2a-restore/2".to_string(),
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            ttl_secs: req.ttl_secs,
        });
        self.proposal_lifecycle.save_proposal(&record)?;
        Ok(record)
    }

    /// Persists an `mcp_restore_request` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_restore_request_proposal(
        &self,
        mut req: CreateRestoreRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let token = ApprovalTokenService::issue_signed_action_token_req(
                IssueActionTokenRequest {
                    proposal_id: &req.proposal_id,
                    action: ApprovalAction::RestoreVersion,
                    actor: req.proposer_actor.clone(),
                    document_id: &req.document_id,
                    expected_revision: req.expected_revision,
                    topology_fingerprint,
                    now_epoch_secs: req.created_at_epoch_secs,
                    ttl_secs: req.ttl_secs,
                    nonce,
                },
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_restore_request_proposal(req)
    }

    /// Validates document existence and CAS BEFORE persisting `mcp_delete_request` (no `proposed_doc`).
    pub fn create_delete_request_proposal(
        &self,
        req: CreateDeleteRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.proposer_actor.audit_label(), req.created_at_epoch_secs)?;
        let Some(live_doc) = self.doc_reads.get_document(&req.document_id)? else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            });
        };
        let fp = delete_document_fingerprint(&live_doc);
        if live_doc.document_revision != req.expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: req.expected_revision,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: fp.clone(),
                actual_fingerprint: fp,
            });
        }
        let counts = count_doc_elements(&live_doc);
        let binding_id = delete_document_proposal_id(&req.document_id, req.expected_revision);
        let mut artifact = serde_json::json!({
            "schema_version": 2,
            "document_id": req.document_id,
            "document_title": live_doc.meta.title,
            "expected_revision": req.expected_revision,
            "page_count": live_doc.pages.len(),
            "element_counts": counts,
            "delete_binding_id": binding_id,
            "proposer_actor": req.proposer_actor.audit_label(),
        });
        insert_approval_binding(&mut artifact, req.approval_binding)?;
        let record = build_pending_proposal_record(PendingProposalRecordInput {
            proposal_id: req.proposal_id,
            document_id: req.document_id,
            is_pre_document_draft: false,
            kind: MCP_DELETE_REQUEST_RUN_KIND,
            document_revision: req.expected_revision,
            fingerprint: fp,
            engine_version: "p2a-delete/2".to_string(),
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            ttl_secs: req.ttl_secs,
        });
        self.proposal_lifecycle.save_proposal(&record)?;
        Ok(record)
    }

    /// Persists an `mcp_delete_request` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_delete_request_proposal(
        &self,
        mut req: CreateDeleteRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let bound_id = delete_document_proposal_id(&req.document_id, req.expected_revision);
            let token = ApprovalTokenService::issue_signed_action_token_req(
                IssueActionTokenRequest {
                    proposal_id: &bound_id,
                    action: ApprovalAction::DeleteDocument,
                    actor: req.proposer_actor.clone(),
                    document_id: &req.document_id,
                    expected_revision: req.expected_revision,
                    topology_fingerprint,
                    now_epoch_secs: req.created_at_epoch_secs,
                    ttl_secs: req.ttl_secs,
                    nonce,
                },
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_delete_request_proposal(req)
    }

    /// Persists a `drift_sync_proposal` (`diagram_to_iac`) with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_diagram_to_iac_proposal(
        &self,
        req: CreateSignedDiagramToIacProposalRequest<'_>,
    ) -> Result<RuntimeRunRecord, ApplicationError> {
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        let ttl = req.ttl_secs.clamp(60, 86_400);
        let token = ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: &req.proposal_id,
                action: ApprovalAction::DriftSyncApply,
                actor: req.actor.clone(),
                document_id: req.document_id,
                expected_revision: req.document_revision,
                topology_fingerprint: req.topology_fingerprint,
                now_epoch_secs: req.now_epoch_secs,
                ttl_secs: ttl,
                nonce,
            },
            self.verifier.as_ref(),
        )?;
        let exp = req.now_epoch_secs.saturating_add(ttl);
        let record = RuntimeRunRecord {
            run_id: req.proposal_id,
            document_id: req.document_id.to_string(),
            kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
            document_revision: req.document_revision,
            fingerprint: req.topology_fingerprint.to_string(),
            engine_version: "p2a-drift/2".to_string(),
            status: "pending_approval".to_string(),
            artifact: serde_json::json!({
                "schema_version": 2,
                "proposer_actor": req.actor.audit_label(),
                "source_rel_path": req.source_rel_path,
                "source_kind": req.source_kind,
                "source_fingerprint": req.source_fingerprint,
                "direction": "diagram_to_iac",
                "target_rel_path": req.source_rel_path,
                "diagram_to_iac_hcl": req.proposed_hcl_preview,
                "approval_binding": token,
            }),
            created_at_epoch_secs: req.now_epoch_secs,
            expires_at_epoch_secs: Some(exp),
        };
        let _lease = self.acquire_write_lease("runtime_run", record.created_at_epoch_secs)?;
        self.run_store
            .save_run(&record)
            .map_err(ApplicationError::Port)?;
        Ok(record)
    }
}
