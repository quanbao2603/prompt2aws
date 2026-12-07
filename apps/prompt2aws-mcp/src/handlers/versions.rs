//! Version history listing and human-approved version restore MCP tools (`MCP-0`).

use p2a_application::WorkspaceDocumentService;
use p2a_ports::{ApprovalAction, ApprovalToken, RunCasSpec, RuntimeRunRecord};
use p2a_schema::fingerprint_topology;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
    whitelist_version_summary, DEFAULT_LIST_PAGE_SIZE, MAX_LIST_PAGE_SIZE,
};
use crate::protocol::rpc_framing::{
    generate_random_nonce, make_hash, unix_now_secs, ToolExecError,
};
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
    ) -> Result<Value, ToolExecError> {
        if args.cursor.is_some() && args.offset.is_some() {
            return Err(ToolExecError::invalid_input(
                "INVALID_PAGINATION",
                "cannot combine 'cursor' and 'offset' parameters",
            ));
        }
        let limit = args
            .limit
            .unwrap_or(DEFAULT_LIST_PAGE_SIZE)
            .clamp(1, MAX_LIST_PAGE_SIZE);
        let filter_hash =
            hash_filter_parts(&["p2a_list_versions", &args.document_id, &limit.to_string()]);
        let offset = match args.cursor.as_deref() {
            Some(c) => decode_cursor(c, "p2a_list_versions", &filter_hash)
                .map_err(|(_, m)| ToolExecError::invalid_input("INVALID_CURSOR", m))?,
            None => args.offset.unwrap_or(0),
        };

        let mut versions = self
            .services
            .workspace()
            .list_versions(&args.document_id)
            .map_err(ToolExecError::from_app_err)?;
        versions.sort_by(|a, b| {
            b.document_revision
                .cmp(&a.document_revision)
                .then_with(|| a.version_id.cmp(&b.version_id))
        });

        let total = versions.len();
        let start = offset.min(total);
        let (page, next_cursor) =
            paginate_slice(&versions, start, limit, "p2a_list_versions", &filter_hash);
        let safe_versions: Vec<Value> = page.iter().map(whitelist_version_summary).collect();

        let mut obj = serde_json::Map::new();
        obj.insert("versions".to_string(), Value::Array(safe_versions));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        obj.insert(
            "pagination".to_string(),
            json!({
                "total": total,
                "offset": start,
                "limit": limit,
                "has_more": next_cursor.is_some(),
                "next_cursor": next_cursor
            }),
        );
        Ok(Value::Object(obj))
    }

    fn execute_approved_restore(
        &mut self,
        args: &RequestRestoreVersionArgs,
        provided: &str,
        now: u64,
    ) -> Result<Value, ToolExecError> {
        if self.consumed_token_ids.contains(provided) {
            return Err(ToolExecError::policy_denied(
                "APPROVAL_TOKEN_REPLAY",
                "restore approval token already consumed (replay rejected)",
            ));
        }
        let runs = self
            .services
            .runtime_runs
            .list_runs(&args.document_id, Some(MCP_RESTORE_RUN_KIND), 100)
            .map_err(ToolExecError::from_app_err)?;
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
            return Err(ToolExecError::policy_denied(
                "APPROVAL_TOKEN_INVALID",
                "unknown or forged restore approval token (human approval required)",
            ));
        };
        if run.status == "pending_approval" {
            return Err(ToolExecError::policy_denied(
                "APPROVAL_REQUIRED",
                "restore request is pending_approval and requires explicit human approval via Local Web UI or CLI (self-approval is forbidden)",
            ));
        }
        if run.status != "approved_by_human" {
            return Err(ToolExecError::conflict(
                "PROPOSAL_ALREADY_DECIDED",
                format!(
                    "restore request cannot be executed (status='{}'; already consumed or rejected)",
                    run.status
                ),
            ));
        }
        if run.expires_at_epoch_secs.is_some_and(|exp| now >= exp) {
            return Err(ToolExecError::policy_denied(
                "PROPOSAL_EXPIRED",
                "restore approval token has expired",
            ));
        }

        let prop_summary = self
            .services
            .runtime_runs
            .get_proposal_summary(&run.run_id, Some(&pending.document_id), now)
            .map_err(ToolExecError::from_app_err)?;
        let restored = self
            .services
            .workspace()
            .restore_version_with_v6_cas(
                &pending.document_id,
                &pending.version_id,
                args.expected_document_revision,
                &self.actor(),
                &pending.token,
                self.services.approval_verifier.as_ref(),
                now,
                Some(RunCasSpec {
                    run_id: &run.run_id,
                    expected_status: "approved_by_human",
                    expected_state_revision: prop_summary.state_revision,
                    new_status: "committed",
                    now_epoch_secs: now,
                    terminal_receipt: None,
                }),
                Some(&run.run_id),
            )
            .map_err(ToolExecError::from_app_err)?;

        self.consumed_token_ids.insert(provided.to_string());

        Ok(json!({
            "status": "restored",
            "version": whitelist_version_summary(&restored.version),
            "target_version_revision": restored.target_version_revision,
            "actor": self.actor().audit_label()
        }))
    }

    fn create_pending_restore_request(
        &self,
        args: &RequestRestoreVersionArgs,
        topo_fp: String,
        now: u64,
    ) -> Result<Value, ToolExecError> {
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
        .map_err(ToolExecError::from_app_err)?;
        let pending = PendingRestore {
            document_id: args.document_id.clone(),
            version_id: args.version_id.clone(),
            expected_revision: args.expected_document_revision,
            token,
        };
        let artifact = serde_json::to_value(&pending).map_err(|e| {
            ToolExecError::internal(
                "SERIALIZE_ERROR",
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
            .map_err(ToolExecError::from_app_err)?;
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

        // NEVER return `approval_token` or `token_id` to the MCP agent.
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
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let topo_fp = fingerprint_topology(&doc)
            .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;

        if let Some(provided) = args.approval_token_id.clone() {
            return self.execute_approved_restore(&args, &provided, now);
        }
        self.create_pending_restore_request(&args, topo_fp, now)
    }
}
