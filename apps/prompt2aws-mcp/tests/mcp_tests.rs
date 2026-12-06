//! Contract, security, approval-replay, and audit tests for `prompt2aws-mcp` (`phase-6` §4).

use std::sync::Arc;

use p2a_application::AppServices;
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_topology, parse_yaml};
use prompt2aws_mcp::{ExportWriteFn, McpSession, MCP_PROTOCOL_VERSION, MCP_TOOL_SCHEMA_VERSION};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_session() -> (McpSession, Arc<AppServices>, String, String) {
    let dir = std::env::temp_dir().join("p2a_phase6_mcp_tests");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let topo_fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let (_sum, ver) = services
        .workspace()
        .save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "Seed Golden #1",
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let workspace_fs = container.workspace_fs.clone();
    let export_writer: ExportWriteFn = Arc::new(move |rel, bytes| {
        workspace_fs
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    let session = McpSession::new(Arc::clone(&services), export_writer);
    (session, services, topo_fp, ver.version_id)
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
    let (mut session, services, topo_fp, ver0_id) = setup_session();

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

    // 3. tools/list returns all 25 versioned tools with valid JSON schemas.
    let tools = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    );
    assert_eq!(
        tools["result"]["x-p2a-schema-version"],
        MCP_TOOL_SCHEMA_VERSION
    );
    assert_eq!(tools["result"]["tools"].as_array().map(Vec::len), Some(25));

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

    // 6. Valid proposal returns pending_approval (NO approval_token/token_id leaked to agent, P0-2).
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
                    "catalog_id": "aws-icons",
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
    assert_eq!(sc["status"], "pending_approval");
    assert_eq!(sc["committed"], false);
    assert_eq!(sc["requires_human_approval"], true);
    assert!(sc.get("approval_token").is_none());
    assert!(sc.get("token_id").is_none());
    assert!(sc["diff_summary"].is_string());
    assert!(sc["approval_instructions"].is_string());
    assert!(!proposed.to_string().contains("signature"));
    let proposal_id = sc["proposal_id"].as_str().unwrap_or_default().to_string();
    assert!(!proposal_id.is_empty());

    // 7. Agent attempting self-approval on `pending_approval` (without token or with forged token) MUST BE REJECTED!
    let self_approve_no_tok = call(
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
    assert!(
        self_approve_no_tok.get("error").is_some(),
        "MCP self-approval on pending_approval MUST be rejected"
    );

    let self_approve_forged = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 70,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 0,
                    "approval_token_id": "tok_forged_by_agent"
                }
            }
        }),
    );
    assert!(
        self_approve_forged.get("error").is_some(),
        "forged token self-approval MUST be rejected"
    );

    // 7b. Even if status is flipped to approved_by_human, a tampered HMAC signature MUST BE REJECTED!
    let mut run = services
        .runtime_runs
        .get_run(&proposal_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run.status, "pending_approval");
    let valid_token_id = run.artifact["approval_binding"]["token_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let orig_sig = run.artifact["approval_binding"]["signature"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!valid_token_id.is_empty());
    assert!(!orig_sig.is_empty());

    run.status = "approved_by_human".to_string();
    run.artifact["approval_binding"]["signature"] = Value::String("00".repeat(32));
    assert!(services.runtime_runs.save_run(&run).is_ok());

    let forged_sig_commit = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 71,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 0,
                    "approval_token_id": valid_token_id
                }
            }
        }),
    );
    assert!(
        forged_sig_commit.get("error").is_some(),
        "tampered HMAC signature MUST be rejected"
    );

    // Restore authentic signed token for human-approved commit.
    run.artifact["approval_binding"]["signature"] = Value::String(orig_sig);
    assert!(services.runtime_runs.save_run(&run).is_ok());

    // Mismatched approval_token_id MUST be rejected even when status == approved_by_human.
    let wrong_tok_id = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 72,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "proposal_id": proposal_id,
                    "expected_document_revision": 0,
                    "approval_token_id": "tok_wrong_id"
                }
            }
        }),
    );
    assert!(wrong_tok_id.get("error").is_some());

    // 8. Human-approved proposal (`approved_by_human` + signed token) commits cleanly once & tags mcp-agent:claude-code.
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
                    "approval_token_id": valid_token_id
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
                    "approval_token_id": valid_token_id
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

    // 11. Restore version requires human approval first (NO approval_token returned to agent!).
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
    let rsc = &restore_req["result"]["structuredContent"];
    assert_eq!(rsc["status"], "pending_approval");
    assert_eq!(rsc["requires_human_approval"], true);
    assert!(rsc.get("approval_token").is_none());
    assert!(rsc.get("token_id").is_none());
    let restore_prop_id = rsc["proposal_id"].as_str().unwrap_or_default().to_string();
    assert!(!restore_prop_id.is_empty());

    // Self-approval attempt on pending_approval restore request MUST be rejected!
    let mut restore_run = services
        .runtime_runs
        .get_run(&restore_prop_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    let restore_tok_id = restore_run.artifact["approval_binding"]["token_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let restore_self = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 120,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": ver0_id,
                    "expected_document_revision": 1,
                    "approval_token_id": restore_tok_id
                }
            }
        }),
    );
    assert!(restore_self.get("error").is_some());

    // After human marks restore request approved_by_human, commit succeeds once and rejects replay!
    restore_run.status = "approved_by_human".to_string();
    assert!(services.runtime_runs.save_run(&restore_run).is_ok());
    let restore_ok = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 121,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": ver0_id,
                    "expected_document_revision": 1,
                    "approval_token_id": restore_tok_id
                }
            }
        }),
    );
    assert_eq!(
        restore_ok["result"]["structuredContent"]["status"],
        "restored"
    );
    assert_eq!(
        restore_ok["result"]["structuredContent"]["target_version_revision"],
        0
    );
    let committed_restore_run = services
        .runtime_runs
        .get_run(&restore_prop_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(committed_restore_run.status, "committed");

    let restore_replay = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 122,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "version_id": ver0_id,
                    "expected_document_revision": 2,
                    "approval_token_id": restore_tok_id
                }
            }
        }),
    );
    assert!(restore_replay.get("error").is_some());

    // 12. Verify audit_events distinguishes mcp-agent:claude-code cleanly.
    let events = services
        .workspace()
        .list_audit_events(Some("golden_aws_workload_discovery"), 20)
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

