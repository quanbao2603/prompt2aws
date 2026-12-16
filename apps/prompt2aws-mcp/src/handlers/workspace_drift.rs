//! Workspace IaC discovery, directional drift persistence, and whitelisted audit query (`MCP-5`).

use p2a_application::{
    ApplicationError, CreateSignedDiagramToIacProposalRequest, DriftCompareDirectionalRequest,
    DriftComparePathRequest, DriftSyncDirection, GovernanceDriftFacade, ProposalSubtype,
    DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use p2a_ports::{ApprovalActor, PortErrorCategory, MAX_IAC_FILE_BYTES};
use p2a_schema::{apply_topology_patch, fingerprint_topology, PatchApplyOutcome};
use serde_json::{json, Value};

use crate::handlers::ai_proposals::{
    persist_typed_proposal_record, ProposalPersistenceDeps, TypedProposalRecordInput,
};
use crate::handlers::analysis::{compare_document_with_iac, CompareWithIacInput};
use crate::handlers::analysis_proposal::GovernanceProposalDeps;
use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::{make_hash, unix_now_secs, ToolExecError};
use crate::protocol::McpEntropyHandle;
use crate::tools::{
    CompareSourceKindArg, CompareWorkspaceDriftArgs, DriftDirectionArg, ListAuditEventsArgs,
    ListWorkspaceIacFilesArgs, ProposeDiagramToIacArgs, ProposeIacToDiagramArgs,
};

pub(crate) fn list_workspace_iac_files(
    governance_drift: &GovernanceDriftFacade<'_>,
    _args: ListWorkspaceIacFilesArgs,
) -> Result<Value, ToolExecError> {
    let entries = governance_drift
        .list_workspace_iac_files()
        .map_err(ToolExecError::from_app_err)?;
    let files: Vec<Value> = entries
        .into_iter()
        .map(|e| {
            json!({
                "rel_path": e.rel_path,
                "extension": e.extension,
                "size_bytes": e.size_bytes
            })
        })
        .collect();
    Ok(json!({
        "file_count": files.len(),
        "files": files
    }))
}

pub(crate) fn compare_workspace_drift(
    governance_drift: &GovernanceDriftFacade<'_>,
    policy_guard: &McpPolicyGuard,
    nonce_source: &McpEntropyHandle,
    actor: &ApprovalActor,
    args: CompareWorkspaceDriftArgs,
) -> Result<Value, ToolExecError> {
    let direction = args.direction.map(|d| match d {
        DriftDirectionArg::IacToDiagram => DriftSyncDirection::IacToDiagram,
        DriftDirectionArg::DiagramToIac => DriftSyncDirection::DiagramToIac,
    });

    if direction == Some(DriftSyncDirection::DiagramToIac) {
        let write_target = args.target_rel_path.as_deref().unwrap_or(&args.rel_path);
        let _ = policy_guard.check_export_path(write_target)?;
    } else if direction.is_none() {
        if let Some(ref target_rel) = args.target_rel_path {
            let _ = policy_guard.check_export_path(target_rel)?;
        }
    }

    let now = unix_now_secs();
    let nonce = nonce_source.random_nonce_hex()?;
    let outcome = governance_drift
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: args.document_id,
                rel_path: args.rel_path,
                source_kind: args.source_kind.map(|k| k.as_str().to_string()),
                policy: args.policy.map(|p| p.as_str().to_string()),
                actor: actor.clone(),
                nonce,
                now_epoch_secs: now,
            },
            direction,
            target_rel_path: args.target_rel_path,
        })
        .map_err(ToolExecError::from_app_err)?;

    let dir_label = direction.map_or("both", |d| d.as_str());
    policy_guard.audit(
        actor,
        Some(&outcome.document_id),
        "mcp_compare_workspace_drift",
        "pending_approval",
        json!({
            "proposal_id": outcome.proposal_id,
            "source_rel_path": outcome.source_rel_path,
            "direction": dir_label
        }),
        now,
    )?;

    let review_handoff =
        policy_guard.build_review_handoff(Some(&outcome.document_id), &outcome.proposal_id);
    // Strictly omit `outcome.approval_token` from MCP output!
    Ok(json!({
        "status": "pending_approval",
        "committed": false,
        "requires_approval": outcome.requires_approval,
        "proposal_id": outcome.proposal_id,
        "kind": DRIFT_SYNC_PROPOSAL_RUN_KIND,
        "state_revision": 0,
        "expires_at_epoch_secs": now.saturating_add(900),
        "document_id": outcome.document_id,
        "document_revision": outcome.document_revision,
        "base_topology_fingerprint": outcome.base_topology_fingerprint,
        "source_rel_path": outcome.source_rel_path,
        "source_kind": outcome.source_kind,
        "source_fingerprint": outcome.source_fingerprint,
        "direction": dir_label,
        "comparison": outcome.comparison,
        "review_handoff": review_handoff
    }))
}

