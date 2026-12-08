//! Comprehensive `MCP-5` contract tests (exact 38 tools, workspace IaC discovery,
//! directional drift proposal persistence without tokens, audit event whitelist,
//! multi-format IaC generation (`cloudformation`/`cdk`), and finite what-if pricing).

use std::collections::BTreeSet;
use std::sync::Arc;

use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::parse_yaml;
use prompt2aws_mcp::{
    parse_toolset_spec, registered_tools, ExportWriteFn, McpSession, McpSessionConfig,
    MCP_PROTOCOL_VERSION,
};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

const EXPECTED_38_TOOLS: &[&str] = &[
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_list_pages",
    "p2a_diff_version",
    "p2a_duplicate_document",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_generate_architecture_preview",
    "p2a_commit_proposal",
    "p2a_export_architecture",
    "p2a_list_versions",
    "p2a_request_restore_version",
    "p2a_list_proposals",
    "p2a_get_proposal",
    "p2a_request_delete_document",
    "p2a_list_audit_events",
    "p2a_ask_architecture",
    "p2a_propose_ai_edit",
    "p2a_list_model_profiles",
    "p2a_create_document",
    "p2a_generate_terraform",
    "p2a_estimate_pricing",
    "p2a_run_simulation",
    "p2a_discover_preview",
    "p2a_render_layout_summary",
    "p2a_review_architecture",
    "p2a_evaluate_guardrails",
    "p2a_validate_iac",
    "p2a_import_iac_preview",
    "p2a_import_cloudformation_preview",
    "p2a_compare_sources",
    "p2a_propose_diagram_to_iac",
    "p2a_propose_iac_to_diagram",
    "p2a_get_drift_report",
    "p2a_preview_finding_autofix",
    "p2a_list_workspace_iac_files",
    "p2a_compare_workspace_drift",
];

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn setup_mcp5(
    label: &str,
    config: McpSessionConfig,
) -> (
    McpSession,
    Arc<p2a_application::AppServices>,
    std::path::PathBuf,
) {
    let dir = std::env::temp_dir().join(format!("p2a_mcp5_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let mut session = McpSession::with_config(services.clone(), writer, None, config);
    let init_raw = session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_PROTOCOL_VERSION, "clientInfo": { "name": "mcp5-test" } }
            })
            .to_string(),
        )
        .unwrap_or_else(|| unreachable!());
    let init: Value = serde_json::from_str(&init_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
    (session, services, dir)
}

fn call_raw(session: &mut McpSession, req: Value) -> (String, Value) {
    let raw = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    let parsed: Value = serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    (raw, parsed)
}