#[test]
fn mcp_read_bounded_line_enforces_limit_and_recovers_stream() {
    use std::io::Cursor;

    use prompt2aws_mcp::{
        json_rpc_line_too_long_error, read_bounded_line, BoundedLine, MAX_MCP_LINE_BYTES,
    };

    assert_eq!(MAX_MCP_LINE_BYTES, 4 * 1024 * 1024);

    // Build a stream with: normal line -> oversized line -> next valid line.
    let mut raw = Vec::new();
    raw.extend_from_slice(b"{\"id\":1}\r\n");
    raw.extend_from_slice(&[b'x'; 128]);
    raw.push(b'\n');
    raw.extend_from_slice(b"{\"id\":2}\n");

    let mut cursor = Cursor::new(raw);
    assert_eq!(
        read_bounded_line(&mut cursor, 32).ok(),
        Some(BoundedLine::Line("{\"id\":1}".to_string()))
    );
    assert_eq!(
        read_bounded_line(&mut cursor, 32).ok(),
        Some(BoundedLine::TooLong)
    );
    assert_eq!(
        read_bounded_line(&mut cursor, 32).ok(),
        Some(BoundedLine::Line("{\"id\":2}".to_string()))
    );
    assert_eq!(
        read_bounded_line(&mut cursor, 32).ok(),
        Some(BoundedLine::Eof)
    );

    let err_json = json_rpc_line_too_long_error(MAX_MCP_LINE_BYTES);
    let parsed: serde_json::Value = serde_json::from_str(&err_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(parsed["error"]["code"], -32000);
    assert!(parsed["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("4194304"));
}

#[test]
fn mcp_cancelled_request_id_propagates_to_tool_dispatch() {
    let tmp = std::env::temp_dir().join(format!("p2a_mcp_cancel_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&tmp);
    let container = AppContainer::in_memory_with_workspace(&tmp)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let mut session = McpSession::new(container.services(), writer);

    // Pre-cancel requestId 777 via MCP notification, then send tools/call with id 777.
    assert!(session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": 777 }
            })
            .to_string()
        )
        .is_none());

    let reply = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 777,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": { "target": "mock", "region": "us-east-1" }
            }
        }),
    );
    assert!(
        reply.get("error").is_some(),
        "pre-cancelled request must return cancellation error: {reply}"
    );
    assert!(reply["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("cancel"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_preview_finding_autofix_never_commits_or_leaks_secrets() {
    let (mut session, services, _topo_fp, _ver0_id) = setup_session();
    let _ = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "clientInfo": { "name": "autofix-test", "version": "1.0" } }
        }),
    );

    let review = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "golden_aws_workload_discovery" }
            }
        }),
    );
    let findings = review["result"]["structuredContent"]["bundle"]["review"]["findings"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let autofix_finding_id = findings
        .iter()
        .find(|f| f["autofix_available"] == true)
        .and_then(|f| f["finding_id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(
        !autofix_finding_id.is_empty(),
        "expected at least one autofix-eligible finding in golden fixture"
    );

    let preview = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_preview_finding_autofix",
                "arguments": {
                    "document_id": "golden_aws_workload_discovery",
                    "finding_id": autofix_finding_id
                }
            }
        }),
    );
    let sc = &preview["result"]["structuredContent"];
    assert_eq!(sc["requires_approval"], true);
    assert_eq!(sc["committed"], false);
    assert!(sc.get("approval_token").is_none());
    assert!(sc.get("token_id").is_none());
    assert!(!preview.to_string().contains("\"signature\""));
    assert!(sc["auto_fix"]["patch"]["operations"]
        .as_array()
        .is_some_and(|ops| !ops.is_empty()));
    assert!(sc["guardrail_preview"]["cost_delta"].is_object());
    assert!(!sc["edit_gate_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .is_empty());

    let stored = services
        .workspace()
        .open_document("golden_aws_workload_discovery")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stored.document_revision, 0);
}

