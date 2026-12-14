//! Read-only cloud/MiniStack/mock discovery preview MCP tool (`requires_approval: true`).

use p2a_application::app_services::{
    canonicalize_discovery_target, validate_loopback_http_endpoint,
};
use p2a_application::ProposalSubtype;
use p2a_ports::cloud::is_valid_aws_profile_name;
use p2a_ports::{CancellationCheck, CloudDiscoveryTargetRequest, DiscoveryRequest};
use p2a_schema::fingerprint_topology;
use serde_json::{json, Value};

use crate::protocol::budget::whitelist_provenance;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::DiscoverPreviewArgs;

impl McpExecutionContext {
    pub(crate) async fn tool_discover_preview_async(
        &self,
        args: DiscoverPreviewArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, ToolExecError> {
        let target = canonicalize_discovery_target(args.target.map(|t| t.as_str()))
            .map_err(ToolExecError::from_app_err)?
            .to_string();
        if let Some(ref p) = args.profile {
            if !is_valid_aws_profile_name(p) {
                return Err(ToolExecError::invalid_input(
                    "INVALID_PROFILE",
                    "INVALID_PROFILE: expected [A-Za-z0-9_.-]{1,64} without '..'",
                ));
            }
        }
        let ministack_endpoint = args
            .ministack_endpoint
            .as_deref()
            .map(validate_loopback_http_endpoint)
            .transpose()
            .map_err(ToolExecError::from_app_err)?;
        let region = args
            .region
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| "us-east-1".to_string());
        let doc_id = args
            .document_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("mcp_discovered_{}", region.replace('-', "_")));

        let existing = match args.merge_into_document_id.as_deref() {
            Some(mid) => self
                .shared
                .services
                .workspace()
                .open_document(mid)
                .map_err(ToolExecError::from_app_err)?,
            None => None,
        };
        let target_req = CloudDiscoveryTargetRequest {
            target: target.clone(),
            region: region.clone(),
            profile: args.profile,
            ministack_endpoint,
        };
        let preview = self
            .shared
            .services
            .discover_cloud_preview(
                &target_req,
                DiscoveryRequest {
                    region,
                    requested_services: args.requested_services.unwrap_or_default(),
                    ..Default::default()
                },
                existing.as_ref(),
                &doc_id,
                cancel,
            )
            .await
            .map_err(ToolExecError::from_app_err)?;

        let now = unix_now_secs();
        let validation = self
            .shared
            .services
            .validator
            .validate_document_default(&preview.proposed_document);
        let (proposal_id, expires_at, persisted_status) = if !validation.has_errors() {
            let (is_pre_doc, base_doc_id, base_rev, base_fp) = match existing.as_ref() {
                Some(ex) => (
                    false,
                    ex.meta.id.clone(),
                    ex.document_revision,
                    fingerprint_topology(ex).unwrap_or_else(|_| "empty_topo".to_string()),
                ),
                None => (
                    true,
                    preview.proposed_document.meta.id.clone(),
                    0,
                    fingerprint_topology(&preview.proposed_document)
                        .unwrap_or_else(|_| "empty_topo".to_string()),
                ),
            };
            let (pid, exp) = self.persist_typed_proposal_record(
                ProposalSubtype::DiscoveryPreview,
                is_pre_doc,
                &base_doc_id,
                base_rev,
                &base_fp,
                preview.proposed_document.clone(),
                json!({
                    "target": target,
                    "scan_id": preview.provenance.scan_id,
                    "merge_summary": preview.merge_summary
                }),
                &format!("Cloud discovery preview ({target})"),
                now,
            )?;
            (Some(pid), exp, "pending_approval")
        } else {
            (None, None, "validation_failed")
        };

        self.audit(
            Some(&doc_id),
            "mcp_discover_preview",
            persisted_status,
            json!({
                "target": target,
                "scan_id": preview.provenance.scan_id,
                "proposal_id": proposal_id,
                "unknown_count": preview.unknown_resource_ids.len()
            }),
            now,
        )?;
        let review_handoff = proposal_id
            .as_deref()
            .map(|pid| self.build_review_handoff(Some(&preview.proposed_document.meta.id), pid));
        Ok(json!({
            "status": persisted_status,
            "committed": false,
            "requires_approval": preview.requires_approval,
            "proposal_id": proposal_id,
            "proposal_subtype": proposal_id.as_ref().map(|_| "discovery_preview"),
            "state_revision": proposal_id.as_ref().map(|_| 0u64),
            "expires_at_epoch_secs": expires_at,
            "scan_id": preview.provenance.scan_id,
            "provenance": whitelist_provenance(json!(preview.provenance)),
            "partial_failures": preview.partial_failures,
            "truncated_at_limit": preview.provenance.truncated_at_limit,
            "unknown_resource_ids": preview.unknown_resource_ids,
            "merge_summary": preview.merge_summary,
            "document_id": preview.proposed_document.meta.id,
            "containers": preview.proposed_document.pages.first().map_or(0, |p| p.topology.containers.len()),
            "nodes": preview.proposed_document.pages.first().map_or(0, |p| p.topology.nodes.len()),
            "edges": preview.proposed_document.pages.first().map_or(0, |p| p.topology.edges.len()),
            "review_handoff": review_handoff
        }))
    }
}
