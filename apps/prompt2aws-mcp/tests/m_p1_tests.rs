//! Comprehensive integration tests for `M2B-MCP-P1` (`M-P1-1` through `M-P1-4`).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_application::{
    AppServices, DecideProposalCasRequest, McpProposalDecision, McpProposalDecisionOutcome,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::ApprovalActor;
use p2a_schema::parse_yaml;
use prompt2aws_mcp::protocol::META_SUBSCRIPTION_ID_KEY;
use prompt2aws_mcp::{
    registered_tools, run_transport_with_io, ExportWriteFn, McpHttpBridge, McpHttpConfig,
    McpHttpRequest, McpHttpResponse, McpSession, McpSessionConfig, McpTransportConfig,
    MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION,
    META_PROTOCOL_VERSION_KEY, P2A_TOOL_SCHEMA_VERSION_META_KEY,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("p2a_mp1_{label}_{}_{nanos}", std::process::id()))
}

fn setup_session(
    label: &str,
    proto_ver: &str,
) -> Result<(McpSession, Arc<AppServices>, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir(label);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let mut session = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);

    let init = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": proto_ver, "clientInfo": { "name": "mp1-tester" } }
        }),
    )?;
    assert_eq!(init["result"]["protocolVersion"], proto_ver);
    assert!(session
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string()
        )
        .is_none());
    Ok((session, services, dir))
}

fn call_json(session: &mut McpSession, req: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let raw = session
        .handle_line(&req.to_string())
        .ok_or("expected JSON-RPC response")?;
    Ok(serde_json::from_str(&raw)?)
}

fn seed_golden_doc(
    services: &Arc<AppServices>,
    id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = id.to_string();
    services.save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed golden",
        None,
        1_700_000_000,
    )?;
    Ok(())
}

fn schema_contains_key(val: &Value, needle: &str) -> bool {
    match val {
        Value::Object(map) => {
            if map.contains_key(needle) {
                return true;
            }
            map.values().any(|v| schema_contains_key(v, needle))
        }
        Value::Array(arr) => arr.iter().any(|v| schema_contains_key(v, needle)),
        _ => false,
    }
}