#[test]
fn mcp_discover_preview_validates_profile_loopback_and_feature_gate_without_committing() {
    let (mut session, services, _topo_fp, _ver0_id) = setup_session();
    let _ = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "clientInfo": { "name": "b4-1a-discovery-test", "version": "1.0" } }
        }),
    );

    // 1. tools/list schema exposes profile, requested_services, ministack_endpoint
    let tools = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    let disc_tool = tools["result"]["tools"]
        .as_array()
        .and_then(|arr| arr.iter().find(|t| t["name"] == "p2a_discover_preview"))
        .cloned()
        .unwrap_or_else(|| unreachable!());
    let props = &disc_tool["inputSchema"]["properties"];
    assert!(props.get("profile").is_some());
    assert!(props.get("requested_services").is_some());
    assert!(props.get("ministack_endpoint").is_some());

    // 2. Invalid profile rejected with INVALID_PROFILE
    let bad_profile = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": { "target": "mock", "profile": "../escape" }
            }
        }),
    );
    assert!(bad_profile["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("INVALID_PROFILE"));

    // 3. Non-loopback ministack_endpoint rejected with POLICY_DENIED; malformed with INVALID_URL
    let bad_ssrf = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": {
                    "target": "ministack",
                    "ministack_endpoint": "http://169.254.169.254/latest/meta-data"
                }
            }
        }),
    );
    assert!(bad_ssrf["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("POLICY_DENIED"));

    let bad_url = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": {
                    "target": "ministack",
                    "ministack_endpoint": "not-a-url"
                }
            }
        }),
    );
    assert!(bad_url["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("INVALID_URL"));

    // 4. Valid mock preview returns scan_id, provenance, partial_failures, truncated_at_limit,
    //    unknown_resource_ids, merge_summary, requires_approval=true, zero secrets, and never commits
    let ok = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": {
                    "target": "mock",
                    "region": "us-east-1",
                    "profile": "p2a-readonly",
                    "requested_services": ["ec2", "s3"],
                    "document_id": "mcp_preview_no_commit"
                }
            }
        }),
    );
    let sc = &ok["result"]["structuredContent"];
    assert_eq!(sc["requires_approval"], true);
    assert_eq!(sc["truncated_at_limit"], false);
    assert!(!sc["scan_id"].as_str().unwrap_or_default().is_empty());
    assert!(sc["provenance"].is_object());
    assert!(sc["partial_failures"].is_array());
    assert!(sc["unknown_resource_ids"].is_array());
    assert!(sc["merge_summary"].is_object());
    let ok_text = ok.to_string();
    assert!(!ok_text.contains("AKIA"));
    assert!(!ok_text.contains("aws_secret_access_key"));
    assert!(services
        .workspace()
        .open_document("mcp_preview_no_commit")
        .ok()
        .flatten()
        .is_none());

    // 5. Feature-disabled aws-live returns honest error
    if cfg!(not(feature = "aws-live")) {
        let aws_disabled = call(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "p2a_discover_preview",
                    "arguments": { "target": "aws", "profile": "p2a-readonly" }
                }
            }),
        );
        assert!(aws_disabled["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("aws-live"));
    }
}
