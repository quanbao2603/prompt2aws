//! Approval-gated topology patch proposal & human-approved commit MCP tools (`MCP-0`).

use p2a_ai::{extract_and_parse_wire_patch, summarize_topology_patch, TopologyDiffSummary};
use p2a_application::{
    CommitHumanApprovedProposalRequest, WorkspaceDocumentService, MCP_PROPOSAL_RUN_KIND,
};
use p2a_ports::{ApprovalAction, ApprovalToken, RuntimeRunRecord};
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, ArchitectureDocument, PatchApplyOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::budget::{whitelist_document_summary, whitelist_version_summary};
use crate::protocol::rpc_framing::{
    generate_random_nonce, make_hash, unix_now_secs, ToolExecError,
};
use crate::protocol::McpSession;
use crate::tools::{CommitProposalArgs, ProposeTopologyPatchArgs};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingProposal {
    document_id: String,
    base_revision: u64,
    base_topology_fingerprint: String,
    proposed_doc: ArchitectureDocument,
    diff: TopologyDiffSummary,
    #[serde(rename = "approval_binding")]
    token: ApprovalToken,
}

impl McpSession {
    fn persist_pending_proposal(
        &self,
        doc: &ArchitectureDocument,
        candidate: ArchitectureDocument,
        diff: &TopologyDiffSummary,
        patch_summary: &str,
        now: u64,
    ) -> Result<String, ToolExecError> {
        let topo_fp = fingerprint_topology(doc)
            .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
        let nonce = generate_random_nonce()?;
        let proposal_id = make_hash(
            "mcp_prop",
            &[
                &doc.meta.id,
                &topo_fp,
                &now.to_string(),
                patch_summary,
                &nonce,
            ],
        );

        let token = WorkspaceDocumentService::issue_signed_action_token(
            &proposal_id,
            ApprovalAction::CommitAiProposal,
            self.actor(),
            &doc.meta.id,
            doc.document_revision,
            &topo_fp,
            now,
            900,
            nonce,
            self.services.approval_verifier.as_ref(),
        )
        .map_err(ToolExecError::from_app_err)?;

        let pending = PendingProposal {
            document_id: doc.meta.id.clone(),
            base_revision: doc.document_revision,
            base_topology_fingerprint: topo_fp.clone(),
            proposed_doc: candidate,
            diff: diff.clone(),
            token,
        };

        let _ = self.services.runtime_runs.purge_expired_runs(now);
        let artifact = serde_json::to_value(&pending).map_err(|e| {
            ToolExecError::internal(
                "SERIALIZE_ERROR",
                format!("failed serializing MCP proposal artifact: {e}"),
            )
        })?;
        self.services
            .runtime_runs
            .save_run(&RuntimeRunRecord {
                run_id: proposal_id.clone(),
                document_id: doc.meta.id.clone(),
                kind: MCP_PROPOSAL_RUN_KIND.to_string(),
                document_revision: doc.document_revision,
                fingerprint: topo_fp,
                engine_version: format!("prompt2aws-mcp/{}", env!("CARGO_PKG_VERSION")),
                status: "pending_approval".to_string(),
                artifact,
                created_at_epoch_secs: now,
                expires_at_epoch_secs: Some(now.saturating_add(900)),
            })
            .map_err(ToolExecError::from_app_err)?;
        Ok(proposal_id)
    }

    pub(crate) fn tool_propose_topology_patch(
        &mut self,
        args: ProposeTopologyPatchArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;

        // 1. Strict wire firewall rejects coordinates, waypoints, or Draw.io XML.
        let patch = extract_and_parse_wire_patch(&args.patch_json)
            .map_err(|e| ToolExecError::invalid_input("WIRE_FIREWALL_REJECTED", e.to_string()))?;

        let page = doc
            .pages
            .iter()
            .find(|p| p.id == patch.target_page_id)
            .ok_or_else(|| {
                ToolExecError::not_found(
                    "PAGE_NOT_FOUND",
                    format!("page '{}' not found", patch.target_page_id),
                )
            })?;
        let diff = summarize_topology_patch(page, &patch);

        // 2. Edit Gate check
        let candidate = match apply_topology_patch(&doc, &patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Ok(json!({
                    "status": "conflict",
                    "committed": false,
                    "conflict": conflict
                }));
            }
            Err(err) => {
                return Err(ToolExecError::invalid_input(
                    "PATCH_APPLY_ERROR",
                    err.to_string(),
                ))
            }
        };

        // 3. Domain + AWS scope validation against live catalog
        let validation = self
            .services
            .validator
            .validate_document_default(&candidate);
        if validation.has_errors() {
            return Ok(json!({
                "status": "validation_failed",
                "committed": false,
                "issues": validation.issues
            }));
        }

        let now = unix_now_secs();
        let proposal_id =
            self.persist_pending_proposal(&doc, candidate, &diff, &patch.summary, now)?;

        self.audit(
            Some(&doc.meta.id),
            "mcp_propose_topology_patch",
            "pending_approval",
            json!({
                "proposal_id": proposal_id,
                "has_destructive_deletes": diff.has_destructive_deletes
            }),
            now,
        )?;

        // NEVER return `approval_token` or `token_id` to the MCP agent.
        Ok(json!({
            "status": "pending_approval",
            "committed": false,
            "requires_human_approval": true,
            "proposal_id": proposal_id,
            "document_id": doc.meta.id,
            "base_revision": doc.document_revision,
            "diff_summary": diff.patch_summary,
            "diff": diff,
            "validation_warnings": validation.warnings().count(),
            "approval_instructions": "Human approval required. Ask the user to review and approve this proposal in the prompt2aws Local Web Canvas or CLI before committing."
        }))
    }

    pub(crate) fn tool_commit_proposal(
        &mut self,
        args: CommitProposalArgs,
    ) -> Result<Value, ToolExecError> {
        if let Some(provided_token_id) = args.approval_token_id.as_deref() {
            if self.consumed_token_ids.contains(provided_token_id) {
                return Err(ToolExecError::policy_denied(
                    "APPROVAL_TOKEN_REPLAY",
                    "approval token has already been used (replay rejected)",
                ));
            }
        }

        let now = unix_now_secs();
        let outcome = self
            .services
            .runtime_runs
            .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
                document_id: args.document_id.clone(),
                proposal_id: args.proposal_id.clone(),
                expected_document_revision: args.expected_document_revision,
                actor: self.actor(),
                approval_token_id: args.approval_token_id,
                now_epoch_secs: now,
            })
            .map_err(ToolExecError::from_app_err)?;

        self.consumed_token_ids
            .insert(outcome.approval_token_id.clone());

        self.audit(
            Some(&args.document_id),
            "mcp_commit_proposal",
            "committed",
            json!({
                "proposal_id": args.proposal_id,
                "version_id": outcome.version.version_id,
                "new_revision": outcome.document.document_revision
            }),
            now,
        )?;

        Ok(json!({
            "status": "committed",
            "committed": true,
            "document": whitelist_document_summary(&outcome.summary),
            "version": whitelist_version_summary(&outcome.version),
            "actor": self.actor().audit_label()
        }))
    }
}
