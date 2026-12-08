//! Typed 5-kind proposal creation and human-approved MCP commit paths (`MCP-1`, `MCP-3`, `ADR-013`).

use p2a_ports::{ApprovalActor, ApprovalToken, ProposalRecord, ProposedAction, RunCasSpec};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};

use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;
use crate::runtime_run_decisions::{is_create_only_proposal, resolve_action_for_doc_candidate};
use crate::runtime_run_service::RuntimeRunService;
use crate::runtime_run_types::{
    build_terminal_receipt, extract_and_validate_proposed_doc, extract_diff_flags,
    extract_patch_summary, load_and_check_edit_gate, load_proposal_for_decision,
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateTypedMcpProposalRequest, McpProposalCommittedOutcome, MCP_DELETE_REQUEST_RUN_KIND,
    MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::workspace_service::{
    delete_document_fingerprint, delete_document_proposal_id, AtomicCommitSpec,
};
use crate::ApplicationError;

impl RuntimeRunService {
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
        let ttl = req.ttl_secs.clamp(60, 86_400);
        let is_overwrite = !req.is_pre_document_draft;
        let target_action = req.subtype.target_action(is_overwrite);
        let mut artifact = serde_json::json!({
            "schema_version": 2,
            "proposal_subtype": req.subtype.as_str(),
            "target_action": target_action,
            "proposer_actor": req.proposer_actor.audit_label(),
            "proposed_doc": req.proposed_document,
            "diff": req.diff,
        });
        if let (Some(tok), Some(obj)) = (req.approval_binding, artifact.as_object_mut()) {
            let tok_val =
                serde_json::to_value(tok).map_err(|e| ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                })?;
            obj.insert("approval_binding".to_string(), tok_val);
        }
        let record = ProposalRecord {
            run_id: req.proposal_id,
            target_document_id: req.document_id.clone(),
            document_id: if req.is_pre_document_draft {
                None
            } else {
                Some(req.document_id)
            },
            is_pre_document_draft: req.is_pre_document_draft,
            kind: MCP_PROPOSAL_RUN_KIND.to_string(),
            document_revision: req.base_document_revision,
            fingerprint: req.base_topology_fingerprint,
            engine_version: req.engine_version,
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            expires_at_epoch_secs: Some(req.created_at_epoch_secs.saturating_add(ttl)),
            updated_at_epoch_secs: None,
        };
        self.runs.save_proposal(&record)?;
        Ok(record)
    }

    /// Validates snapshot existence and live document CAS BEFORE persisting `mcp_restore_request`.
    pub fn create_restore_request_proposal(
        &self,
        req: CreateRestoreRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.proposer_actor.audit_label(), req.created_at_epoch_secs)?;
        let Some(live_doc) = self.docs.get_document(&req.document_id)? else {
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
        let ttl = req.ttl_secs.clamp(60, 86_400);
        let mut artifact = serde_json::json!({
            "schema_version": 2,
            "document_id": req.document_id,
            "version_id": req.version_id,
            "target_version_revision": snapshot.meta.document_revision,
            "expected_revision": req.expected_revision,
            "proposer_actor": req.proposer_actor.audit_label(),
            "snapshot_summary": snap_counts,
        });
        if let (Some(tok), Some(obj)) = (req.approval_binding, artifact.as_object_mut()) {
            let tok_val =
                serde_json::to_value(tok).map_err(|e| ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                })?;
            obj.insert("approval_binding".to_string(), tok_val);
        }
        let record = ProposalRecord {
            run_id: req.proposal_id,
            target_document_id: req.document_id.clone(),
            document_id: Some(req.document_id),
            is_pre_document_draft: false,
            kind: MCP_RESTORE_REQUEST_RUN_KIND.to_string(),
            document_revision: req.expected_revision,
            fingerprint: live_fp,
            engine_version: "p2a-restore/2".to_string(),
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            expires_at_epoch_secs: Some(req.created_at_epoch_secs.saturating_add(ttl)),
            updated_at_epoch_secs: None,
        };
        self.runs.save_proposal(&record)?;
        Ok(record)
    }

    /// Validates document existence and CAS BEFORE persisting `mcp_delete_request` (no `proposed_doc`).
    pub fn create_delete_request_proposal(
        &self,
        req: CreateDeleteRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        let _lease =
            self.acquire_write_lease(&req.proposer_actor.audit_label(), req.created_at_epoch_secs)?;
        let Some(live_doc) = self.docs.get_document(&req.document_id)? else {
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
        let ttl = req.ttl_secs.clamp(60, 86_400);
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
        if let (Some(tok), Some(obj)) = (req.approval_binding, artifact.as_object_mut()) {
            let tok_val =
                serde_json::to_value(tok).map_err(|e| ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                })?;
            obj.insert("approval_binding".to_string(), tok_val);
        }
        let record = ProposalRecord {
            run_id: req.proposal_id,
            target_document_id: req.document_id.clone(),
            document_id: Some(req.document_id),
            is_pre_document_draft: false,
            kind: MCP_DELETE_REQUEST_RUN_KIND.to_string(),
            document_revision: req.expected_revision,
            fingerprint: fp,
            engine_version: "p2a-delete/2".to_string(),
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact,
            created_at_epoch_secs: req.created_at_epoch_secs,
            expires_at_epoch_secs: Some(req.created_at_epoch_secs.saturating_add(ttl)),
            updated_at_epoch_secs: None,
        };
        self.runs.save_proposal(&record)?;
        Ok(record)
    }

    /// Commits a human-approved MCP proposal (`status == "approved_by_human"`), rejecting
    /// self-approval on `pending_approval` and replay on `committed`/`rejected`.
    pub fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError> {
        let _lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let run = load_proposal_for_decision(
            self.runs.as_ref(),
            &req.proposal_id,
            Some(&req.document_id),
        )?;
        if run.kind != MCP_PROPOSAL_RUN_KIND && run.kind != LONG_SPEC_PREVIEW_RUN_KIND {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!(
                    "commit_human_approved_proposal supports mcp_proposal/long_spec_preview, got '{}'",
                    run.kind
                ),
            });
        }
        let (summary_text, token) = self.verify_approved_proposal_run(&run, &req)?;

        let ws = self.workspace();
        let create_only = is_create_only_proposal(&ws, &run)?;
        let (live_rev, live_fp, expected_cas_rev) = if create_only {
            if req.expected_document_revision != 0 {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision: req.expected_document_revision,
                    actual_revision: 0,
                    expected_fingerprint: run.fingerprint.clone(),
                    actual_fingerprint: run.fingerprint.clone(),
                });
            }
            if ws.open_document(&req.document_id)?.is_some() {
                return Err(ApplicationError::Conflict {
                    code: "DOC_ALREADY_EXISTS",
                    message: format!("document '{}' already exists", req.document_id),
                });
            }
            (0u64, run.fingerprint.clone(), None)
        } else {
            let (live_doc, fp) = load_and_check_edit_gate(
                &ws,
                &req.document_id,
                &run,
                Some(req.expected_document_revision),
            )?;
            (
                live_doc.document_revision,
                fp,
                Some(live_doc.document_revision),
            )
        };

        let mut next_doc = extract_and_validate_proposed_doc(&self.catalog, &run)?;
        let action = resolve_action_for_doc_candidate(&run, create_only);
        self.verifier
            .verify_and_consume(
                &token,
                &req.proposal_id,
                action,
                &req.actor,
                &req.document_id,
                req.expected_document_revision,
                &live_fp,
                req.now_epoch_secs,
            )
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        next_doc.meta.id = req.document_id.clone();
        next_doc.document_revision = if create_only {
            0
        } else {
            live_rev.saturating_add(1)
        };
        let next_doc = canonicalize_document(&next_doc);
        let new_fp = fingerprint_topology(&next_doc)?;
        let reviewer = run
            .artifact
            .get("approved_by")
            .and_then(|v| v.as_str())
            .map(|_| ApprovalActor::WebUser);
        let receipt = build_terminal_receipt(
            &run,
            "committed",
            reviewer.as_ref(),
            Some(&req.actor),
            summary_text.clone(),
            serde_json::json!({
                "document_id": next_doc.meta.id,
                "document_revision": next_doc.document_revision,
                "topology_fingerprint": new_fp,
            }),
            req.now_epoch_secs,
        );
        let (summary, version) = ws.commit_document_atomic_with_v6_run_cas(
            AtomicCommitSpec {
                expected_revision: expected_cas_rev,
                document: &next_doc,
                actor: &req.actor,
                summary: &summary_text,
                parent_version_id: None,
                audit_action: "commit_mcp_proposal",
                audit_details: serde_json::json!({
                    "proposal_id": req.proposal_id,
                    "document_revision": next_doc.document_revision,
                    "summary": summary_text
                }),
                run_cas: None,
                now_epoch_secs: req.now_epoch_secs,
            },
            RunCasSpec {
                run_id: &req.proposal_id,
                expected_status: "approved_by_human",
                expected_state_revision: run.state_revision,
                new_status: "committed",
                now_epoch_secs: req.now_epoch_secs,
                terminal_receipt: Some(&receipt),
            },
        )?;

        Ok(McpProposalCommittedOutcome {
            proposal_id: req.proposal_id,
            document: next_doc,
            summary,
            version,
            approval_token_id: token.token_id,
        })
    }

    fn verify_approved_proposal_run(
        &self,
        run: &ProposalRecord,
        req: &CommitHumanApprovedProposalRequest,
    ) -> Result<(String, ApprovalToken), ApplicationError> {
        if run.status == "pending_approval" {
            return Err(ApplicationError::ApprovalRejected {
                reason: "proposal is pending_approval and requires explicit human approval via Local Web UI or CLI before MCP commit (self-approval is forbidden)".to_string(),
            });
        }
        if run.status != "approved_by_human" {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!(
                    "approval token already consumed or rejected (status='{}'; replay rejected)",
                    run.status
                ),
            });
        }
        if run
            .expires_at_epoch_secs
            .is_some_and(|exp| req.now_epoch_secs >= exp)
        {
            return Err(ApplicationError::ApprovalRejected {
                reason: "proposal approval token has expired".to_string(),
            });
        }

        let summary_text =
            extract_patch_summary(&run.artifact, "Committed human-approved proposal");
        let (has_destructive_deletes, affected_elements) = extract_diff_flags(&run.artifact);
        if self
            .policy
            .evaluate_approval(
                &req.actor,
                &ProposedAction::CommitAiProposal {
                    has_destructive_deletes,
                    affected_elements,
                    summary: summary_text.clone(),
                },
            )
            .is_denied()
        {
            return Err(ApplicationError::ApprovalRejected {
                reason: "policy denied commit for this actor".to_string(),
            });
        }

        let raw_tok = run
            .artifact
            .get("approval_binding")
            .cloned()
            .ok_or_else(|| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: "missing approval_binding in persisted proposal".to_string(),
            })?;
        let token: ApprovalToken =
            serde_json::from_value(raw_tok).map_err(|e| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: format!("invalid approval_binding in persisted proposal: {e}"),
            })?;
        if let Some(provided_id) = req.approval_token_id.as_deref() {
            if provided_id != token.token_id {
                return Err(ApplicationError::ApprovalRejected {
                    reason: "approval_token_id does not match the human-approved proposal token"
                        .to_string(),
                });
            }
        }
        Ok((summary_text, token))
    }
}

fn count_doc_elements(doc: &ArchitectureDocument) -> serde_json::Value {
    let mut node_count = 0usize;
    let mut container_count = 0usize;
    let mut edge_count = 0usize;
    for page in &doc.pages {
        node_count = node_count.saturating_add(page.topology.nodes.len());
        container_count = container_count.saturating_add(page.topology.containers.len());
        edge_count = edge_count.saturating_add(page.topology.edges.len());
    }
    serde_json::json!({
        "page_count": doc.pages.len(),
        "node_count": node_count,
        "container_count": container_count,
        "edge_count": edge_count,
    })
}
