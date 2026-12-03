//! JSON-RPC 2.0 MCP session state machine, bounded response serialization,
//! one-time approval tokens, and `p2a-application` tool dispatch (`AGENTS.md` §10 & §16.0).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ai::{extract_and_parse_wire_patch, summarize_topology_patch, TopologyDiffSummary};
use p2a_application::{
    ExportArchitectureRequest, ExportArchitectureService, ExportFormat, NoIconAssets,
    WorkspaceDocumentService,
};
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::{
    ApprovalActor, ApprovalToken, AuditEventRecord, AuditLogPort, PolicyPort, ProposedAction,
};
use p2a_schema::{
    apply_topology_patch, canonicalize_document, fingerprint_topology, ArchitectureDocument,
    PatchApplyOutcome,
};
use p2a_security::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::tools::{
    registered_tools, CommitProposalArgs, ExportArchitectureArgs, GetTopologyArgs,
    ListDocumentsArgs, ListVersionsArgs, ProposeTopologyPatchArgs, RequestRestoreVersionArgs,
    SearchCatalogArgs, ValidateArchitectureArgs,
};

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub use crate::tools::MCP_TOOL_SCHEMA_VERSION;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone)]
struct PendingProposal {
    document_id: String,
    base_revision: u64,
    base_topology_fingerprint: String,
    proposed_doc: ArchitectureDocument,
    diff: TopologyDiffSummary,
    token: ApprovalToken,
}

#[derive(Debug, Clone)]
struct PendingRestore {
    document_id: String,
    version_id: String,
    expected_revision: u64,
    token: ApprovalToken,
}

/// Stateful per-stdio MCP session maintaining client identity and one-time approval tokens.
pub struct McpSession {
    wiring: Arc<RuntimeWiring>,
    client_name: String,
    shutdown_requested: bool,
    cancelled_request_ids: BTreeSet<String>,
    pending_proposals: BTreeMap<String, PendingProposal>,
    pending_restores: BTreeMap<String, PendingRestore>,
    consumed_token_ids: BTreeSet<String>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession")
            .field("client_name", &self.client_name)
            .field("pending_proposals", &self.pending_proposals.len())
            .finish()
    }
}

impl McpSession {
    pub fn new(wiring: Arc<RuntimeWiring>) -> Self {
        Self {
            wiring,
            client_name: "unknown".to_string(),
            shutdown_requested: false,
            cancelled_request_ids: BTreeSet::new(),
            pending_proposals: BTreeMap::new(),
            pending_restores: BTreeMap::new(),
            consumed_token_ids: BTreeSet::new(),
        }
    }

    /// True once a JSON-RPC `shutdown` request has been acknowledged.
    pub fn is_shutdown(&self) -> bool {
        self.shutdown_requested
    }

    pub fn actor(&self) -> ApprovalActor {
        ApprovalActor::McpAgent {
            client: self.client_name.clone(),
        }
    }

