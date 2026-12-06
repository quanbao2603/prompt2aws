//! Read-only cloud/MiniStack/mock discovery preview MCP tool (`requires_approval: true`).

use p2a_application::app_services::{
    canonicalize_discovery_target, validate_loopback_http_endpoint,
};
use p2a_ports::cloud::is_valid_aws_profile_name;
use p2a_ports::{CancellationCheck, CloudDiscoveryTargetRequest, DiscoveryRequest};
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{map_app_err_to_rpc, unix_now_secs};
use crate::protocol::McpSession;
use crate::tools::DiscoverPreviewArgs;

impl McpSession {
    pub(crate) fn tool_discover_preview(
        &mut self,
        args: DiscoverPreviewArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        let target = canonicalize_discovery_target(args.target.as_deref())
            .map_err(map_app_err_to_rpc)?
            .to_string();
        if let Some(ref p) = args.profile {
            if !is_valid_aws_profile_name(p) {
                return Err((
                    -32602,
                    "INVALID_PROFILE: expected [A-Za-z0-9_.-]{1,64} without '..'".to_string(),
                ));
            }
        }
        let ministack_endpoint = args
            .ministack_endpoint
            .as_deref()
            .map(validate_loopback_http_endpoint)
            .transpose()
            .map_err(map_app_err_to_rpc)?;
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
                .services
                .workspace()
                .open_document(mid)
                .map_err(|e| (-32000, e.to_string()))?,
            None => None,
        };
        let target_req = CloudDiscoveryTargetRequest {
            target: target.clone(),
            region: region.clone(),
            profile: args.profile,
            ministack_endpoint,
        };
        let rt_handle = self.resolve_runtime_handle()?;
        let preview = rt_handle
            .block_on(self.services.discover_cloud_preview(
                &target_req,
                DiscoveryRequest {
                    region,
                    requested_services: args.requested_services.unwrap_or_default(),
                    ..Default::default()
                },
                existing.as_ref(),
                &doc_id,
                cancel,
            ))
            .map_err(map_app_err_to_rpc)?;

        self.audit(
            Some(&doc_id),
            "mcp_discover_preview",
            "requires_approval",
            json!({
                "target": target,
                "scan_id": preview.provenance.scan_id,
                "unknown_count": preview.unknown_resource_ids.len()
            }),
            unix_now_secs(),
        )?;
        Ok(json!({
            "requires_approval": preview.requires_approval,
            "scan_id": preview.provenance.scan_id,
            "provenance": preview.provenance,
            "partial_failures": preview.partial_failures,
            "truncated_at_limit": preview.provenance.truncated_at_limit,
            "unknown_resource_ids": preview.unknown_resource_ids,
            "merge_summary": preview.merge_summary,
            "document_id": preview.proposed_document.meta.id,
            "containers": preview.proposed_document.pages.first().map_or(0, |p| p.topology.containers.len()),
            "nodes": preview.proposed_document.pages.first().map_or(0, |p| p.topology.nodes.len()),
            "edges": preview.proposed_document.pages.first().map_or(0, |p| p.topology.edges.len())
        }))
    }
}
