//! Contract, security, approval-replay, and audit tests for `prompt2aws-mcp` (`phase-6` §4).

use std::sync::Arc;

use p2a_application::WorkspaceDocumentService;
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::{ApprovalActor, AuditLogPort};
use p2a_schema::{fingerprint_topology, parse_yaml};
use prompt2aws_mcp::{McpSession, MCP_PROTOCOL_VERSION, MCP_TOOL_SCHEMA_VERSION};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_session() -> (McpSession, Arc<RuntimeWiring>, String, String) {
    let dir = std::env::temp_dir().join("p2a_phase6_mcp_tests");
    let _ = std::fs::remove_dir_all(&dir);
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let topo_fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let ws = WorkspaceDocumentService::new(
        wiring.repo.as_ref(),
        wiring.repo.as_ref(),
        wiring.repo.as_ref(),
        &wiring.policy,
    );
    let (_sum, ver) = ws
        .save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "Seed Golden #1",
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let session = McpSession::new(Arc::clone(&wiring));
    (session, wiring, topo_fp, ver.version_id)
}

fn call(session: &mut McpSession, req: Value) -> Value {
    let raw = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[test]
fn mcp_lifecycle_schemas_firewall_approval_replay_path_guard_and_audit() {
    let (mut session, wiring, topo_fp, ver0_id) = setup_session();

    // 1. Initialize captures clientInfo.name for mcp-agent:<client> audit trail.
    let init = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "clientInfo": { "name": "claude-code", "version": "1.0" } }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

    // 2. Malformed JSON & unknown method return proper JSON-RPC errors.
    let bad_json = session
        .handle_line("{not valid json")
        .unwrap_or_else(|| unreachable!());
    let bad_val: Value = serde_json::from_str(&bad_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_val["error"]["code"], -32700);

    let unknown = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "nope/unknown" }),
    );
    assert_eq!(unknown["error"]["code"], -32601);

    // 3. tools/list returns all 24 versioned tools with valid JSON schemas.
    let tools = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    );
    assert_eq!(
        tools["result"]["x-p2a-schema-version"],
        MCP_TOOL_SCHEMA_VERSION
    );
    assert_eq!(tools["result"]["tools"].as_array().map(Vec::len), Some(24));

    // 4. p2a_get_topology strictly omits layout_overrides & raw XML.
    let topo = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "golden_aws_workload_discovery" } }
        }),
    );
    let topo_str = topo.to_string();
    assert!(!topo_str.contains("layout_overrides"));
    assert!(!topo_str.contains("<mxCell"));

    // 5. Wire firewall rejects coordinates in p2a_propose_topology_patch.
    let bad_patch = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "patch_json": "{\"x\": 100, \"y\": 200}"
                }
            }
        }),
    );
    assert!(bad_patch.get("error").is_some());

    // 6. Valid proposal returns requires_approval + bound one-time token (does NOT commit).
    let valid_patch = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp,
        "summary": "Add SQS queue from MCP",
        "source": { "actor": { "mcp_agent": "claude-code" }, "request_id": "mcp-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "mcp_sqs_queue",
                "kind": "service",
                "label": "MCP Queue",
                "parent": "aws_cloud",
                "catalog_ref": {
                    "catalog_id": "aws-official",
                    "entry_id": "service:application-integration:amazon-simple-queue-service",
                    "kind": "service",
                    "category": "application-integration",
                    "slug": "amazon-simple-queue-service"
                }
            }
        }]
    })
    .to_string();

    let proposed = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "patch_json": valid_patch
                }
            }
        }),
    );
    let sc = &proposed["result"]["structuredContent"];
    assert_eq!(sc["status"], "requires_approval");
    assert_eq!(sc["committed"], false);
    let proposal_id = sc["proposal_id"].as_str().unwrap_or_default().to_string();
    let token_id = sc["approval_token"]["token_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 7. Commit without token returns requires_approval.
    let unapproved = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 0
                }
            }
        }),
    );
    assert_eq!(
        unapproved["result"]["structuredContent"]["status"],
        "requires_approval"
    );

    // 8. Commit with bound one-time token succeeds & tags actor mcp-agent:claude-code.
    let committed = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 0,
                    "approval_token_id": token_id
                }
            }
        }),
    );
    assert_eq!(committed["result"]["structuredContent"]["committed"], true);
    assert_eq!(
        committed["result"]["structuredContent"]["actor"],
        "mcp-agent:claude-code"
    );

    // 9. Replaying the same approval token MUST fail.
    let replay = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 1,
                    "approval_token_id": token_id
                }
            }
        }),
    );
    assert!(replay.get("error").is_some());

    // 10. Path traversal in p2a_export_architecture MUST be blocked, while workspace path succeeds.
    let escape = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "format": "svg",
                    "out_relative_path": "../escape.svg"
                }
            }
        }),
    );
    assert!(escape.get("error").is_some());

    let safe_export = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "format": "svg",
                    "out_relative_path": "exports/golden.svg"
                }
            }
        }),
    );
    assert_eq!(
        safe_export["result"]["structuredContent"]["status"],
        "exported"
    );

    // 11. Restore version requires explicit approval first.
    let restore_req = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": ver0_id,
                    "expected_document_revision": 1
                }
            }
        }),
    );
    assert_eq!(
        restore_req["result"]["structuredContent"]["status"],
        "requires_approval"
    );

    // 12. Verify audit_events distinguishes mcp-agent:claude-code cleanly.
    let events = wiring
        .repo
        .list_events(Some("golden_aws_workload_discovery"), 20)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(events.iter().any(|e| e.actor == "mcp-agent:claude-code"));

    // 13. Pagination, notifications/cancelled, and graceful shutdown (Refactor R8).
    let paged = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_list_documents",
                "arguments": { "limit": 10, "offset": 0 }
            }
        }),
    );
    assert_eq!(
        paged["result"]["structuredContent"]["pagination"]["total"],
        1
    );

    // notifications/cancelled returns None (JSON-RPC notification).
    assert!(session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": 99 }
            })
            .to_string()
        )
        .is_none());

    // Graceful shutdown transitions session and blocks further calls.
    let shut = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 14, "method": "shutdown" }),
    );
    assert_eq!(shut["result"]["status"], "shutdown");
    assert!(session.is_shutdown());
    let after_shut = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 15, "method": "ping" }),
    );
    assert!(after_shut.get("error").is_some());
}