    /// Processes a single JSON-RPC 2.0 line. Returns `None` for notifications that expect no reply.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                return Some(json_rpc_error(
                    Value::Null,
                    -32700,
                    &format!("Parse error: {err}"),
                ));
            }
        };

        let id = parsed.get("id").cloned();
        let method = parsed
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no JSON-RPC response.
        if method == "notifications/cancelled" {
            if let Some(req_id_val) = params.get("requestId") {
                self.cancelled_request_ids.insert(req_id_val.to_string());
            }
            return None;
        }
        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let req_id = id.unwrap_or(Value::Null);
        if self.shutdown_requested && method != "shutdown" {
            return Some(json_rpc_error(
                req_id,
                -32000,
                "MCP session has already shut down",
            ));
        }

        let result = match method {
            "initialize" => self.handle_initialize(&params),
            "ping" => Ok(json!({ "status": "ok" })),
            "shutdown" => {
                self.shutdown_requested = true;
                self.pending_proposals.clear();
                self.pending_restores.clear();
                Ok(json!({ "status": "shutdown" }))
            }
            "tools/list" => Ok(json!({
                "tools": registered_tools(),
                "x-p2a-schema-version": MCP_TOOL_SCHEMA_VERSION
            })),
            "tools/call" => self.handle_tool_call(&params),
            "resources/list" => self.handle_resources_list(),
            "resources/read" => self.handle_resources_read(&params),
            other => {
                return Some(json_rpc_error(
                    req_id,
                    -32601,
                    &format!("Method not found: '{other}'"),
                ));
            }
        };

        match result {
            Ok(val) => {
                let serialized = json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": val
                })
                .to_string();
                if serialized.len() > MAX_RESPONSE_BYTES {
                    Some(json_rpc_error(
                        req_id,
                        -32000,
                        "MCP response exceeded bounded byte limit",
                    ))
                } else {
                    Some(serialized)
                }
            }
            Err((code, msg)) => {
                let redactor = Redactor::new();
                let (safe_msg, _) = redactor.redact_text(&msg);
                Some(json_rpc_error(req_id, code, &safe_msg))
            }
        }
    }

    fn handle_initialize(&mut self, params: &Value) -> Result<Value, (i32, String)> {
        if let Some(client_ver) = params.get("protocolVersion").and_then(Value::as_str) {
            // Negotiate protocol version: reject empty/oversized or non-ASCII protocol strings.
            if client_ver.is_empty()
                || client_ver.len() > 32
                || !client_ver
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
            {
                return Err((
                    -32602,
                    "invalid MCP protocolVersion format during initialize negotiation".to_string(),
                ));
            }
        }
        if let Some(name) = params
            .get("clientInfo")
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
        {
            let sanitized: String = name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .take(48)
                .collect();
            if !sanitized.is_empty() {
                self.client_name = sanitized;
            }
        }
        Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "serverInfo": {
                "name": "prompt2aws-mcp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false }
            }
        }))
    }

    fn handle_resources_list(&self) -> Result<Value, (i32, String)> {
        let ws = self.ws_service();
        let docs = ws.list_documents().map_err(|e| (-32000, e.to_string()))?;
        let mut resources = vec![json!({
            "uri": "p2a://catalog/summary",
            "name": "AWS Catalog Summary",
            "mimeType": "application/json"
        })];
        for d in docs {
            resources.push(json!({
                "uri": format!("p2a://documents/{}/topology", d.id),
                "name": format!("{} (topology)", d.title),
                "mimeType": "application/json"
            }));
            resources.push(json!({
                "uri": format!("p2a://documents/{}/validation", d.id),
                "name": format!("{} (validation)", d.title),
                "mimeType": "application/json"
            }));
        }
        Ok(json!({ "resources": resources }))
    }

    fn handle_resources_read(&self, params: &Value) -> Result<Value, (i32, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;

        if uri == "p2a://catalog/summary" {
            let c = self.wiring.catalog.catalog();
            let text = json!({
                "asset_mode": self.wiring.catalog.asset_mode().as_str(),
                "content_hash": c.content_hash,
                "counts": c.counts,
                "curated_services": self.wiring.catalog.rules().services.len()
            })
            .to_string();
            return Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }));
        }

        if let Some(rest) = uri.strip_prefix("p2a://documents/") {
            if let Some(doc_id) = rest.strip_suffix("/topology") {
                let payload = self.tool_get_topology(GetTopologyArgs {
                    document_id: doc_id.to_string(),
                    page_id: None,
                })?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
            if let Some(doc_id) = rest.strip_suffix("/validation") {
                let payload = self.tool_validate_architecture(ValidateArchitectureArgs {
                    document_id: doc_id.to_string(),
                    strict_aws: false,
                })?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
        }

        Err((-32004, format!("unknown resource URI '{uri}'")))
    }

    fn handle_tool_call(&mut self, params: &Value) -> Result<Value, (i32, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing tool 'name'".to_string()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let payload = match name {
            "p2a_list_documents" => {
                let parsed: ListDocumentsArgs = parse_args(args)?;
                self.tool_list_documents(parsed)?
            }
            "p2a_get_topology" => {
                let parsed: GetTopologyArgs = parse_args(args)?;
                self.tool_get_topology(parsed)?
            }
            "p2a_search_catalog" => {
                let parsed: SearchCatalogArgs = parse_args(args)?;
                self.tool_search_catalog(parsed)
            }
            "p2a_validate_architecture" => {
                let parsed: ValidateArchitectureArgs = parse_args(args)?;
                self.tool_validate_architecture(parsed)?
            }
            "p2a_propose_topology_patch" => {
                let parsed: ProposeTopologyPatchArgs = parse_args(args)?;
                self.tool_propose_topology_patch(parsed)?
            }
            "p2a_commit_proposal" => {
                let parsed: CommitProposalArgs = parse_args(args)?;
                self.tool_commit_proposal(parsed)?
            }
            "p2a_export_architecture" => {
                let parsed: ExportArchitectureArgs = parse_args(args)?;
                self.tool_export_architecture(parsed)?
            }
            "p2a_list_versions" => {
                let parsed: ListVersionsArgs = parse_args(args)?;
                self.tool_list_versions(parsed)?
            }
            "p2a_request_restore_version" => {
                let parsed: RequestRestoreVersionArgs = parse_args(args)?;
                self.tool_request_restore_version(parsed)?
            }
            unknown => return Err((-32601, format!("unknown MCP tool '{unknown}'"))),
        };

        Ok(json!({
            "content": [
                {
                    "type": "text",
                    "text": payload.to_string()
                }
            ],
            "structuredContent": payload
        }))
    }

    fn ws_service(&self) -> WorkspaceDocumentService<'_> {
        WorkspaceDocumentService::new(
            self.wiring.repo.as_ref(),
            self.wiring.repo.as_ref(),
            self.wiring.repo.as_ref(),
            &self.wiring.policy,
        )
    }

    fn tool_list_documents(&self, args: ListDocumentsArgs) -> Result<Value, (i32, String)> {
        let docs = self
            .ws_service()
            .list_documents()
            .map_err(|e| (-32000, e.to_string()))?;
        let total = docs.len();
        let offset = args.offset.unwrap_or(0).min(total);
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let page: Vec<_> = docs.into_iter().skip(offset).take(limit).collect();
        Ok(json!({
            "documents": page,
            "pagination": { "total": total, "offset": offset, "limit": limit }
        }))
    }

    fn tool_get_topology(&self, args: GetTopologyArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let page = match args.page_id.as_deref() {
            Some(pid) => doc.pages.iter().find(|p| p.id == pid),
            None => doc.pages.first(),
        }
        .ok_or_else(|| (-32004, "target page not found".to_string()))?;
        let topo_fp = fingerprint_topology(&doc).map_err(|e| (-32000, e.to_string()))?;

        // Strictly omit layout_overrides and raw projections.drawio XML!
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "page_id": page.id,
            "topology_fingerprint": topo_fp,
            "topology": page.topology
        }))
    }

    fn tool_search_catalog(&self, args: SearchCatalogArgs) -> Value {
        let limit = args.limit.unwrap_or(15).clamp(1, 50);
        let hits = self.wiring.catalog.search(&args.query, limit);
        json!({ "results": hits })
    }

    fn tool_validate_architecture(
        &self,
        args: ValidateArchitectureArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let validator = ArchitectureValidator::new(&self.wiring.catalog);
        let report = validator.validate(
            &doc,
            ValidatorOptions {
                strict_aws: args.strict_aws,
                ..Default::default()
            },
        );
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "has_errors": report.has_errors(),
            "issues": report.issues
        }))
    }

    fn tool_propose_topology_patch(
        &mut self,
        args: ProposeTopologyPatchArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;

        // 1. Strict wire firewall rejects coordinates, waypoints, or Draw.io XML.
        let patch =
            extract_and_parse_wire_patch(&args.patch_json).map_err(|e| (-32602, e.to_string()))?;

        let page = doc
            .pages
            .iter()
            .find(|p| p.id == patch.target_page_id)
            .ok_or_else(|| (-32004, format!("page '{}' not found", patch.target_page_id)))?;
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
            Err(err) => return Err((-32602, err.to_string())),
        };

        // 3. Domain + AWS scope validation
        let validator = ArchitectureValidator::new(&self.wiring.catalog);
        let validation = validator.validate(&candidate, ValidatorOptions::default());
        if validation.has_errors() {
            return Ok(json!({
                "status": "validation_failed",
                "committed": false,
                "issues": validation.issues
            }));
        }

        let now = unix_now_secs();
        let topo_fp = fingerprint_topology(&doc).map_err(|e| (-32000, e.to_string()))?;
        let proposal_id = make_hash(
            "mcp_prop",
            &[&doc.meta.id, &topo_fp, &now.to_string(), &patch.summary],
        );
        let nonce = make_hash("nonce", &[&proposal_id, &self.actor().audit_label()]);
        let token_id = make_hash("tok", &[&proposal_id, &nonce]);

        let mut token = ApprovalToken {
            token_id: token_id.clone(),
            proposal_id: proposal_id.clone(),
            action: "commit_ai_proposal".to_string(),
            actor: self.actor(),
            document_id: doc.meta.id.clone(),
            expected_revision: doc.document_revision,
            topology_fingerprint: topo_fp.clone(),
            expires_at_epoch_secs: now.saturating_add(900),
            nonce,
            signature: None,
        };
        self.wiring.token_guard.sign(&mut token);

        self.pending_proposals.insert(
            proposal_id.clone(),
            PendingProposal {
                document_id: doc.meta.id.clone(),
                base_revision: doc.document_revision,
                base_topology_fingerprint: topo_fp,
                proposed_doc: candidate,
                diff: diff.clone(),
                token: token.clone(),
            },
        );

        self.audit(
            Some(&doc.meta.id),
            "mcp_propose_topology_patch",
            "preview_ready",
            json!({
                "proposal_id": proposal_id,
                "has_destructive_deletes": diff.has_destructive_deletes
            }),
            now,
        );

        Ok(json!({
            "status": "requires_approval",
            "committed": false,
            "proposal_id": proposal_id,
            "approval_token": token,
            "diff": diff,
            "validation_warnings": validation.warnings().count()
        }))
    }

    fn tool_commit_proposal(&mut self, args: CommitProposalArgs) -> Result<Value, (i32, String)> {
        let Some(pending) = self.pending_proposals.get(&args.proposal_id).cloned() else {
            return Err((
                -32004,
                format!(
                    "proposal '{}' not found or already consumed",
                    args.proposal_id
                ),
            ));
        };
        if pending.document_id != args.document_id {
            return Err((
                -32602,
                "proposal does not belong to the specified document_id".to_string(),
            ));
        }

        let decision = self.wiring.policy.evaluate_approval(
            &self.actor(),
            &ProposedAction::CommitAiProposal {
                has_destructive_deletes: pending.diff.has_destructive_deletes,
                affected_elements: pending.diff.affected_elements,
                summary: pending.diff.patch_summary.clone(),
            },
        );
        if decision.is_denied() {
            return Err((
                -32003,
                "policy denied commit for this MCP actor".to_string(),
            ));
        }

        let Some(provided_token_id) = args.approval_token_id.as_deref() else {
            return Ok(json!({
                "status": "requires_approval",
                "committed": false,
                "proposal_id": args.proposal_id,
                "approval_token": pending.token,
                "diff": pending.diff
            }));
        };

        if self.consumed_token_ids.contains(provided_token_id) {
            return Err((
                -32003,
                "approval token has already been used (replay rejected)".to_string(),
            ));
        }
        if provided_token_id != pending.token.token_id {
            return Err((
                -32003,
                "approval_token_id does not match the bound proposal token".to_string(),
            ));
        }

        let now = unix_now_secs();
        let live_doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, "document not found".to_string()))?;
        let live_fp = fingerprint_topology(&live_doc).map_err(|e| (-32000, e.to_string()))?;

        self.wiring
            .token_guard
            .verify_and_consume(
                &pending.token,
                &args.proposal_id,
                "commit_ai_proposal",
                &self.actor(),
                &args.document_id,
                args.expected_document_revision,
                &live_fp,
                now,
            )
            .map_err(|reason| (-32003, reason))?;

        if live_doc.document_revision != pending.base_revision
            || live_fp != pending.base_topology_fingerprint
        {
            return Err((
                -32009,
                "Edit Gate conflict: document changed since proposal".to_string(),
            ));
        }

        // Consume one-time token BEFORE writing so replay is impossible.
        self.consumed_token_ids
            .insert(provided_token_id.to_string());
        self.pending_proposals.remove(&args.proposal_id);

        let mut next = pending.proposed_doc;
        next.document_revision = live_doc.document_revision.saturating_add(1);
        let next = canonicalize_document(&next);
        let (summary, version) = self
            .ws_service()
            .save_document(
                Some(live_doc.document_revision),
                &next,
                &self.actor(),
                &pending.diff.patch_summary,
                now,
            )
            .map_err(|e| (-32000, e.to_string()))?;

        Ok(json!({
            "status": "committed",
            "committed": true,
            "document": summary,
            "version": version,
            "actor": self.actor().audit_label()
        }))
    }

    fn tool_export_architecture(
        &self,
        args: ExportArchitectureArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;

        let format = match args.format.trim().to_ascii_lowercase().as_str() {
            "svg" => ExportFormat::Svg,
            "png" => ExportFormat::Png,
            "drawio" => ExportFormat::Drawio,
            "mermaid" => ExportFormat::Mermaid,
            other => return Err((-32602, format!("unsupported export format '{other}'"))),
        };

        let exporter = ExportArchitectureService::new(&self.wiring.catalog);
        let res = exporter
            .export(
                &doc,
                &ExportArchitectureRequest {
                    format,
                    page_id: args.page_id,
                    ..Default::default()
                },
                &NoIconAssets,
            )
            .map_err(|e| (-32000, e.to_string()))?;

        // Strictly confine output inside workspace allowlist and write atomically.
        let written_path = self
            .wiring
            .workspace_fs
            .write_bytes_atomic(Path::new(&args.out_relative_path), &res.output.bytes)
            .map_err(|e| (-32003, e.to_string()))?;

        self.audit(
            Some(&doc.meta.id),
            "mcp_export_architecture",
            "succeeded",
            json!({
                "format": res.output.format,
                "out_relative_path": args.out_relative_path,
                "byte_len": res.output.bytes.len()
            }),
            unix_now_secs(),
        );

        Ok(json!({
            "status": "exported",
            "format": res.output.format,
            "byte_len": res.output.bytes.len(),
            "output_path": written_path.to_string_lossy(),
            "provenance": res.output.provenance
        }))
    }

    fn tool_list_versions(&self, args: ListVersionsArgs) -> Result<Value, (i32, String)> {
        let versions = self
            .ws_service()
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

    fn tool_request_restore_version(
        &mut self,
        args: RequestRestoreVersionArgs,
    ) -> Result<Value, (i32, String)> {
        let now = unix_now_secs();
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, "document not found".to_string()))?;
        let topo_fp = fingerprint_topology(&doc).map_err(|e| (-32000, e.to_string()))?;

        if let Some(provided) = args.approval_token_id.as_deref() {
            if self.consumed_token_ids.contains(provided) {
                return Err((
                    -32003,
                    "restore approval token already consumed".to_string(),
                ));
            }
            let Some(pending) = self.pending_restores.remove(provided) else {
                return Err((-32003, "unknown restore approval token".to_string()));
            };
            self.wiring
                .token_guard
                .verify_and_consume(
                    &pending.token,
                    &pending.version_id,
                    "restore_version",
                    &self.actor(),
                    &args.document_id,
                    args.expected_document_revision,
                    &topo_fp,
                    now,
                )
                .map_err(|reason| (-32003, reason))?;
            self.consumed_token_ids.insert(provided.to_string());

            let restored = self
                .ws_service()
                .restore_version(
                    &pending.document_id,
                    &pending.version_id,
                    pending.expected_revision,
                    &self.actor(),
                    true,
                    now,
                )
                .map_err(|e| (-32000, e.to_string()))?;
            return Ok(json!({
                "status": "restored",
                "version": restored.version,
                "actor": self.actor().audit_label()
            }));
        }

        let nonce = make_hash(
            "rnonce",
            &[&args.document_id, &args.version_id, &now.to_string()],
        );
        let token_id = make_hash("rtok", &[&args.version_id, &nonce]);
        let mut token = ApprovalToken {
            token_id: token_id.clone(),
            proposal_id: args.version_id.clone(),
            action: "restore_version".to_string(),
            actor: self.actor(),
            document_id: args.document_id.clone(),
            expected_revision: args.expected_document_revision,
            topology_fingerprint: topo_fp,
            expires_at_epoch_secs: now.saturating_add(900),
            nonce,
            signature: None,
        };
        self.wiring.token_guard.sign(&mut token);
        self.pending_restores.insert(
            token_id,
            PendingRestore {
                document_id: args.document_id.clone(),
                version_id: args.version_id.clone(),
                expected_revision: args.expected_document_revision,
                token: token.clone(),
            },
        );
        self.audit(
            Some(&args.document_id),
            "mcp_request_restore_version",
            "requires_approval",
            json!({ "target_version_id": args.version_id }),
            now,
        );

        Ok(json!({
            "status": "requires_approval",
            "reason": "restoring a historical version replaces current topology and requires human approval",
            "approval_token": token
        }))
    }

    fn audit(&self, doc_id: Option<&str>, action: &str, status: &str, details: Value, now: u64) {
        let id = make_hash("mcpevt", &[doc_id.unwrap_or("-"), action, &now.to_string()]);
        let _ = self.wiring.repo.record_event(&AuditEventRecord {
            event_id: id,
            document_id: doc_id.map(str::to_string),
            actor: self.actor().audit_label(),
            action: action.to_string(),
            status: status.to_string(),
            details_redacted: details,
            created_at_epoch_secs: now,
        });
    }
}

fn parse_args<T: serde::de::DeserializeOwned>(val: Value) -> Result<T, (i32, String)> {
    serde_json::from_value(val).map_err(|e| (-32602, format!("invalid tool arguments: {e}")))
}

fn json_rpc_error(id: Value, code: i32, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
    .to_string()
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn make_hash(prefix: &str, parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let digest = hex::encode(h.finalize());
    let short: String = digest.chars().take(16).collect();
    format!("{prefix}_{short}")
}