pub(crate) fn list_audit_events(
    policy_guard: &McpPolicyGuard,
    args: ListAuditEventsArgs,
) -> Result<Value, ToolExecError> {
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let events = policy_guard.list_audit_events(args.document_id.as_deref(), limit)?;

    let safe_events: Vec<Value> = events
        .into_iter()
        .map(|e| {
            json!({
                "event_id": e.event_id,
                "document_id": e.document_id,
                "actor": e.actor,
                "action": e.action,
                "status": e.status,
                "details_redacted": whitelist_audit_details(e.details_redacted),
                "created_at_epoch_secs": e.created_at_epoch_secs
            })
        })
        .collect();

    Ok(json!({
        "count": safe_events.len(),
        "events": safe_events
    }))
}

pub(crate) fn propose_diagram_to_iac(
    deps: GovernanceProposalDeps<'_>,
    args: ProposeDiagramToIacArgs,
) -> Result<Value, ToolExecError> {
    if args.source_kind != CompareSourceKindArg::Terraform {
        return Err(ToolExecError::invalid_input(
            "UNSUPPORTED_FORMAT",
            format!(
                "p2a_propose_diagram_to_iac supports only 'terraform' source_kind (got '{}')",
                args.source_kind.as_str()
            ),
        ));
    }
    let norm_kind = args.source_kind.as_str();
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let source_rel = match args
        .source_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let rel = deps.policy_guard.check_export_path(raw)?;
            if let Err(err) = deps
                .governance_drift
                .read_workspace_iac_file(&rel, MAX_IAC_FILE_BYTES)
            {
                if !matches!(
                    &err,
                    ApplicationError::Port(pe) if pe.category == PortErrorCategory::NotFound
                ) {
                    return Err(ToolExecError::from_app_err(err));
                }
            }
            rel
        }
        None => deps.policy_guard.check_export_path("main.tf")?,
    };
    let (doc_id, comparison) = compare_document_with_iac(CompareWithIacInput {
        queries: &deps.queries,
        governance_drift: &deps.governance_drift,
        document_id: &args.document_id,
        source_kind: norm_kind,
        source_id: Some(source_rel.clone()),
        content: &args.content,
        guardrail_policy: None,
    })?;

    let now = unix_now_secs();
    let mut proposal_id: Option<String> = None;
    let mut expires_at: Option<u64> = None;
    let mut status = "preview_ready";
    if !comparison.diagram_to_iac_proposal.operations.is_empty() {
        let nonce = deps.nonce_source.random_nonce_hex()?;
        let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
        let pid = make_hash(
            "prop_drift",
            &[&doc_id, &source_rel, &now.to_string(), &nonce],
        );
        let record = deps
            .proposals
            .create_signed_diagram_to_iac_proposal(CreateSignedDiagramToIacProposalRequest {
                proposal_id: pid.clone(),
                document_id: &doc_id,
                document_revision: doc.document_revision,
                topology_fingerprint: &fp,
                actor: deps.actor,
                source_rel_path: &source_rel,
                source_kind: norm_kind,
                source_fingerprint: &comparison.drift.source_fingerprint,
                proposed_hcl_preview: &comparison.diagram_to_iac_proposal.proposed_hcl_preview,
                now_epoch_secs: now,
                ttl_secs: 900,
            })
            .map_err(ToolExecError::from_app_err)?;
        proposal_id = Some(pid);
        expires_at = record.expires_at_epoch_secs;
        status = "pending_approval";
    }
    deps.policy_guard.audit(
        deps.actor,
        Some(&doc_id),
        "mcp_propose_diagram_to_iac",
        status,
        json!({
            "proposal_id": proposal_id,
            "source_rel_path": source_rel,
            "operations": comparison.diagram_to_iac_proposal.operations.len()
        }),
        now,
    )?;
    let review_handoff = proposal_id
        .as_deref()
        .map(|pid| deps.policy_guard.build_review_handoff(Some(&doc_id), pid));
    Ok(json!({
        "status": status,
        "document_id": doc_id,
        "requires_approval": true,
        "proposal_id": proposal_id,
        "kind": proposal_id.as_ref().map(|_| DRIFT_SYNC_PROPOSAL_RUN_KIND),
        "state_revision": proposal_id.as_ref().map(|_| 0u64),
        "expires_at_epoch_secs": expires_at,
        "proposal": comparison.diagram_to_iac_proposal,
        "review_handoff": review_handoff
    }))
}

