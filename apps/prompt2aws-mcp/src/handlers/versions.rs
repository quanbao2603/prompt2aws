//! Version history listing and human-approved version restore MCP tools (`MCP-1`, `S4-2`).

use p2a_application::{
    CreateRestoreRequestProposal, DocumentQueries, ProposalWorkflowFacade,
    RestoreVersionWithV6CasInput, VersionHistoryFacade,
};
use p2a_ports::{ApprovalActor, ApprovalToken, RunCasSpec};
use p2a_schema::fingerprint_topology;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::handlers::ai_proposals::map_proposal_execution_err;
use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
    whitelist_version_summary, DEFAULT_LIST_PAGE_SIZE, MAX_LIST_PAGE_SIZE,
};
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{make_hash, unix_now_secs, ToolExecError};
use crate::protocol::{McpEntropyHandle, MCP_RESTORE_RUN_KIND};
use crate::tools::{
    DiffVersionArgs, GetHistoryStatusArgs, ListVersionsArgs, RequestRestoreVersionArgs,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingRestore {
    document_id: String,
    version_id: String,
    expected_revision: u64,
    #[serde(rename = "approval_binding")]
    token: ApprovalToken,
}

pub(crate) struct RequestRestoreVersionDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub version_facade: VersionHistoryFacade<'a>,
    pub proposals: ProposalWorkflowFacade<'a>,
    pub policy_guard: &'a McpPolicyGuard,
    pub nonce_source: &'a McpEntropyHandle,
    pub actor: &'a ApprovalActor,
}