#[test]
fn mcp5_exact_38_tools_workspace_iac_drift_audit_pricing_and_cfn_cdk() {
    let tools = registered_tools();
    assert_eq!(tools.len(), 38);
    let actual: BTreeSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_38_TOOLS.iter().copied().collect();
    assert_eq!(actual, expected, "exact 38-tool set mismatch at MCP-5");

    // --read-only allows list_workspace_iac_files & list_audit_events, blocks compare_workspace_drift
    let (mut ro_session, _ro_svc, ro_dir) = setup_mcp5(
        "ro",
        McpSessionConfig {
            read_only: true,
            enabled_toolsets: parse_toolset_spec("all")
                .ok()
                .unwrap_or_else(|| unreachable!()),
        },
    );
    let (_, blocked_drift) = call_raw(
        &mut ro_session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "p2a_compare_workspace_drift", "arguments": {} } }),
    );
    assert_eq!(
        blocked_drift["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );
    let _ = std::fs::remove_dir_all(&ro_dir);

    let (mut session, services, dir) = setup_mcp5("main", McpSessionConfig::default());
    let now = now_secs();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let snap = services.catalog.snapshot();
    services
        .workspace()
        .save_document(
            None,
            &doc,
            &snap,
            &ApprovalActor::CliUser,
            "seed",
            None,
            services.approval_verifier.as_ref(),
            now,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Seed bounded workspace Terraform file
    assert!(std::fs::create_dir_all(dir.join("infra")).is_ok());
    assert!(std::fs::write(
        dir.join("infra/main.tf"),
        "resource \"aws_sqs_queue\" \"jobs\" { name = \"jobs\" }"
    )
    .is_ok());

    // 1. p2a_list_workspace_iac_files returns strictly relative paths
    let (files_raw, files_res) = call_raw(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": { "name": "p2a_list_workspace_iac_files", "arguments": {} } }),
    );
    assert_eq!(files_res["result"]["isError"], false);
    assert_eq!(
        files_res["result"]["structuredContent"]["files"][0]["rel_path"],
        "infra/main.tf"
    );
    assert!(!files_raw.contains(&dir.display().to_string()));

    // 2. p2a_compare_workspace_drift persists drift_sync_proposal and NEVER exposes approval_token
    let (drift_raw, drift_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_compare_workspace_drift",
                "arguments": {
                    "document_id": doc.meta.id,
                    "rel_path": "infra/main.tf",
                    "direction": "iac_to_diagram"
                }
            }
        }),
    );
    assert_eq!(drift_res["result"]["isError"], false);
    let dsc = &drift_res["result"]["structuredContent"];
    assert_eq!(dsc["kind"], "drift_sync_proposal");
    assert_eq!(dsc["status"], "pending_approval");
    assert!(!drift_raw.contains("approval_token"));
    assert!(!drift_raw.contains("token_id"));
    assert!(!drift_raw.contains("signature"));
    let drift_pid = dsc["proposal_id"].as_str().unwrap_or_default().to_string();
    assert!(services
        .get_proposal_summary(&drift_pid, Some(&doc.meta.id), now + 1)
        .is_ok());

    // 3. p2a_propose_diagram_to_iac & p2a_propose_iac_to_diagram persist durable proposals without token leaks
    let (d2i_raw, d2i_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_diagram_to_iac",
                "arguments": {
                    "document_id": doc.meta.id,
                    "source_kind": "terraform",
                    "source_id": "infra/main.tf",
                    "content": "resource \"aws_sqs_queue\" \"jobs\" { name = \"jobs\" }"
                }
            }
        }),
    );
    assert_eq!(d2i_res["result"]["isError"], false);
    assert_eq!(
        d2i_res["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert!(!d2i_raw.contains("approval_binding"));
    assert!(!d2i_raw.contains("signature"));

    let (_, i2d_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_iac_to_diagram",
                "arguments": {
                    "document_id": doc.meta.id,
                    "source_kind": "terraform",
                    "content": "resource \"aws_sqs_queue\" \"jobs\" { name = \"jobs\" }"
                }
            }
        }),
    );
    assert_eq!(i2d_res["result"]["isError"], false);

    // 4. p2a_generate_terraform supports cloudformation and cdk formats cleanly
    for (idx, fmt) in ["cloudformation", "cdk"].iter().enumerate() {
        let (_, iac_res) = call_raw(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 20 + idx,
                "method": "tools/call",
                "params": {
                    "name": "p2a_generate_terraform",
                    "arguments": { "document_id": doc.meta.id, "format": fmt }
                }
            }),
        );
        assert_eq!(
            iac_res["result"]["isError"], false,
            "failed IaC format {fmt}"
        );
    }

    // 5. p2a_estimate_pricing supports page_id & what_if_overrides and rejects out-of-bounds quantities
    let (_, price_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": "p2a_estimate_pricing",
                "arguments": {
                    "document_id": doc.meta.id,
                    "page_id": "page_main",
                    "what_if_overrides": [{ "node_id": "cloudfront", "quantity": 2.0 }]
                }
            }
        }),
    );
    assert_eq!(price_res["result"]["isError"], false);

    let (_, bad_price) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": "p2a_estimate_pricing",
                "arguments": {
                    "document_id": doc.meta.id,
                    "what_if_overrides": [{ "node_id": "cloudfront", "quantity": 999_999.0 }]
                }
            }
        }),
    );
    assert_eq!(bad_price["result"]["isError"], true);
    assert_eq!(
        bad_price["result"]["structuredContent"]["error"]["code"],
        "INVALID_WHAT_IF"
    );

    // 6. p2a_list_audit_events strictly strips token_nonce / nonce / signature
    let (audit_raw, audit_res) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "tools/call",
            "params": { "name": "p2a_list_audit_events", "arguments": { "document_id": doc.meta.id } }
        }),
    );
    assert_eq!(audit_res["result"]["isError"], false);
    assert!(
        audit_res["result"]["structuredContent"]["count"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    );
    assert!(!audit_raw.contains("token_nonce"));
    assert!(!audit_raw.contains("signature"));

    // 7. p2a_propose_diagram_to_iac rejects path traversal and non-terraform source_kind
    let (_, bad_path) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_diagram_to_iac",
                "arguments": {
                    "document_id": doc.meta.id,
                    "source_kind": "terraform",
                    "source_id": "../escape.tf",
                    "content": "resource \"aws_sqs_queue\" \"jobs\" { name = \"jobs\" }"
                }
            }
        }),
    );
    assert_eq!(bad_path["result"]["isError"], true);
    assert_eq!(
        bad_path["result"]["structuredContent"]["error"]["code"],
        "PATH_TRAVERSAL_BLOCKED"
    );

    let (_, bad_kind) = call_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_diagram_to_iac",
                "arguments": {
                    "document_id": doc.meta.id,
                    "source_kind": "cloudformation",
                    "source_id": "infra/template.yaml",
                    "content": "AWSTemplateFormatVersion: '2010-09-09'"
                }
            }
        }),
    );
    assert_eq!(bad_kind["result"]["isError"], true);
    assert_eq!(
        bad_kind["result"]["structuredContent"]["error"]["code"],
        "UNSUPPORTED_FORMAT"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
