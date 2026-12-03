//! JSON-RPC 2.0 MCP session state machine, bounded response serialization,
//! one-time approval tokens, and `p2a-application` tool dispatch (`AGENTS.md` §10 & §16.0).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ai::{extract_and_parse_wire_patch, summarize_topology_patch, TopologyDiffSummary};
use p2a_application::{
    estimate_architecture_cost_offline, ArchitectureGovernanceService, CloudDiscoveryService,
    ExportArchitectureRequest, ExportArchitectureService, ExportFormat, LayoutService,
    NoIconAssets, RenderArchitectureRequest, WorkspaceDocumentService,
};
use p2a_drift::SourceOfTruthPolicy;
use p2a_iac::generate_terraform_bundle;
use p2a_infrastructure::{build_cloud_discovery_by_target, RuntimeWiring};
use p2a_ports::{
    ApprovalActor, ApprovalToken, AuditEventRecord, AuditLogPort, DiscoveryRequest, NeverCancelled,
    PolicyPort, ProposedAction, RuntimeRunRecord, RuntimeRunRepository,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    apply_topology_patch, canonicalize_document, fingerprint_topology, parse_yaml,
    ArchitectureDocument, ArchitecturePage, DocumentMeta, FlowDirection, PatchApplyOutcome,
    Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_security::Redactor;
use p2a_simulation::{simulate_architecture, SimulationConfig};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::tools::{
    registered_tools, CommitProposalArgs, CompareSourcesArgs, CreateDocumentArgs,
    DiscoverPreviewArgs, EstimatePricingArgs, EvaluateGuardrailsArgs, ExportArchitectureArgs,
    GenerateTerraformArgs, GetDriftReportArgs, GetTopologyArgs, ImportCloudFormationPreviewArgs,
    ImportIacPreviewArgs, ListDocumentsArgs, ListVersionsArgs, ProposeDiagramToIacArgs,
    ProposeIacToDiagramArgs, ProposeTopologyPatchArgs, RenderLayoutSummaryArgs,
    RequestRestoreVersionArgs, ReviewArchitectureArgs, RunSimulationArgs, SearchCatalogArgs,
    ValidateArchitectureArgs, ValidateIacArgs,
};

const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

pub const MCP_PROPOSAL_RUN_KIND: &str = "mcp_proposal";

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub use crate::tools::MCP_TOOL_SCHEMA_VERSION;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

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
            Ok(mut val) => {
                let redactor = Redactor::new();
                redact_mcp_response_strings(&redactor, &mut val);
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
            "p2a_create_document" => {
                let parsed: CreateDocumentArgs = parse_args(args)?;
                self.tool_create_document(parsed)?
            }
            "p2a_generate_terraform" => {
                let parsed: GenerateTerraformArgs = parse_args(args)?;
                self.tool_generate_terraform(parsed)?
            }
            "p2a_estimate_pricing" => {
                let parsed: EstimatePricingArgs = parse_args(args)?;
                self.tool_estimate_pricing(parsed)?
            }
            "p2a_run_simulation" => {
                let parsed: RunSimulationArgs = parse_args(args)?;
                self.tool_run_simulation(parsed)?
            }
            "p2a_discover_preview" => {
                let parsed: DiscoverPreviewArgs = parse_args(args)?;
                self.tool_discover_preview(parsed)?
            }
            "p2a_render_layout_summary" => {
                let parsed: RenderLayoutSummaryArgs = parse_args(args)?;
                self.tool_render_layout_summary(parsed)?
            }
            "p2a_review_architecture" => {
                let parsed: ReviewArchitectureArgs = parse_args(args)?;
                self.tool_review_architecture(parsed)?
            }
            "p2a_evaluate_guardrails" => {
                let parsed: EvaluateGuardrailsArgs = parse_args(args)?;
                self.tool_evaluate_guardrails(parsed)?
            }
            "p2a_validate_iac" => {
                let parsed: ValidateIacArgs = parse_args(args)?;
                self.tool_validate_iac(parsed)?
            }
            "p2a_import_iac_preview" => {
                let parsed: ImportIacPreviewArgs = parse_args(args)?;
                self.tool_import_iac_preview(parsed)?
            }
            "p2a_import_cloudformation_preview" => {
                let parsed: ImportCloudFormationPreviewArgs = parse_args(args)?;
                self.tool_import_cfn_preview(parsed)?
            }
            "p2a_compare_sources" => {
                let parsed: CompareSourcesArgs = parse_args(args)?;
                self.tool_compare_sources(parsed)?
            }
            "p2a_propose_diagram_to_iac" => {
                let parsed: ProposeDiagramToIacArgs = parse_args(args)?;
                self.tool_propose_diagram_to_iac(parsed)?
            }
            "p2a_propose_iac_to_diagram" => {
                let parsed: ProposeIacToDiagramArgs = parse_args(args)?;
                self.tool_propose_iac_to_diagram(parsed)?
            }
            "p2a_get_drift_report" => {
                let parsed: GetDriftReportArgs = parse_args(args)?;
                self.tool_get_drift_report(parsed)?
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

        let pending = PendingProposal {
            document_id: doc.meta.id.clone(),
            base_revision: doc.document_revision,
            base_topology_fingerprint: topo_fp.clone(),
            proposed_doc: candidate,
            diff: diff.clone(),
            token: token.clone(),
        };
        self.pending_proposals
            .insert(proposal_id.clone(), pending.clone());

        // Persist pending proposal in SQLite `runtime_runs` (TTL 15m) so it survives MCP restarts
        // and can be reviewed/approved directly in Web Canvas (`T3.2`).
        let _ = self.wiring.repo.purge_expired_runs(now);
        if let Ok(artifact) = serde_json::to_value(&pending) {
            let _ = self.wiring.repo.save_run(&RuntimeRunRecord {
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
            });
        }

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
        let now = unix_now_secs();
        let persisted_run = self
            .wiring
            .repo
            .get_run(&args.proposal_id)
            .map_err(|e| (-32000, e.to_string()))?;

        // Cross-restart replay & expiry guard via SQLite `runtime_runs`.
        if let Some(ref run) = persisted_run {
            if run.kind != MCP_PROPOSAL_RUN_KIND {
                return Err((-32004, format!("proposal '{}' not found", args.proposal_id)));
            }
            if run.status != "pending_approval" {
                return Err((
                    -32003,
                    format!(
                        "approval token already consumed or rejected (status='{}'; replay rejected)",
                        run.status
                    ),
                ));
            }
            if run.expires_at_epoch_secs.is_some_and(|exp| now > exp) {
                return Err((-32003, "proposal approval token has expired".to_string()));
            }
        }

        let (pending, from_same_process) =
            if let Some(p) = self.pending_proposals.get(&args.proposal_id).cloned() {
                (p, true)
            } else if let Some(ref run) = persisted_run {
                let restored: PendingProposal = serde_json::from_value(run.artifact.clone())
                    .map_err(|e| (-32000, format!("corrupt persisted proposal: {e}")))?;
                (restored, false)
            } else {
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

        let live_doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, "document not found".to_string()))?;
        let live_fp = fingerprint_topology(&live_doc).map_err(|e| (-32000, e.to_string()))?;

        if from_same_process {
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
        } else {
            pending
                .token
                .verify_binding(
                    &args.proposal_id,
                    "commit_ai_proposal",
                    &self.actor(),
                    &args.document_id,
                    args.expected_document_revision,
                    &live_fp,
                    now,
                )
                .map_err(|reason| (-32003, reason))?;
        }

        if live_doc.document_revision != pending.base_revision
            || live_fp != pending.base_topology_fingerprint
        {
            return Err((
                -32009,
                "Edit Gate conflict: document changed since proposal".to_string(),
            ));
        }

        // Consume one-time token in BOTH RAM and SQLite BEFORE writing so replay across restarts is impossible.
        self.consumed_token_ids
            .insert(provided_token_id.to_string());
        self.pending_proposals.remove(&args.proposal_id);
        if let Some(mut run) = persisted_run {
            run.status = "committed".to_string();
            let _ = self.wiring.repo.save_run(&run);
        }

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

    fn tool_create_document(&self, args: CreateDocumentArgs) -> Result<Value, (i32, String)> {
        let now = unix_now_secs();
        let sample = args.sample_id.as_deref().unwrap_or("blank").trim();
        let mut doc = match sample.to_ascii_lowercase().as_str() {
            "aws_workload_discovery" | "aws" => {
                parse_yaml(SAMPLE_AWS_WORKLOAD).map_err(|e| (-32000, e.to_string()))?
            }
            "logical_architecture" | "logical" => {
                parse_yaml(SAMPLE_LOGICAL_ARCH).map_err(|e| (-32000, e.to_string()))?
            }
            "shorthand_single_page" | "shorthand" => {
                parse_yaml(SAMPLE_SHORTHAND).map_err(|e| (-32000, e.to_string()))?
            }
            "blank" | "" => ArchitectureDocument {
                schema_version: CURRENT_SCHEMA_VERSION,
                spec_revision: CURRENT_SPEC_REVISION.to_string(),
                document_revision: 0,
                meta: DocumentMeta {
                    id: format!("mcp_doc_{}", now % 100_000),
                    title: "New AWS Architecture".to_string(),
                    description: None,
                    default_region: Some("us-east-1".to_string()),
                    aws_account_alias: None,
                    catalog_ref: None,
                    tags: vec!["mcp-created".to_string()],
                },
                pages: vec![ArchitecturePage {
                    id: "page_main".to_string(),
                    name: "Main Architecture".to_string(),
                    direction: FlowDirection::Lr,
                    profiles: vec!["aws".to_string()],
                    topology: Topology::default(),
                    layout_overrides: LayoutOverrides::default(),
                    projections: Default::default(),
                }],
                profiles: DocumentProfiles::default(),
                extensions: BTreeMap::new(),
            },
            other => {
                return Err((
                    -32602,
                    format!(
                        "unknown sample_id '{other}'; expected blank | aws_workload_discovery | logical_architecture | shorthand_single_page"
                    ),
                ));
            }
        };

        if let Some(id) = args.document_id.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        }
        if let Some(title) = args.title.filter(|s| !s.trim().is_empty()) {
            doc.meta.title = title;
        }
        doc.document_revision = 0;
        let doc = canonicalize_document(&doc);

        let (summary, version) = self
            .ws_service()
            .save_document(None, &doc, &self.actor(), "Created via MCP tool", now)
            .map_err(|e| (-32000, e.to_string()))?;

        Ok(json!({
            "status": "created",
            "document": summary,
            "version": version,
            "actor": self.actor().audit_label()
        }))
    }

    fn tool_generate_terraform(&self, args: GenerateTerraformArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let bundle = generate_terraform_bundle(
            &doc,
            &self.wiring.catalog,
            args.page_id.as_deref(),
            ValidatorOptions {
                strict_aws: args.strict_aws,
                ..Default::default()
            },
        )
        .map_err(|e| (-32000, e.to_string()))?;
        self.audit(
            Some(&doc.meta.id),
            "mcp_generate_terraform",
            "preview_ready",
            json!({ "mapped_count": bundle.mapped_resources.len() }),
            unix_now_secs(),
        );
        Ok(json!({
            "requires_approval": bundle.requires_approval,
            "bundle": bundle
        }))
    }

    fn tool_estimate_pricing(&self, args: EstimatePricingArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let report = estimate_architecture_cost_offline(&doc, args.region.as_deref())
            .map_err(|e| (-32000, e))?;
        Ok(json!({ "pricing": report }))
    }

    fn tool_run_simulation(&self, args: RunSimulationArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let cfg = SimulationConfig {
            page_id: args.page_id,
            seed: args.seed.unwrap_or(42),
            initial_requests: args.initial_requests.unwrap_or(200).clamp(1, 50_000),
            max_events: args.max_events.unwrap_or(50_000).clamp(1, 500_000),
            ..Default::default()
        };
        let run = simulate_architecture(&doc, &cfg, &NeverCancelled)
            .map_err(|e| (-32000, e.to_string()))?;
        Ok(json!({ "simulation": run }))
    }

    fn tool_discover_preview(&self, args: DiscoverPreviewArgs) -> Result<Value, (i32, String)> {
        let target = args.target.unwrap_or_else(|| "mock".to_string());
        let region = args.region.unwrap_or_else(|| "us-east-1".to_string());
        let doc_id = args
            .document_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("mcp_discovered_{}", region.replace('-', "_")));

        let adapter = build_cloud_discovery_by_target(&target, &region, None)
            .map_err(|e| (-32602, e.to_string()))?;
        let existing = match args.merge_into_document_id.as_deref() {
            Some(mid) => self
                .ws_service()
                .open_document(mid)
                .map_err(|e| (-32000, e.to_string()))?,
            None => None,
        };
        let svc = CloudDiscoveryService::new(&self.wiring.catalog);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| (-32000, e.to_string()))?;
        let preview = rt
            .block_on(svc.discover_preview(
                adapter.as_ref(),
                DiscoveryRequest {
                    region,
                    ..Default::default()
                },
                existing.as_ref(),
                &doc_id,
                &NeverCancelled,
            ))
            .map_err(|e| (-32000, e.to_string()))?;

        self.audit(
            Some(&doc_id),
            "mcp_discover_preview",
            "requires_approval",
            json!({ "target": target, "unknown_count": preview.unknown_resource_ids.len() }),
            unix_now_secs(),
        );
        Ok(json!({
            "requires_approval": preview.requires_approval,
            "provenance": preview.provenance,
            "merge_summary": preview.merge_summary,
            "unknown_resource_ids": preview.unknown_resource_ids,
            "partial_failures": preview.partial_failures,
            "document_id": preview.proposed_document.meta.id,
            "containers": preview.proposed_document.pages.first().map_or(0, |p| p.topology.containers.len()),
            "nodes": preview.proposed_document.pages.first().map_or(0, |p| p.topology.nodes.len()),
            "edges": preview.proposed_document.pages.first().map_or(0, |p| p.topology.edges.len())
        }))
    }

    fn tool_render_layout_summary(
        &self,
        args: RenderLayoutSummaryArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let svc = LayoutService::new(&self.wiring.catalog);
        let rendered = svc
            .render_architecture(
                &doc,
                &RenderArchitectureRequest {
                    page_id: args.page_id,
                    validator_options: ValidatorOptions {
                        strict_aws: args.strict_aws,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .map_err(|e| (-32000, e.to_string()))?;

        let pages: Vec<Value> = rendered
            .layouts
            .iter()
            .map(|l| {
                json!({
                    "page_id": l.page_id,
                    "bounds": l.bounds,
                    "topology_fingerprint": l.topology_fingerprint,
                    "stats": l.stats,
                    "quality": l.quality,
                    "container_count": l.containers.len(),
                    "node_count": l.nodes.len(),
                    "edge_count": l.edges.len()
                })
            })
            .collect();
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "validation_errors": rendered.validation.errors().count(),
            "validation_warnings": rendered.validation.warnings().count(),
            "pages": pages
        }))
    }

    fn parse_policy(raw: Option<&str>) -> SourceOfTruthPolicy {
        match raw
            .unwrap_or("manual_approval_merge")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "diagram_first" | "diagram_primary" | "diagram" => SourceOfTruthPolicy::DiagramFirst,
            "terraform_first" | "iac_primary" | "iac" => SourceOfTruthPolicy::TerraformFirst,
            "cloud_account_first" | "live_readonly_audit" | "audit" => {
                SourceOfTruthPolicy::CloudAccountFirst
            }
            _ => SourceOfTruthPolicy::ManualApprovalMerge,
        }
    }

    fn tool_review_architecture(
        &self,
        args: ReviewArchitectureArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let now = unix_now_secs();
        let bundle = ArchitectureGovernanceService::new()
            .review_document(
                &doc,
                args.monthly_budget_usd,
                Vec::new(),
                now,
                false,
                args.include_not_applicable,
            )
            .map_err(|e| (-32000, e))?;
        self.audit(
            Some(&doc.meta.id),
            "eca_review_architecture",
            "completed",
            json!({ "findings": bundle.review.findings.len(), "ruleset_hash": bundle.review.ruleset_hash }),
            now,
        );
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "bundle": bundle
        }))
    }

    fn tool_evaluate_guardrails(
        &self,
        args: EvaluateGuardrailsArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let now = unix_now_secs();
        let strict = args.strict.unwrap_or(true);
        let bundle = ArchitectureGovernanceService::new()
            .review_document(
                &doc,
                args.monthly_budget_usd,
                Vec::new(),
                now,
                strict,
                false,
            )
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "strict": strict,
            "guardrail_passed": bundle.review.guardrail_passed,
            "summary": bundle.review.summary,
            "findings": bundle.review.findings,
            "estimated_monthly_usd": bundle.pricing.total_monthly_usd_est
        }))
    }

    fn tool_validate_iac(&self, args: ValidateIacArgs) -> Result<Value, (i32, String)> {
        let mut files = BTreeMap::new();
        if let Some(hcl) = args.hcl_content {
            files.insert("main.tf".to_string(), hcl);
        } else if let Some(doc_id) = args.document_id {
            let doc = self
                .ws_service()
                .open_document(&doc_id)
                .map_err(|e| (-32000, e.to_string()))?
                .ok_or_else(|| (-32004, format!("document '{doc_id}' not found")))?;
            let bundle = generate_terraform_bundle(
                &doc,
                &self.wiring.catalog,
                args.page_id.as_deref(),
                ValidatorOptions::default(),
            )
            .map_err(|e| (-32000, e.to_string()))?;
            files.extend(bundle.files);
        } else {
            return Err((
                -32602,
                "provide either 'hcl_content' or 'document_id' to p2a_validate_iac".to_string(),
            ));
        }
        let report = ArchitectureGovernanceService::new().validate_iac_offline(&files);
        Ok(json!({
            "files_validated": files.len(),
            "report": report
        }))
    }

    fn tool_import_iac_preview(&self, args: ImportIacPreviewArgs) -> Result<Value, (i32, String)> {
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-iac".to_string());
        let preview = ArchitectureGovernanceService::new()
            .import_iac_preview(&args.source_kind, &source_id, &args.content)
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "requires_approval": true,
            "preview": preview
        }))
    }

    fn tool_import_cfn_preview(
        &self,
        args: ImportCloudFormationPreviewArgs,
    ) -> Result<Value, (i32, String)> {
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-cfn".to_string());
        let preview = ArchitectureGovernanceService::new()
            .import_iac_preview("cloudformation", &source_id, &args.template_content)
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "requires_approval": true,
            "preview": preview
        }))
    }

    fn tool_compare_sources(&self, args: CompareSourcesArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-source".to_string());
        let now = unix_now_secs();
        let comparison = ArchitectureGovernanceService::new()
            .compare_diagram_against_iac(
                &doc,
                &args.source_kind,
                &source_id,
                &args.content,
                Self::parse_policy(args.policy.as_deref()),
                &format!("epoch:{now}"),
            )
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "document_id": doc.meta.id,
            "requires_approval": true,
            "comparison": comparison
        }))
    }

    fn tool_propose_diagram_to_iac(
        &self,
        args: ProposeDiagramToIacArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-source".to_string());
        let now = unix_now_secs();
        let comparison = ArchitectureGovernanceService::new()
            .compare_diagram_against_iac(
                &doc,
                &args.source_kind,
                &source_id,
                &args.content,
                SourceOfTruthPolicy::ManualApprovalMerge,
                &format!("epoch:{now}"),
            )
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "document_id": doc.meta.id,
            "requires_approval": true,
            "proposal": comparison.diagram_to_iac_proposal
        }))
    }

    fn tool_propose_iac_to_diagram(
        &self,
        args: ProposeIacToDiagramArgs,
    ) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-source".to_string());
        let now = unix_now_secs();
        let comparison = ArchitectureGovernanceService::new()
            .compare_diagram_against_iac(
                &doc,
                &args.source_kind,
                &source_id,
                &args.content,
                SourceOfTruthPolicy::ManualApprovalMerge,
                &format!("epoch:{now}"),
            )
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "document_id": doc.meta.id,
            "requires_approval": true,
            "proposal": comparison.source_to_diagram_proposal
        }))
    }

    fn tool_get_drift_report(&self, args: GetDriftReportArgs) -> Result<Value, (i32, String)> {
        let doc = self
            .ws_service()
            .open_document(&args.document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{}' not found", args.document_id)))?;
        let source_id = args
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mcp-source".to_string());
        let now = unix_now_secs();
        let comparison = ArchitectureGovernanceService::new()
            .compare_diagram_against_iac(
                &doc,
                &args.source_kind,
                &source_id,
                &args.content,
                Self::parse_policy(args.policy.as_deref()),
                &format!("epoch:{now}"),
            )
            .map_err(|e| (-32000, e))?;
        Ok(json!({
            "document_id": doc.meta.id,
            "drift": comparison.drift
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

fn redact_mcp_response_strings(redactor: &Redactor, val: &mut Value) {
    match val {
        Value::String(s) => {
            let (clean, _) = redactor.redact_text(s);
            *s = clean;
        }
        Value::Array(arr) => {
            for item in arr {
                redact_mcp_response_strings(redactor, item);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(
                    k.as_str(),
                    "approval_token" | "token_id" | "signature" | "nonce"
                ) {
                    continue;
                }
                redact_mcp_response_strings(redactor, v);
            }
        }
        _ => {}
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
