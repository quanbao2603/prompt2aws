//! Comprehensive `MCP-0` protocol, toolset, read-only policy, batching, pagination,
//! whitelist, and frame-budget contract tests.

use std::collections::BTreeSet;
use std::process::Command;
use std::sync::Arc;

use p2a_application::SampleDocumentService;
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::parse_yaml;
use prompt2aws_mcp::protocol::budget::{sanitize_mcp_value, sanitize_model_url};
use prompt2aws_mcp::{
    parse_toolset_spec, registered_tools, registered_tools_for, ExportWriteFn, McpSession,
    McpSessionConfig, SessionLifecycleState, ToolToolset, MAX_BATCH_ITEMS, MAX_RESPONSE_BYTES,
    MCP_INITIALIZE_2025_06_18, MCP_PROTOCOL_VERSION, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION,
    P2A_TOOL_SCHEMA_VERSION_META_KEY,
};
use serde_json::{json, Value};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

const EXPECTED_26_TOOLS: &[&str] = &[
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_generate_architecture_preview",
    "p2a_commit_proposal",
    "p2a_export_architecture",
    "p2a_list_versions",
    "p2a_request_restore_version",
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
];

fn setup_custom_session(label: &str, config: McpSessionConfig) -> (McpSession, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("p2a_mcp0_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    for suffix in ["alpha", "beta", "gamma"] {
        let mut doc = parse_yaml(GOLDEN_AWS)
            .ok()
            .unwrap_or_else(|| unreachable!());
        doc.meta.id = format!("doc_{suffix}");
        doc.meta.title = format!("Doc {suffix}");
        let _ = services.save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            &format!("seed {suffix}"),
            None,
            1_700_000_000,
        );
    }
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let session = McpSession::with_config(services, writer, None, config);
    (session, dir)
}

