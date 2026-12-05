//! Version history listing and human-approved version restore MCP tools (`P0-2`, `P0-3`).

use p2a_application::WorkspaceDocumentService;
use p2a_ports::{ApprovalAction, ApprovalToken, RuntimeRunRecord};
use p2a_schema::fingerprint_topology;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{generate_random_nonce, make_hash, unix_now_secs};
use crate::protocol::{McpSession, MCP_RESTORE_RUN_KIND};
use crate::tools::{ListVersionsArgs, RequestRestoreVersionArgs};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingRestore {
    document_id: String,
    version_id: String,
    expected_revision: u64,
    #[serde(rename = "approval_binding")]
    token: ApprovalToken,
}

impl McpSession {
    pub(crate) fn tool_list_versions(
        &self,
        args: ListVersionsArgs,
    ) -> Result<Value, (i32, String)> {
        let versions = self
            .services
            .workspace()
            .list_versions(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?;
        let total = versions.len();
        let offset = args.offset.unwrap_or(0).min(total);
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let page: Vec<_> = versions.into_iter().skip(offset).take(limit).collect();
        Ok(json!({
            "versions": page,
            "pagination": { "total": total, "offset": offset, "limit": limit }
        }))
    }

    fn execute_approved_restore(
        &mut self,
        args: &RequestRestoreVersionArgs,
        provided: &str,
        now: u64,
    ) -> Result<Value, (i32, String)> {
        if self.consumed_token_ids.contains(provided) {
            return Err((
                -32003,
                "restore approval token already consumed (replay rejected)".to_string(),
            ));
        }
        let runs = self
            .services
            .runtime_runs
            .list_runs(&args.document_id, Some(MCP_RESTORE_RUN_KIND), 100)
            .map_err(|e| (-32000, e.to_string()))?;
        let matched = runs.into_iter().find_map(|run| {
            let pending = serde_json::from_value::<PendingRestore>(run.artifact.clone()).ok()?;
            if pending.document_id == args.document_id
                && pending.version_id == args.version_id
                && pending.token.token_id == provided
            {
                Some((run, pending))
            } else {
                None
            }
        });
        let Some((run, pending)) = matched else {
            return Err((
                -32003,
                "unknown or forged restore approval token (human approval required)".to_string(),
            ));
        };
        if run.status == "pending_approval" {
            return Err((
                -32003,
                "restore request is pending_approval and requires explicit human approval via Local Web UI or CLI (self-approval is forbidden)".to_string(),
            ));
        }
        if run.status != "approved_by_human" {
            return Err((
                -32003,
                format!(
                    "restore request cannot be executed (status='{}'; already consumed or rejected)",
                    run.status
                ),
            ));
        }
        if run.expires_at_epoch_secs.is_some_and(|exp| now >= exp) {
            return Err((-32003, "restore approval token has expired".to_string()));
        }

        let restored = self
            .services
            .workspace()
            .restore_version_with_run_cas(
                &pending.document_id,
                &pending.version_id,
                args.expected_document_revision,
                &self.actor(),
                &pending.token,
                self.services.approval_verifier.as_ref(),
                now,
                Some((&run.run_id, "approved_by_human", "committed", now)),
            )
            .map_err(|e| (-32003, e.to_string()))?;

        self.consumed_token_ids.insert(provided.to_string());

        Ok(json!({
            "status": "restored",
            "version": restored.version,
            "target_version_revision": restored.target_version_revision,
            "actor": self.actor().audit_label()
        }))
    }

    fn create_pending_restore_request(
        &self,
        args: &RequestRestoreVersionArgs,
        topo_fp: String,
        now: u64,
    ) -> Result<Value, (i32, String)> {
        let nonce = generate_random_nonce()?;
        let proposal_id = make_hash(
            "mcp_rst",
            &[
                &args.document_id,
                &args.version_id,
                &now.to_string(),
                &nonce,
            ],
        );
        let token = WorkspaceDocumentService::issue_signed_action_token(
            &args.version_id,
            ApprovalAction::RestoreVersion,
            self.actor(),
            &args.document_id,
            args.expected_document_revision,
            &topo_fp,
            now,
            900,
            nonce,
            self.services.approval_verifier.as_ref(),
        )
        .map_err(|e| (-32000, e.to_string()))?;
        let pending = PendingRestore {
            document_id: args.document_id.clone(),
            version_id: args.version_id.clone(),
            expected_revision: args.expected_document_revision,
            token,
        };
        let artifact = serde_json::to_value(&pending).map_err(|e| {
            (
                -32000,
                format!("failed serializing MCP restore request: {e}"),
            )
        })?;
        let _ = self.services.runtime_runs.purge_expired_runs(now);
        self.services
            .runtime_runs
            .save_run(&RuntimeRunRecord {
                run_id: proposal_id.clone(),
                document_id: args.document_id.clone(),
                kind: MCP_RESTORE_RUN_KIND.to_string(),
                document_revision: args.expected_document_revision,
                fingerprint: topo_fp,
                engine_version: format!("prompt2aws-mcp/{}", env!("CARGO_PKG_VERSION")),
                status: "pending_approval".to_string(),
                artifact,
                created_at_epoch_secs: now,
                expires_at_epoch_secs: Some(now.saturating_add(900)),
            })
            .map_err(|e| {
                (
                    -32000,
                    format!("failed persisting pending restore request: {e}"),
                )
            })?;
        self.audit(
            Some(&args.document_id),
            "mcp_request_restore_version",
            "pending_approval",
            json!({
                "proposal_id": proposal_id,
                "target_version_id": args.version_id
            }),
            now,
        )?;

        // NEVER return `approval_token` or `token_id` to the MCP agent (eliminates self-approval, P0-2).
        Ok(json!({
            "status": "pending_approval",
            "committed": false,
            "requires_human_approval": true,
            "proposal_id": proposal_id,
            "document_id": args.document_id,
            "target_version_id": args.version_id,
            "diff_summary": format!(
                "Restore document '{}' to version '{}'",
                args.document_id, args.version_id
            ),
            "approval_instructions": "Human approval required. Ask the user to review and approve this restore request in the prompt2aws Local Web Canvas or CLI."
        }))
    }

    pub(crate) fn tool_request_restore_version(
        &mut self,
        args: RequestRestoreVersionArgs,
    ) -> Result<Value, (i32, String)> {
        let now = unix_now_secs();
        let doc = self
            .services
            .workspace()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, "document not found".to_string()))?;
        let topo_fp = fingerprint_topology(&doc).map_err(|e| (-32000, e.to_string()))?;

        if let Some(provided) = args.approval_token_id.clone() {
            return self.execute_approved_restore(&args, &provided, now);
        }
        self.create_pending_restore_request(&args, topo_fp, now)
    }
}
