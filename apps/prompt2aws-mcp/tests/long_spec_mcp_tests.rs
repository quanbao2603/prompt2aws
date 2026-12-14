//! Contract, cancellation, admission, bounded-response, and secret-hygiene tests
//! for MCP tool `p2a_generate_architecture_preview` (`MCP-0`).

use std::sync::Arc;

use p2a_ai::MAX_INPUT_BYTES;
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::parse_yaml;
use prompt2aws_mcp::{ExportWriteFn, McpSession, MCP_INITIALIZE_2025_06_18, MCP_RESULT_VERSION};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_mcp() -> (
    McpSession,
    Arc<p2a_application::AppServices>,
    std::path::PathBuf,
) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("p2a_b73_mcp_{nanos}"));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = services.save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        1_700_000_000,
    );
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let mut session = McpSession::new(Arc::clone(&services), writer);
    let _ = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_INITIALIZE_2025_06_18,
                "clientInfo": { "name": "long-spec-test" }
            }
        }),
    );
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
    (session, services, dir)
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
fn mcp_tool_26_preview_persists_runtime_run_bounds_output_and_respects_cancellation() {
    let (mut session, services, dir) = setup_mcp();

    // 1. tools/list exposes 26 tools including p2a_generate_architecture_preview.
    let tools = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    let tool_arr = tools["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(tool_arr.len() >= 26);
    assert!(tool_arr
        .iter()
        .any(|t| t["name"] == "p2a_generate_architecture_preview"));

    // 2. Oversized prompt rejected cleanly as tool execution error v2 (legacy_rpc_code = -32602).
    let oversized = "x".repeat(MAX_INPUT_BYTES + 1);
    let big_resp = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": { "prompt": oversized }
            }
        }),
    );
    assert_eq!(big_resp["result"]["isError"], true);
    assert_eq!(
        big_resp["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );
    assert_eq!(
        big_resp["result"]["structuredContent"]["error"]["code"],
        "INPUT_TOO_LARGE"
    );
    assert_eq!(
        big_resp["result"]["structuredContent"]["error"]["legacy_rpc_code"],
        -32602
    );

    // 3. Pre-cancelled request aborts cleanly before provider egress.
    assert!(session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": 3 }
            })
            .to_string()
        )
        .is_none());
    let cancel_resp = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": { "prompt": "Create S3 bucket" }
            }
        }),
    );
    assert_eq!(cancel_resp["result"]["isError"], true);
    assert_eq!(
        cancel_resp["result"]["structuredContent"]["error"]["code"],
        "CANCELLED"
    );

    // 4. Valid mock preview persists pending proposal in runtime_runs, caps full frame <= 256 KiB,
    //    never auto-commits, and never leaks secrets, layouts, or approval nonces.
    let ok_resp = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": {
                    "prompt": "Build serverless API using sk-mcp-secret-1234567890abcd",
                    "document_id": "mcp_b73_doc",
                    "provider": "mock",
                    "page_index": 0
                }
            }
        }),
    );
    assert_eq!(ok_resp["result"]["isError"], false);
    assert!(ok_resp.to_string().len() <= 256 * 1024);

    let content = &ok_resp["result"]["structuredContent"];
    assert_eq!(content["committed"], false);
    assert_eq!(content["requires_human_approval"], true);
    assert!(content["prompt_source_digest"]
        .as_str()
        .unwrap_or_default()
        .starts_with("sha256:"));
    let raw_str = ok_resp.to_string();
    assert!(!raw_str.contains("sk-mcp-secret-1234567890abcd"));
    assert!(!raw_str.contains("page_layouts"));
    assert!(!raw_str.contains("layout_overrides"));
    assert!(content.get("approval_token").is_none());
    assert!(content.get("nonce").is_none());

    let pid = content["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!pid.is_empty());
    let run = services
        .runtime_runs
        .get_run(&pid)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run.kind, "long_spec_preview");
    assert_eq!(run.status, "pending_approval");
    assert!(services
        .workspace()
        .open_document("mcp_b73_doc")
        .ok()
        .flatten()
        .is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