#[test]
fn mp1_1_schemas_enums_patch_xor_and_era_dual_payloads() -> TestResult {
    // 1. All 44 tools: clean schema metadata, enums, no `$schema` / `runtime_runs` / `SQLite` leaks.
    let tools = registered_tools();
    assert_eq!(tools.len(), 44);
    for t in &tools {
        assert_eq!(
            t.meta
                .as_ref()
                .and_then(|m| m.get(P2A_TOOL_SCHEMA_VERSION_META_KEY))
                .and_then(Value::as_u64),
            Some(1)
        );
        assert!(t.output_schema.is_some(), "{} missing outputSchema", t.name);
        assert!(!schema_contains_key(&t.input_schema, "$schema"));
        let out_s = t.output_schema.as_ref().ok_or("outputSchema")?;
        assert!(!schema_contains_key(out_s, "$schema"));
        let desc_lower = t.description.to_ascii_lowercase();
        assert!(!desc_lower.contains("sqlite"), "{}", t.name);
        assert!(!desc_lower.contains("runtime_runs"), "{}", t.name);
    }

    // 2. Structured `patch` vs `patch_json` XOR + `p2a://schemas/topology-patch` resource.
    let (mut session, services, dir) = setup_session("mp1_1", MCP_INITIALIZE_2025_06_18)?;
    seed_golden_doc(&services, "doc-patch")?;

    let schema_res = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "resources/read",
            "params": { "uri": "p2a://schemas/topology-patch" }
        }),
    )?;
    let schema_text = schema_res["result"]["contents"][0]["text"]
        .as_str()
        .ok_or("missing patch schema text")?;
    let schema_json: Value = serde_json::from_str(schema_text)?;
    assert_eq!(schema_json["schema_uri"], "p2a://schemas/topology-patch");
    assert!(schema_json["examples"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));

    let topo = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "doc-patch" } }
        }),
    )?;
    // Initialize20250618 emits concise <= 1 KiB content[0].text + full structuredContent
    let summary_text = topo["result"]["content"][0]["text"]
        .as_str()
        .ok_or("summary text")?;
    assert!(summary_text.len() <= 1024);
    let page_id = topo["result"]["structuredContent"]["page_id"]
        .as_str()
        .ok_or("page_id")?
        .to_string();
    let fp = topo["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .ok_or("fp")?
        .to_string();

    let patch_obj = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": fp,
        "summary": "Add SQS queue",
        "source": { "actor": { "mcp_agent": "mp1-tester" }, "request_id": "mp1-req-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "mp1_sqs",
                "kind": "service",
                "label": "MP1 Queue",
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
    });

    // Rejects both patch and patch_json
    let both_err = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": {
                    "document_id": "doc-patch",
                    "patch": patch_obj,
                    "patch_json": "{}"
                }
            }
        }),
    )?;
    assert_eq!(both_err["result"]["isError"], true);
    assert_eq!(
        both_err["result"]["structuredContent"]["error"]["recovery"]["suggested_tool"],
        "resources/read"
    );

    // Rejects coordinates on structured `patch` with WIRE_FIREWALL_REJECTED + recovery
    let fw_err = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": {
                    "document_id": "doc-patch",
                    "patch": {
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": page_id,
                        "base_topology_fingerprint": fp,
                        "summary": "Bad x",
                        "source": { "actor": { "mcp_agent": "mp1-tester" }, "request_id": "mp1-bad" },
                        "operations": [],
                        "x": 100
                    }
                }
            }
        }),
    )?;
    assert_eq!(fw_err["result"]["isError"], true);
    assert_eq!(
        fw_err["result"]["structuredContent"]["error"]["code"],
        "WIRE_FIREWALL_REJECTED"
    );
    assert_eq!(
        fw_err["result"]["structuredContent"]["error"]["recovery"]["suggested_tool"],
        "resources/read"
    );

    // Accepts structured `patch` and populates guardrail cost_delta & budget fields
    let prop_ok = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": { "document_id": "doc-patch", "patch": patch_obj }
            }
        }),
    )?;
    assert_eq!(prop_ok["result"]["isError"], false, "{prop_ok}");
    let sc = &prop_ok["result"]["structuredContent"];
    assert_eq!(sc["status"], "pending_approval");
    assert!(sc["cost_delta"].is_object());
    assert!(sc["guardrail_findings_count"].is_u64());
    assert_eq!(sc["monthly_budget_enforced"], false);

    // Backward-compatible case/dash aliases accepted on typed enums
    let alias_drawio = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-patch",
                    "format": "drawio-xml",
                    "theme": "AWS_OFFICIAL",
                    "out_relative_path": "exports/alias.drawio"
                }
            }
        }),
    )?;
    assert_eq!(alias_drawio["result"]["isError"], false, "{alias_drawio}");

    let alias_mermaid = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-patch",
                    "format": "mermaid",
                    "theme": "AWS_OFFICIAL",
                    "edge_routing": "smooth-step",
                    "out_relative_path": "exports/alias.mmd"
                }
            }
        }),
    )?;
    // mermaid only accepts orthogonal edge_routing -> UNSUPPORTED_OPTION (proving smooth-step alias parsed!)
    assert_eq!(alias_mermaid["result"]["isError"], true);
    assert_eq!(
        alias_mermaid["result"]["structuredContent"]["error"]["code"],
        "UNSUPPORTED_OPTION"
    );

    // Legacy 2025-03-26 omits structuredContent and writes full JSON in content[0].text
    let (mut leg_session, leg_svc, leg_dir) = setup_session("mp1_1_leg", MCP_PROTOCOL_VERSION)?;
    seed_golden_doc(&leg_svc, "doc-leg")?;
    let leg_res = call_json(
        &mut leg_session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "doc-leg" } }
        }),
    )?;
    assert!(leg_res["result"].get("structuredContent").is_none());
    let leg_body: Value = serde_json::from_str(
        leg_res["result"]["content"][0]["text"]
            .as_str()
            .ok_or("legacy text")?,
    )?;
    assert_eq!(leg_body["document_id"], "doc-leg");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&leg_dir);
    Ok(())
}