pub(crate) fn propose_iac_to_diagram(
    deps: GovernanceProposalDeps<'_>,
    args: ProposeIacToDiagramArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let (doc_id, comparison) = compare_document_with_iac(CompareWithIacInput {
        queries: &deps.queries,
        governance_drift: &deps.governance_drift,
        document_id: &args.document_id,
        source_kind: args.source_kind.as_str(),
        source_id: args.source_id,
        content: &args.content,
        guardrail_policy: None,
    })?;

    let now = unix_now_secs();
    let mut proposal_id: Option<String> = None;
    let mut expires_at: Option<u64> = None;
    let mut status = "preview_ready";
    if !comparison
        .source_to_diagram_proposal
        .topology_patch
        .operations
        .is_empty()
    {
        if let Ok(PatchApplyOutcome::Applied { document, .. }) =
            apply_topology_patch(&doc, &comparison.source_to_diagram_proposal.topology_patch)
        {
            if !deps
                .queries
                .validate_document(&document, Default::default())
                .has_errors()
            {
                let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
                let persist_deps = ProposalPersistenceDeps {
                    proposals: deps.proposals,
                    nonce_source: deps.nonce_source,
                    actor: deps.actor,
                };
                let (pid, exp) = persist_typed_proposal_record(
                    &persist_deps,
                    TypedProposalRecordInput {
                        subtype: ProposalSubtype::TopologyPatch,
                        is_pre_document_draft: false,
                        base_doc_id: &doc_id,
                        base_rev: doc.document_revision,
                        base_fp: &fp,
                        candidate: *document,
                        diff_val: json!({
                            "source_kind": args.source_kind.as_str(),
                            "stale_candidates": comparison.source_to_diagram_proposal.stale_candidates_preserved
                        }),
                        summary: "IaC -> Diagram topology patch proposal",
                        now,
                    },
                )?;
                proposal_id = Some(pid);
                expires_at = exp;
                status = "pending_approval";
            }
        }
    }
    let review_handoff = proposal_id
        .as_deref()
        .map(|pid| deps.policy_guard.build_review_handoff(Some(&doc_id), pid));
    Ok(json!({
        "status": status,
        "document_id": doc_id,
        "requires_approval": true,
        "proposal_id": proposal_id,
        "proposal_subtype": proposal_id.as_ref().map(|_| "topology_patch"),
        "state_revision": proposal_id.as_ref().map(|_| 0u64),
        "expires_at_epoch_secs": expires_at,
        "proposal": comparison.source_to_diagram_proposal,
        "review_handoff": review_handoff
    }))
}
