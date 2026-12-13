//! Workspace IaC discovery, directional drift persistence, and whitelisted audit query (`MCP-5`).

use p2a_application::{
    ApplicationError, DriftCompareDirectionalRequest, DriftComparePathRequest, DriftSyncDirection,
    ProposalSubtype, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use p2a_ports::{PortErrorCategory, MAX_IAC_FILE_BYTES};
use p2a_schema::{apply_topology_patch, fingerprint_topology, PatchApplyOutcome};
use serde_json::{json, Value};

use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::rpc_framing::{
    generate_random_nonce, make_hash, unix_now_secs, ToolExecError,
};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    CompareWorkspaceDriftArgs, ListAuditEventsArgs, ListWorkspaceIacFilesArgs,
    ProposeDiagramToIacArgs, ProposeIacToDiagramArgs,
};

impl McpExecutionContext {
    pub(crate) fn tool_list_workspace_iac_files(
        &self,
        _args: ListWorkspaceIacFilesArgs,
    ) -> Result<Value, ToolExecError> {
        let entries = self
            .shared
            .services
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

    pub(crate) fn tool_compare_workspace_drift(
        &self,
        args: CompareWorkspaceDriftArgs,
    ) -> Result<Value, ToolExecError> {
        let direction = match args
            .direction
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None => None,
            Some("iac_to_diagram") => Some(DriftSyncDirection::IacToDiagram),
            Some("diagram_to_iac") => Some(DriftSyncDirection::DiagramToIac),
            Some(other) => {
                return Err(ToolExecError::invalid_input(
                    "INVALID_DIRECTION",
                    format!("unknown drift direction '{other}'; expected iac_to_diagram or diagram_to_iac"),
                ));
            }
        };

        if direction == Some(DriftSyncDirection::DiagramToIac) {
            let write_target = args.target_rel_path.as_deref().unwrap_or(&args.rel_path);
            let _ = self.check_export_path(write_target)?;
        } else if direction.is_none() {
            if let Some(ref target_rel) = args.target_rel_path {
                let _ = self.check_export_path(target_rel)?;
            }
        }

        let now = unix_now_secs();
        let nonce = generate_random_nonce()?;
        let outcome = self
            .shared
            .services
            .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
                base: DriftComparePathRequest {
                    document_id: args.document_id,
                    rel_path: args.rel_path,
                    source_kind: args.source_kind,
                    policy: args.policy,
                    actor: self.actor.clone(),
                    nonce,
                    now_epoch_secs: now,
                },
                direction,
                target_rel_path: args.target_rel_path,
            })
            .map_err(ToolExecError::from_app_err)?;

        let dir_label = direction.map_or("both", |d| d.as_str());
        self.audit(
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
            self.build_review_handoff(Some(&outcome.document_id), &outcome.proposal_id);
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

    pub(crate) fn tool_list_audit_events(
        &self,
        args: ListAuditEventsArgs,
    ) -> Result<Value, ToolExecError> {
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let events = self
            .shared
            .services
            .workspace()
            .list_audit_events(args.document_id.as_deref(), limit)
            .map_err(ToolExecError::from_app_err)?;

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

    pub(crate) fn tool_propose_diagram_to_iac(
        &self,
        args: ProposeDiagramToIacArgs,
    ) -> Result<Value, ToolExecError> {
        let norm_kind = args.source_kind.trim().to_ascii_lowercase();
        if !matches!(norm_kind.as_str(), "terraform" | "hcl" | "terraform_hcl") {
            return Err(ToolExecError::invalid_input(
                "UNSUPPORTED_FORMAT",
                format!(
                    "p2a_propose_diagram_to_iac supports only 'terraform' source_kind (got '{}')",
                    args.source_kind
                ),
            ));
        }
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let source_rel = match args
            .source_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let rel = self.check_export_path(raw)?;
                if let Err(err) = self
                    .shared
                    .services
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
            None => self.check_export_path("main.tf")?,
        };
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            Some(source_rel.clone()),
            &args.content,
            None,
        )?;

        let now = unix_now_secs();
        let mut proposal_id: Option<String> = None;
        let mut expires_at: Option<u64> = None;
        let mut status = "preview_ready";
        if !comparison.diagram_to_iac_proposal.operations.is_empty() {
            let nonce = generate_random_nonce()?;
            let fp = fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
            let pid = make_hash(
                "prop_drift",
                &[&doc_id, &source_rel, &now.to_string(), &nonce],
            );
            let record = self
                .shared
                .services
                .runtime_runs
                .create_signed_diagram_to_iac_proposal(
                    pid.clone(),
                    &doc_id,
                    doc.document_revision,
                    &fp,
                    &self.actor,
                    &source_rel,
                    &norm_kind,
                    &comparison.drift.source_fingerprint,
                    &comparison.diagram_to_iac_proposal.proposed_hcl_preview,
                    now,
                    900,
                )
                .map_err(ToolExecError::from_app_err)?;
            proposal_id = Some(pid);
            expires_at = record.expires_at_epoch_secs;
            status = "pending_approval";
        }
        self.audit(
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
            .map(|pid| self.build_review_handoff(Some(&doc_id), pid));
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

    pub(crate) fn tool_propose_iac_to_diagram(
        &self,
        args: ProposeIacToDiagramArgs,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let (doc_id, comparison) = self.compare_document_with_iac(
            &args.document_id,
            &args.source_kind,
            args.source_id,
            &args.content,
            None,
        )?;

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
                if !self
                    .shared
                    .services
                    .validator
                    .validate_document_default(&document)
                    .has_errors()
                {
                    let fp =
                        fingerprint_topology(&doc).unwrap_or_else(|_| "empty_topo".to_string());
                    let (pid, exp) = self.persist_typed_proposal_record(
                        ProposalSubtype::TopologyPatch,
                        false,
                        &doc_id,
                        doc.document_revision,
                        &fp,
                        *document,
                        json!({
                            "source_kind": args.source_kind,
                            "stale_candidates": comparison.source_to_diagram_proposal.stale_candidates_preserved
                        }),
                        "IaC -> Diagram topology patch proposal",
                        now,
                    )?;
                    proposal_id = Some(pid);
                    expires_at = exp;
                    status = "pending_approval";
                }
            }
        }
        let review_handoff = proposal_id
            .as_deref()
            .map(|pid| self.build_review_handoff(Some(&doc_id), pid));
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
}