#[test]
fn mp1_2_approval_loop_recovery_and_restore_by_proposal_id() -> TestResult {
    let (mut session, services, dir) = setup_session("mp1_2", MCP_INITIALIZE_2025_06_18)?;
    seed_golden_doc(&services, "doc-loop")?;

    // 1. Invalid enum argument returns `isError: true` (INVALID_TOOL_ARGUMENTS), NOT JSON-RPC -32602.
    let bad_arg = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "doc-loop", "section": "invalid_enum" }
            }
        }),
    )?;
    assert!(bad_arg.get("error").is_none());
    assert_eq!(bad_arg["result"]["isError"], true);
    assert_eq!(
        bad_arg["result"]["structuredContent"]["error"]["code"],
        "INVALID_TOOL_ARGUMENTS"
    );
    assert!(bad_arg["result"]["structuredContent"]["error"]["recovery"]["hint"].is_string());

    // 2. PAGE_NOT_FOUND includes available_page_ids recovery; PATH_POLICY_BLOCKED includes allowed_export_globs.
    let missing_page = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_get_topology",
                "arguments": { "document_id": "doc-loop", "page_id": "nope_page" }
            }
        }),
    )?;
    assert_eq!(
        missing_page["result"]["structuredContent"]["error"]["code"],
        "PAGE_NOT_FOUND"
    );
    assert!(
        missing_page["result"]["structuredContent"]["error"]["recovery"]["context"]
            ["available_page_ids"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );

    let bad_path = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-loop",
                    "format": "svg",
                    "out_relative_path": "../secret.svg"
                }
            }
        }),
    )?;
    assert_eq!(
        bad_path["result"]["structuredContent"]["error"]["code"],
        "PATH_TRAVERSAL_BLOCKED"
    );
    assert_eq!(
        bad_path["result"]["structuredContent"]["error"]["recovery"]["suggested_tool"],
        "resources/read"
    );

    // 3. Create page proposal -> inspect candidate via p2a_review_architecture & p2a_estimate_pricing(proposal_id)
    let page_prop = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "doc-loop",
                    "action": "add",
                    "page_id": "page_dr",
                    "page_name": "Disaster Recovery",
                    "direction": "TB"
                }
            }
        }),
    )?;
    let prop_id = page_prop["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("prop_id")?
        .to_string();

    let rev_cand = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "proposal_id": prop_id, "monthly_budget_usd": 500.0 }
            }
        }),
    )?;
    assert_eq!(rev_cand["result"]["isError"], false, "{rev_cand}");
    assert_eq!(
        rev_cand["result"]["structuredContent"]["proposal_id"],
        prop_id
    );
    assert_eq!(
        rev_cand["result"]["structuredContent"]["effective_monthly_budget_usd"],
        500.0
    );
    assert_eq!(
        rev_cand["result"]["structuredContent"]["monthly_budget_enforced"],
        false
    );

    let price_cand = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "p2a_estimate_pricing",
                "arguments": { "proposal_id": prop_id, "monthly_budget_usd": 100.0 }
            }
        }),
    )?;
    assert_eq!(price_cand["result"]["isError"], false, "{price_cand}");
    assert_eq!(
        price_cand["result"]["structuredContent"]["proposal_id"],
        prop_id
    );
    assert_eq!(
        price_cand["result"]["structuredContent"]["effective_monthly_budget_usd"],
        100.0
    );

    // 4. Approve via `--mark-only` style human decision -> commit -> second commit returns PROPOSAL_ALREADY_COMMITTED with context!
    let dec = services.decide_proposal_cas(DecideProposalCasRequest {
        proposal_id: prop_id.clone(),
        document_id: Some("doc-loop".to_string()),
        expected_document_revision: Some(0),
        expected_state_revision: Some(0),
        decision: McpProposalDecision::MarkApproved {
            nonce: "human-nonce-loop-1".to_string(),
        },
        reviewer_actor: ApprovalActor::WebUser,
        now_epoch_secs: now_secs(),
    })?;
    assert!(matches!(
        dec,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));

    let commit_ok = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "doc-loop",
                    "proposal_id": prop_id,
                    "expected_document_revision": 0
                }
            }
        }),
    )?;
    assert_eq!(commit_ok["result"]["isError"], false, "{commit_ok}");

    let commit_twice = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "doc-loop",
                    "proposal_id": prop_id,
                    "expected_document_revision": 1
                }
            }
        }),
    )?;
    assert_eq!(commit_twice["result"]["isError"], true);
    assert_eq!(
        commit_twice["result"]["structuredContent"]["error"]["code"],
        "PROPOSAL_ALREADY_COMMITTED"
    );
    assert_eq!(
        commit_twice["result"]["structuredContent"]["error"]["recovery"]["suggested_tool"],
        "p2a_get_proposal"
    );

    // 5. Restore request workflow: pending_approval blocked (Zero Self-Approval), wrong kind hint on p2a_commit_proposal, then approve & execute via proposal_id!
    let vers = services.workspace().list_versions("doc-loop")?;
    let v0_id = vers
        .iter()
        .find(|v| v.document_revision == 0)
        .ok_or("v0")?
        .version_id
        .clone();
    let req_rst = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "doc-loop",
                    "version_id": v0_id,
                    "expected_document_revision": 1
                }
            }
        }),
    )?;
    let rst_pid = req_rst["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("rst_pid")?
        .to_string();

    // Wrong tool: p2a_commit_proposal on mcp_restore_request hints p2a_request_restore_version
    let wrong_tool = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "doc-loop",
                    "proposal_id": rst_pid,
                    "expected_document_revision": 1
                }
            }
        }),
    )?;
    assert_eq!(
        wrong_tool["result"]["structuredContent"]["error"]["code"],
        "UNSUPPORTED_PROPOSAL_KIND"
    );
    assert_eq!(
        wrong_tool["result"]["structuredContent"]["error"]["recovery"]["suggested_tool"],
        "p2a_request_restore_version"
    );

    // Zero Self-Approval: executing pending_approval restore by proposal_id fails cleanly
    let self_exec = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "doc-loop",
                    "proposal_id": rst_pid,
                    "expected_document_revision": 1
                }
            }
        }),
    )?;
    assert_eq!(self_exec["result"]["isError"], true);
    assert!(
        self_exec["result"]["structuredContent"]["error"]["recovery"]["context"]["review_handoff"]
            .is_object()
    );

    // Human approves restore -> agent executes via proposal_id without approval_token_id!
    services.decide_proposal_cas(DecideProposalCasRequest {
        proposal_id: rst_pid.clone(),
        document_id: Some("doc-loop".to_string()),
        expected_document_revision: Some(1),
        expected_state_revision: Some(0),
        decision: McpProposalDecision::MarkApproved {
            nonce: "human-nonce-rst-1".to_string(),
        },
        reviewer_actor: ApprovalActor::WebUser,
        now_epoch_secs: now_secs(),
    })?;
    let rst_exec = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "doc-loop",
                    "proposal_id": rst_pid,
                    "expected_document_revision": 1
                }
            }
        }),
    )?;
    assert_eq!(rst_exec["result"]["isError"], false, "{rst_exec}");
    assert_eq!(
        rst_exec["result"]["structuredContent"]["status"],
        "restored"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn mp1_3_budget_tightening_policy_resource_hot_reload_and_latch() -> TestResult {
    let dir = unique_temp_dir("mp1_3");
    let _ = std::fs::remove_dir_all(&dir);
    let p2a_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&p2a_dir)?;
    let policy_path = p2a_dir.join("mcp-policy.yaml");
    std::fs::write(
        &policy_path,
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 250.0\nmcp:\n  denied_tools:\n    - p2a_estimate_pricing\n",
    )?;

    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    seed_golden_doc(&services, "doc-pol")?;
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let loaded = prompt2aws_mcp::load_workspace_policy(&dir)?;
    let mut session = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir)
    .with_workspace_policy(loaded.as_ref())?;

    let _ = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": "mp1-3" } }
        }),
    )?;
    let _ = session.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );

    // 1. Policy budget ceiling tightens (never widens above 250.0)
    let widen_req = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_review_architecture",
                "arguments": { "document_id": "doc-pol", "monthly_budget_usd": 1000.0 }
            }
        }),
    )?;
    assert_eq!(
        widen_req["result"]["structuredContent"]["effective_monthly_budget_usd"],
        250.0
    );

    // 2. Denied tool `p2a_estimate_pricing` blocks `p2a://documents/doc-pol/pricing` with -32003 POLICY_DENIED
    let denied_pricing_res = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "p2a://documents/doc-pol/pricing" }
        }),
    )?;
    assert_eq!(denied_pricing_res["error"]["code"], -32003);

    // 3. `p2a://policy` exposes active policy diagnostics
    let pol_res = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "resources/read",
            "params": { "uri": "p2a://policy" }
        }),
    )?;
    let pol_json: Value = serde_json::from_str(
        pol_res["result"]["contents"][0]["text"]
            .as_str()
            .ok_or("policy text")?,
    )?;
    assert_eq!(pol_json["policy_status"], "active");
    assert_eq!(pol_json["configured_monthly_budget_usd"], 250.0);

    // 4. Deleting `.prompt2aws/mcp-policy.yaml` after active load latches failed_closed (never widens!)
    std::fs::remove_file(&policy_path)?;
    let after_del_tools = call_json(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list" }),
    )?;
    assert_eq!(
        after_del_tools["result"]["tools"].as_array().map(Vec::len),
        Some(0)
    );
    let pol_after_del = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "resources/read",
            "params": { "uri": "p2a://policy" }
        }),
    )?;
    let pol_del_json: Value = serde_json::from_str(
        pol_after_del["result"]["contents"][0]["text"]
            .as_str()
            .ok_or("policy text")?,
    )?;
    assert_eq!(pol_del_json["failed_closed"], true);
    assert_eq!(pol_del_json["policy_latched"], true);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn mp1_3_and_4_policy_hot_reload_notif_and_doc_decoupled_from_proposals() -> TestResult {
    let dir = unique_temp_dir("mp1_4_subs");
    let _ = std::fs::remove_dir_all(&dir);
    let p2a_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&p2a_dir)?;
    let policy_path = p2a_dir.join("mcp-policy.yaml");
    std::fs::write(&policy_path, "schema_version: 1\n")?;

    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    seed_golden_doc(&services, "doc-subs")?;
    let ws = container.workspace_fs.clone();
    let writer: ExportWriteFn =
        Arc::new(move |rel, bytes| ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string()));
    let loaded = prompt2aws_mcp::load_workspace_policy(&dir)?;
    let session = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir)
    .with_workspace_policy(loaded.as_ref())?;
    let shared = session.shared_state();

    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (out_tx, out_rx) = std::sync::mpsc::channel::<String>();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let transport = rt.spawn(run_transport_with_io(
        Arc::clone(&shared),
        McpTransportConfig {
            max_active: 2,
            deadline_secs: 15,
            graceful_drain_ms: 500,
        },
        move || StdReader::new(in_rx),
        StdWriter(out_tx),
        false,
    ));

    let send = |v: Value| {
        let mut b = v.to_string().into_bytes();
        b.push(b'\n');
        let _ = in_tx.send(b);
    };
    let modern_meta = || {
        json!({
            META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientInfo": { "name": "mp1-4-client" }
        })
    };

    // Subscriber 10: toolsListChanged + DocumentResource
    send(json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "subscriptions/listen",
        "params": {
            "_meta": modern_meta(),
            "notifications": {
                "toolsListChanged": true,
                "resourceSubscriptions": ["p2a://documents/doc-subs/topology"]
            }
        }
    }));
    // Subscriber 11: resourcesListChanged ONLY (no toolsListChanged!)
    send(json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "subscriptions/listen",
        "params": {
            "_meta": modern_meta(),
            "notifications": { "resourcesListChanged": true }
        }
    }));

    let mut acks = 0;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while acks < 2 && std::time::Instant::now() < deadline {
        if let Ok(line) = out_rx.recv_timeout(Duration::from_millis(200)) {
            let v: Value = serde_json::from_str(&line)?;
            if v["method"] == "notifications/subscriptions/acknowledged" {
                acks += 1;
            }
        }
    }
    assert_eq!(acks, 2);

    // 1. Hot-reload policy to deny a tool -> trigger tools/list -> Subscriber 10 gets tools/list_changed, Subscriber 11 does NOT!
    std::fs::write(
        &policy_path,
        "schema_version: 1\nmcp:\n  denied_tools:\n    - p2a_list_audit_events\n    - p2a_estimate_pricing\n",
    )?;
    send(json!({
        "jsonrpc": "2.0",
        "id": 12,
        "method": "tools/list",
        "params": { "_meta": modern_meta() }
    }));

    let mut saw_tools_lc_10 = false;
    let mut saw_tools_lc_11 = false;
    let mut saw_tools_reply = false;
    let t0 = std::time::Instant::now();
    while (!saw_tools_lc_10 || !saw_tools_reply) && t0.elapsed() < Duration::from_secs(3) {
        if let Ok(line) = out_rx.recv_timeout(Duration::from_millis(150)) {
            let v: Value = serde_json::from_str(&line)?;
            if v["id"] == 12 {
                saw_tools_reply = true;
            } else if v["method"] == "notifications/tools/list_changed" {
                if v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 10 {
                    saw_tools_lc_10 = true;
                }
                if v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 11 {
                    saw_tools_lc_11 = true;
                }
            }
        }
    }
    assert!(
        saw_tools_lc_10,
        "toolsListChanged subscriber must receive list_changed"
    );
    assert!(
        !saw_tools_lc_11,
        "non-toolsListChanged subscriber must NOT receive list_changed"
    );

    // 2. Creating a proposal MUST fire resources/list_changed (id=11) and MUST NOT fire resources/updated on DocumentResource (id=10)!
    send(json!({
        "jsonrpc": "2.0",
        "id": 13,
        "method": "tools/call",
        "params": {
            "_meta": modern_meta(),
            "name": "p2a_request_delete_document",
            "arguments": { "document_id": "doc-subs", "expected_document_revision": 0 }
        }
    }));

    let mut saw_list_changed = false;
    let mut saw_doc_updated = false;
    let t1 = std::time::Instant::now();
    while t1.elapsed() < Duration::from_millis(1_100) {
        if let Ok(line) = out_rx.recv_timeout(Duration::from_millis(150)) {
            let v: Value = serde_json::from_str(&line)?;
            if v["method"] == "notifications/resources/list_changed"
                && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 11
            {
                saw_list_changed = true;
            }
            if v["method"] == "notifications/resources/updated"
                && v["params"]["uri"] == "p2a://documents/doc-subs/topology"
            {
                saw_doc_updated = true;
            }
        }
    }
    assert!(saw_list_changed);
    assert!(
        !saw_doc_updated,
        "DocumentResource must stay decoupled from changed_proposals"
    );

    // Verify HTTP bridge subscriptions/listen also enforces denied_tools resource visibility (`-32003`)
    let http_cfg = McpHttpConfig::new(&dir);
    let bridge = McpHttpBridge::new(
        Arc::clone(&services),
        Arc::new(|_, _| Err("ro".into())),
        http_cfg,
    )?;
    let sub_req = McpHttpRequest {
        body: json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "subscriptions/listen",
            "params": {
                "_meta": modern_meta(),
                "notifications": { "resourceSubscriptions": ["p2a://documents/doc-subs/topology"] }
            }
        })
        .to_string()
        .into_bytes(),
        content_type: Some("application/json".to_string()),
        accept: Some("text/event-stream".to_string()),
        mcp_protocol_version: Some(MCP_MODERN_PROTOCOL_VERSION.to_string()),
        mcp_method: Some("subscriptions/listen".to_string()),
        mcp_name: None,
        mcp_session_id: None,
        client_label: Some("http-test".to_string()),
    };
    let res = rt
        .block_on(bridge.handle_post(sub_req, Arc::new(Default::default())))
        .map_err(|e| format!("{e:?}"))?;
    assert!(matches!(res, McpHttpResponse::SseStream(_)));

    let denied_sub_req = McpHttpRequest {
        body: json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "subscriptions/listen",
            "params": {
                "_meta": modern_meta(),
                "notifications": { "resourceSubscriptions": ["p2a://documents/doc-subs/pricing"] }
            }
        })
        .to_string()
        .into_bytes(),
        content_type: Some("application/json".to_string()),
        accept: Some("text/event-stream".to_string()),
        mcp_protocol_version: Some(MCP_MODERN_PROTOCOL_VERSION.to_string()),
        mcp_method: Some("subscriptions/listen".to_string()),
        mcp_name: None,
        mcp_session_id: None,
        client_label: Some("http-test".to_string()),
    };
    let denied_res = rt
        .block_on(bridge.handle_post(denied_sub_req, Arc::new(Default::default())))
        .map_err(|e| format!("{e:?}"))?;
    match denied_res {
        McpHttpResponse::Json(v) => assert_eq!(v["error"]["code"], -32003),
        other => return Err(format!("expected -32003 Json rejection, got {other:?}").into()),
    }
    rt.block_on(bridge.shutdown_and_await());

    drop(in_tx);
    let _ = rt.block_on(transport);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

struct StdReader {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}
impl StdReader {
    fn new(rx: std::sync::mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}
impl std::io::Read for StdReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::BufRead as _;
        let avail = self.fill_buf()?;
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.consume(n);
        Ok(n)
    }
}
impl std::io::BufRead for StdReader {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(&[]),
            }
        }
        Ok(&self.buf[self.pos..])
    }
    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.buf.len());
    }
}

struct StdWriter(std::sync::mpsc::Sender<String>);
impl std::io::Write for StdWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let s = String::from_utf8_lossy(data);
        for line in s.lines() {
            if !line.trim().is_empty() {
                let _ = self.0.send(line.to_string());
            }
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