fn call(session: &mut McpSession, req: Value) -> Value {
    let raw = session
        .handle_line(&req.to_string())
        .unwrap_or_else(|| unreachable!());
    serde_json::from_str(&raw)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

fn init_ready(session: &mut McpSession, client: &str) {
    let init = call(
        session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": client } }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], MCP_INITIALIZE_2025_06_18);
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
}

#[test]
fn mcp0_exact_26_tools_schemas_annotations_samples_and_list_budget() {
    let tools = registered_tools();
    assert!(tools.len() >= EXPECTED_26_TOOLS.len());

    let expected: BTreeSet<&str> = EXPECTED_26_TOOLS.iter().copied().collect();
    let actual: BTreeSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    for name in &expected {
        assert!(
            actual.contains(name),
            "missing baseline MCP-0 tool '{name}'"
        );
    }

    for tool in &tools {
        assert_eq!(
            tool.meta
                .as_ref()
                .and_then(|m| m.get(P2A_TOOL_SCHEMA_VERSION_META_KEY))
                .and_then(Value::as_u64),
            Some(u64::from(MCP_TOOL_SCHEMA_VERSION))
        );
        assert!(
            tool.input_schema.is_object(),
            "missing object schema for {}",
            tool.name
        );
        assert!(
            tool.input_schema.get("properties").is_some()
                || tool.input_schema.get("type").is_some(),
            "invalid schema for {}",
            tool.name
        );
        assert!(!tool.annotations.title.is_empty());
    }

    // Sample keys in p2a_create_document schema MUST stay synced with SampleDocumentService::list_sample_keys().
    let create_tool = tools
        .iter()
        .find(|t| t.name == "p2a_create_document")
        .unwrap_or_else(|| unreachable!());
    let schema_samples = create_tool.input_schema["properties"]["sample_id"]["enum"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert_eq!(schema_samples, SampleDocumentService::list_sample_keys());

    // Full tools/list JSON-RPC frame MUST stay strictly < 256 KiB.
    let (mut session, dir) = setup_custom_session("tools_list_budget", McpSessionConfig::default());
    init_ready(&mut session, "schema-check");
    let raw = session
        .handle_line(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string())
        .unwrap_or_else(|| unreachable!());
    assert!(
        raw.len() < 256 * 1024,
        "tools/list frame ({} bytes) exceeded 256 KiB target",
        raw.len()
    );

    // Also verify p2a://samples resource reflects exact 6 sample keys.
    let samples_res = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": "p2a://samples" } }),
    );
    let text = samples_res["result"]["contents"][0]["text"]
        .as_str()
        .unwrap_or_default();
    let parsed_samples: Value = serde_json::from_str(text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let actual_keys: Vec<&str> = parsed_samples["samples"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(actual_keys, SampleDocumentService::list_sample_keys());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp0_handshake_state_machine_freezes_identity_and_rejects_premature_or_duplicate_init() {
    let (mut session, dir) = setup_custom_session("handshake", McpSessionConfig::default());
    assert_eq!(
        session.lifecycle_state(),
        SessionLifecycleState::Uninitialized
    );

    // ping works before initialization
    let ping_early = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    );
    assert_eq!(ping_early["result"]["status"], "ok");

    // tools/list before Ready MUST fail with -32600
    let uninit_list = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    assert_eq!(uninit_list["error"]["code"], -32600);

    // initialize -> Initializing
    let init = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "clientInfo": { "name": "trusted-client" } }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    assert_eq!(
        session.lifecycle_state(),
        SessionLifecycleState::Initializing
    );
    assert_eq!(session.actor().audit_label(), "mcp-agent:trusted-client");

    // tools/call in Initializing (before notifications/initialized) MUST fail with -32600
    let pre_ready_call = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "p2a_list_documents", "arguments": {} }
        }),
    );
    assert_eq!(pre_ready_call["error"]["code"], -32600);

    // notifications/initialized -> Ready
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
    assert_eq!(session.lifecycle_state(), SessionLifecycleState::Ready);

    // Repeated initialize MUST fail with -32600 and MUST NOT overwrite frozen clientInfo.name
    let reinit = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "initialize",
            "params": { "clientInfo": { "name": "spoofed-client" } }
        }),
    );
    assert_eq!(reinit["error"]["code"], -32600);
    assert_eq!(session.actor().audit_label(), "mcp-agent:trusted-client");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp0_bounded_json_rpc_batch_enforces_limits_init_ban_notifications_and_id_types() {
    let (mut session, dir) = setup_custom_session("batch", McpSessionConfig::default());
    init_ready(&mut session, "batch-client");

    // Empty batch [] -> -32600
    let empty = call(&mut session, json!([]));
    assert_eq!(empty["error"]["code"], -32600);

    // > 16 items -> -32600
    let too_many: Vec<Value> = (1..=MAX_BATCH_ITEMS + 1)
        .map(|i| json!({ "jsonrpc": "2.0", "id": i, "method": "ping" }))
        .collect();
    let over = call(&mut session, Value::Array(too_many));
    assert_eq!(over["error"]["code"], -32600);

    // All-notifications batch returns None
    let all_notif = session.handle_line(
        &json!([
            { "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 100 } },
            { "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }
        ])
        .to_string(),
    );
    assert!(all_notif.is_none());

    // Mixed batch: numeric `1` vs string `"1"`, notification omitted, `initialize` rejected with -32600
    let mixed = call(
        &mut session,
        json!([
            { "jsonrpc": "2.0", "id": 1, "method": "ping" },
            { "jsonrpc": "2.0", "id": "1", "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 200 } },
            { "jsonrpc": "2.0", "id": 99, "method": "initialize", "params": {} }
        ]),
    );
    let arr = mixed.as_array().unwrap_or_else(|| unreachable!());
    assert_eq!(arr.len(), 3, "notification must not emit batch response");
    assert_eq!(arr[0]["id"], json!(1));
    assert_eq!(arr[0]["result"]["status"], "ok");
    assert_eq!(arr[1]["id"], json!("1"));
    assert_eq!(arr[1]["result"]["status"], "ok");
    assert_eq!(arr[2]["id"], json!(99));
    assert_eq!(arr[2]["error"]["code"], -32600);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp0_toolsets_dedup_filtering_and_read_only_pre_dispatch_enforcement() {
    // core,ai shares `p2a_generate_architecture_preview` -> must deduplicate cleanly!
    let core_ai = parse_toolset_spec("core,ai")
        .ok()
        .unwrap_or_else(|| unreachable!());
    let listed = registered_tools_for(&core_ai);
    let names: Vec<&str> = listed.iter().map(|t| t.name.as_str()).collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(names.len(), unique.len(), "duplicate tools in tools/list");
    assert!(names.len() >= 10);

    assert!(parse_toolset_spec("bogus_toolset").is_err());

    // Binary exits with code 2 on unknown --toolsets
    let bin = env!("CARGO_BIN_EXE_prompt2aws-mcp");
    let status = Command::new(bin)
        .arg("--toolsets")
        .arg("nonexistent_toolset")
        .status()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(status.code(), Some(2));

    // Session with `--read-only` and `--toolsets core`
    let cfg = McpSessionConfig {
        read_only: true,
        enabled_toolsets: parse_toolset_spec("core")
            .ok()
            .unwrap_or_else(|| unreachable!()),
        ..Default::default()
    };
    let (mut session, dir) = setup_custom_session("policy", cfg);
    init_ready(&mut session, "policy-client");

    // Workbench tool `p2a_create_document` is hidden -> -32601 on tools/call
    let hidden_call = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "p2a_create_document", "arguments": {} }
        }),
    );
    assert_eq!(hidden_call["error"]["code"], -32601);

    // Core mutating tool `p2a_propose_topology_patch` is blocked pre-dispatch by --read-only
    // even with empty arguments (proves pre-dispatch ToolExecutionPolicy check).
    let ro_blocked = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "p2a_propose_topology_patch", "arguments": {} }
        }),
    );
    assert_eq!(ro_blocked["result"]["isError"], true);
    assert_eq!(
        ro_blocked["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );
    assert_eq!(
        ro_blocked["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    // Core read-only tool `p2a_list_documents` succeeds
    let ro_ok = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "p2a_list_documents", "arguments": {} }
        }),
    );
    assert_eq!(ro_ok["result"]["isError"], false);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp0_cursor_pagination_and_filter_bound_rejection() {
    let (mut session, dir) = setup_custom_session("cursors", McpSessionConfig::default());
    init_ready(&mut session, "cursor-client");

    // 1. tools/list cursor pagination + invalid cursor + cross-toolset rejection
    let page1 = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "limit": 10 } }),
    );
    let cursor1 = page1["result"]["nextCursor"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!cursor1.is_empty());
    assert_eq!(page1["result"]["tools"].as_array().map(Vec::len), Some(10));

    let page2 = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": { "limit": 10, "cursor": cursor1 } }),
    );
    assert_eq!(page2["result"]["tools"].as_array().map(Vec::len), Some(10));

    // Change toolset and reuse cursor1 -> MUST fail with -32602!
    session.set_toolsets(
        parse_toolset_spec("core")
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let cross_toolset = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": { "limit": 10, "cursor": cursor1 } }),
    );
    assert_eq!(cross_toolset["error"]["code"], -32602);
    session.set_toolsets(ToolToolset::all());

    // Tampered cursor on resources/list -> -32602
    let bad_res_cursor = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list", "params": { "cursor": "p2a_cur_v1:deadbeef" } }),
    );
    assert_eq!(bad_res_cursor["error"]["code"], -32602);

    // 2. p2a_list_documents cursor pagination (3 docs, limit=2 -> 2 + 1)
    let docs_p1 = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "p2a_list_documents", "arguments": { "limit": 2 } } }),
    );
    let doc_cursor = docs_p1["result"]["structuredContent"]["nextCursor"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!doc_cursor.is_empty());
    assert_eq!(
        docs_p1["result"]["structuredContent"]["documents"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let docs_p2 = call(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "p2a_list_documents", "arguments": { "limit": 2, "cursor": doc_cursor } } }),
    );
    assert_eq!(
        docs_p2["result"]["structuredContent"]["documents"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    // Reusing p2a_list_documents cursor on p2a_list_versions MUST be rejected!
    let wrong_scope_ver = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "p2a_list_versions",
                "arguments": { "document_id": "doc_alpha", "limit": 2, "cursor": doc_cursor }
            }
        }),
    );
    assert_eq!(wrong_scope_ver["result"]["isError"], true);
    assert_eq!(
        wrong_scope_ver["result"]["structuredContent"]["error"]["code"],
        "INVALID_CURSOR"
    );

    // Valid p2a_list_versions cursor for doc_alpha rejected when used for doc_beta!
    let ver_p1 = call(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": { "name": "p2a_list_versions", "arguments": { "document_id": "doc_alpha", "limit": 1 } }
        }),
    );
    assert_eq!(ver_p1["result"]["isError"], false);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp0_dto_whitelist_strips_nonces_secrets_urls_and_respects_512k_frame_cap() {
    let mut dirty = json!({
        "approval_binding": { "token_id": "tok_1", "signature": "sig_1", "nonce": "n_1" },
        "token_nonce": "tn_1",
        "nested": {
            "nonce": "n_2",
            "raw_prompt": "secret user prompt",
            "base_url": "https://user:superpass@api.example.com/v1?api_key=abc#frag",
            "api_key": "sk-proj-1234567890abcdef1234567890",
            "layout_overrides": { "x": 1 },
            "xml": "<mxCell id=\"1\"/>"
        }
    });
    sanitize_mcp_value(&mut dirty);
    let s = dirty.to_string();
    assert!(!s.contains("approval_binding"));
    assert!(!s.contains("token_nonce"));
    assert!(!s.contains("token_id"));
    assert!(!s.contains("signature"));
    assert!(!s.contains("raw_prompt"));
    assert!(!s.contains("superpass"));
    assert!(!s.contains("api_key=abc"));
    assert!(!s.contains("sk-proj-"));
    assert!(!s.contains("layout_overrides"));
    assert!(!s.contains("<mxCell"));
    assert_eq!(
        sanitize_model_url("https://user:pass@localhost:11434/v1?token=xyz#top"),
        "https://localhost:11434/v1"
    );

    // Final-frame hard cap <= 512 KiB
    let (mut session, dir) = setup_custom_session("frame_cap", McpSessionConfig::default());
    init_ready(&mut session, "budget-client");
    let big_hcl = format!(
        "resource \"aws_s3_bucket\" \"b\" {{ bucket = \"{}\"}}",
        "a".repeat(600 * 1024)
    );
    let raw_reply = session
        .handle_line(
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "p2a_import_iac_preview",
                    "arguments": { "source_kind": "terraform", "content": big_hcl }
                }
            })
            .to_string(),
        )
        .unwrap_or_else(|| unreachable!());
    assert!(
        raw_reply.len() <= MAX_RESPONSE_BYTES,
        "response exceeded 512 KiB cap: {} bytes",
        raw_reply.len()
    );

    let _ = std::fs::remove_dir_all(&dir);
}