pub(crate) fn list_versions(
    version_facade: &VersionHistoryFacade<'_>,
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

    let mut versions = version_facade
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
    deps: &RequestRestoreVersionDeps<'_>,
    document_id: &str,
    version_id: &str,
    expected_document_revision: u64,
    provided: &str,
    now: u64,
) -> Result<Value, ToolExecError> {
    if deps.policy_guard.is_token_consumed(provided) {
        return Err(ToolExecError::policy_denied(
            "APPROVAL_TOKEN_REPLAY",
            "restore approval token already consumed (replay rejected)",
        ));
    }
    let runs = deps
        .proposals
        .list_runs(document_id, Some(MCP_RESTORE_RUN_KIND), 100)
        .map_err(ToolExecError::from_app_err)?;
    let matched = runs.into_iter().find_map(|run| {
        let pending = serde_json::from_value::<PendingRestore>(run.artifact.clone()).ok()?;
        if pending.document_id == document_id
            && pending.version_id == version_id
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
        let handoff = deps
            .policy_guard
            .build_review_handoff(Some(document_id), &run.run_id);
        return Err(ToolExecError::policy_denied(
            "APPROVAL_REQUIRED",
            "restore request is pending_approval and requires explicit human approval via Local Web UI or CLI (self-approval is forbidden)",
        )
        .with_recovery(
            "Ask a human reviewer to approve this restore request via Local Web Canvas or CLI (`prompt2aws proposals approve`) before retrying.",
            None,
            Some(json!({
                "proposal_id": run.run_id,
                "document_id": document_id,
                "review_handoff": handoff
            })),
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

    let prop_summary = deps
        .proposals
        .get_proposal_summary(&run.run_id, Some(&pending.document_id), now)
        .map_err(ToolExecError::from_app_err)?;
    let restored = deps
        .version_facade
        .restore_version_with_v6_cas(RestoreVersionWithV6CasInput {
            document_id: &pending.document_id,
            version_id: &pending.version_id,
            expected_revision: expected_document_revision,
            actor: deps.actor,
            approval_token: &pending.token,
            now_epoch_secs: now,
            run_cas: Some(RunCasSpec {
                run_id: &run.run_id,
                expected_status: "approved_by_human",
                expected_state_revision: prop_summary.state_revision,
                new_status: "committed",
                now_epoch_secs: now,
                terminal_receipt: None,
            }),
            proposal_id: Some(&run.run_id),
        })
        .map_err(ToolExecError::from_app_err)?;

    deps.policy_guard.mark_token_consumed(provided.to_string());

    Ok(json!({
        "status": "restored",
        "version": whitelist_version_summary(&restored.version),
        "target_version_revision": restored.target_version_revision,
        "actor": deps.actor.audit_label()
    }))
}

fn create_pending_restore_request(
    deps: &RequestRestoreVersionDeps<'_>,
    document_id: &str,
    version_id: &str,
    expected_document_revision: u64,
    topo_fp: String,
    now: u64,
) -> Result<Value, ToolExecError> {
    let nonce = deps.nonce_source.random_nonce_hex()?;
    let proposal_id = make_hash(
        "mcp_rst",
        &[document_id, version_id, &now.to_string(), &nonce],
    );

    let _ = deps.proposals.purge_expired_runs(now);
    let record = deps
        .proposals
        .create_signed_restore_request_proposal(
            CreateRestoreRequestProposal {
                proposal_id: proposal_id.clone(),
                document_id: document_id.to_string(),
                version_id: version_id.to_string(),
                expected_revision: expected_document_revision,
                proposer_actor: deps.actor.clone(),
                approval_binding: None,
                created_at_epoch_secs: now,
                ttl_secs: 900,
            },
            &topo_fp,
        )
        .map_err(ToolExecError::from_app_err)?;

    deps.policy_guard.audit(
        deps.actor,
        Some(document_id),
        "mcp_request_restore_version",
        "pending_approval",
        json!({
            "proposal_id": record.run_id,
            "target_version_id": version_id
        }),
        now,
    )?;

    let review_handoff = deps
        .policy_guard
        .build_review_handoff(Some(document_id), &record.run_id);
    // NEVER return `approval_token` or `token_id` to the MCP agent.
    Ok(json!({
        "status": "pending_approval",
        "committed": false,
        "requires_human_approval": true,
        "proposal_id": record.run_id,
        "kind": record.kind,
        "state_revision": record.state_revision,
        "expires_at_epoch_secs": record.expires_at_epoch_secs,
        "document_id": document_id,
        "target_version_id": version_id,
        "diff_summary": format!(
            "Restore document '{}' to version '{}'",
            document_id, version_id
        ),
        "review_handoff": review_handoff,
        "approval_instructions": "Human approval required. Ask the user to review and approve this restore request in the prompt2aws Local Web Canvas or CLI."
    }))
}

pub(crate) fn request_restore_version(
    deps: RequestRestoreVersionDeps<'_>,
    args: RequestRestoreVersionArgs,
) -> Result<Value, ToolExecError> {
    let now = unix_now_secs();
    let proposal_id = args
        .proposal_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let token_id = args
        .approval_token_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if proposal_id.is_some() && token_id.is_some() {
        return Err(ToolExecError::invalid_input(
            "INVALID_TARGET",
            "provide at most one of 'proposal_id' or 'approval_token_id'",
        ));
    }

    if let Some(pid) = proposal_id {
        let restored = deps
            .proposals
            .execute_approved_restore_by_proposal(
                &args.document_id,
                pid,
                args.expected_document_revision,
                deps.actor,
                now,
            )
            .map_err(|e| {
                map_proposal_execution_err(
                    &deps.proposals,
                    deps.policy_guard,
                    &args.document_id,
                    pid,
                    e,
                )
            })?;
        return Ok(json!({
            "status": "restored",
            "version": whitelist_version_summary(&restored.version),
            "target_version_revision": restored.target_version_revision,
            "actor": deps.actor.audit_label()
        }));
    }

    let version_id = args
        .version_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ToolExecError::invalid_input(
                "MISSING_VERSION_ID",
                "'version_id' is required when requesting a restore or executing by approval_token_id",
            )
            .with_recovery(
                "List versions via p2a_list_versions and pass 'version_id', or pass 'proposal_id' once a human approved your restore request.",
                Some("p2a_list_versions"),
                Some(json!({ "document_id": args.document_id })),
            )
        })?;

    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let topo_fp = fingerprint_topology(&doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;

    if let Some(provided) = token_id {
        return execute_approved_restore(
            &deps,
            &args.document_id,
            version_id,
            args.expected_document_revision,
            provided,
            now,
        );
    }
    create_pending_restore_request(
        &deps,
        &args.document_id,
        version_id,
        args.expected_document_revision,
        topo_fp,
        now,
    )
}

pub(crate) fn diff_version(
    version_facade: &VersionHistoryFacade<'_>,
    args: DiffVersionArgs,
) -> Result<Value, ToolExecError> {
    let bundle = version_facade
        .get_version_diff(&args.document_id, &args.version_id)
        .map_err(ToolExecError::from_app_err)?;

    // Strictly omit `snapshot_document` and `page_layouts` (`MCP-3`).
    Ok(json!({
        "document_id": bundle.document_id,
        "live_revision": bundle.live_revision,
        "version_id": bundle.version_id,
        "version_revision": bundle.version_revision,
        "summary": bundle.summary,
        "pages": bundle.pages,
        "layout_unavailable_reason": bundle.layout_unavailable_reason
    }))
}

pub(crate) fn get_history_status(
    queries: &DocumentQueries<'_>,
    version_facade: &VersionHistoryFacade<'_>,
    args: GetHistoryStatusArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let state = version_facade
        .get_history_state(&doc.meta.id)
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "current_version_id": state.current_version_id,
        "can_undo": state.can_undo,
        "can_redo": state.can_redo,
        "redo_count": state.redo_count,
        "undo_target_version_id": state.undo_target_version_id,
        "redo_target_version_id": state.redo_target_version_id,
        "versions_count": state.versions.len()
    }))
}
