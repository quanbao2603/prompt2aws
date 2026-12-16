//! Real child-process `stdio` E2E test harness for `prompt2aws-mcp` (`MCP-0`).
//!
//! Spawns the compiled `prompt2aws-mcp` binary over `stdin`/`stdout` pipes to verify:
//! 1. Strict newline-delimited JSON-RPC 2.0 framing (`stdout` has ZERO stray logs).
//! 2. All 26 versioned tools (`x-p2a-schema-version = 1`, `x-p2a-result-version = 2`).
//! 3. Persistent SQLite proposals survive MCP process restarts and block token replay across restarts.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use p2a_application::{DecideMcpProposalRequest, McpProposalDecision, McpProposalDecisionOutcome};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use prompt2aws_mcp::MCP_RESULT_VERSION;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn run_mcp_session_script(
    workspace: &Path,
    db_path: &Path,
    requests: &[Value],
) -> (Vec<Value>, String) {
    run_mcp_session_with_watchdog(workspace, db_path, requests, Duration::from_secs(30))
}

fn run_mcp_session_with_watchdog(
    workspace: &Path,
    db_path: &Path,
    requests: &[Value],
    timeout: Duration,
) -> (Vec<Value>, String) {
    let bin = env!("CARGO_BIN_EXE_prompt2aws-mcp");
    let mut child = Command::new(bin)
        .arg("--workspace")
        .arg(workspace)
        .arg("--db")
        .arg(db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut stdin = child.stdin.take().unwrap_or_else(|| unreachable!());
    let stdout = child.stdout.take().unwrap_or_else(|| unreachable!());
    let stderr = child.stderr.take().unwrap_or_else(|| unreachable!());

    let (line_tx, line_rx) = mpsc::channel();
    let stdout_thread = std::thread::spawn(move || {
        for line_res in BufReader::new(stdout).lines() {
            let line = line_res.ok().unwrap_or_else(|| unreachable!());
            if line.trim().is_empty() {
                continue;
            }
            // Every single line on stdout MUST be valid JSON-RPC 2.0.
            let parsed: Value = serde_json::from_str(&line)
                .ok()
                .unwrap_or_else(|| unreachable!());
            assert_eq!(parsed["jsonrpc"], "2.0");
            let _ = line_tx.send(parsed);
        }
    });

    let (err_tx, err_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stderr_text = String::new();
        for l in BufReader::new(stderr).lines().map_while(Result::ok) {
            stderr_text.push_str(&l);
            stderr_text.push('\n');
        }
        let _ = err_tx.send(stderr_text);
    });

    let mut responses = Vec::new();
    for req in requests {
        let line = req.to_string();
        assert!(writeln!(stdin, "{line}").is_ok());
        assert!(stdin.flush().is_ok());
        if req.get("id").is_some() {
            let outcome = line_rx.recv_timeout(timeout);
            if outcome.is_err() {
                let _ = child.kill();
                let _ = child.wait();
                assert!(
                    outcome.is_ok(),
                    "prompt2aws-mcp stdio session timed out after {}s waiting for reply to {}",
                    timeout.as_secs(),
                    req
                );
            }
            responses.push(outcome.ok().unwrap_or_else(|| unreachable!()));
        }
    }
    drop(stdin);

    let _ = stdout_thread.join();
    while let Ok(extra) = line_rx.try_recv() {
        responses.push(extra);
    }

    let stderr_text = err_rx
        .recv_timeout(timeout)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let status = child.wait().ok().unwrap_or_else(|| unreachable!());
    assert!(
        status.success(),
        "prompt2aws-mcp exited with {status}; stderr={stderr_text}"
    );
    (responses, stderr_text)
}

fn init_notif() -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
}

#[test]
fn stdio_e2e_15_tools_workbench_and_cross_restart_proposal_replay_guard() {
    let root = std::env::temp_dir().join(format!("p2a_mcp_stdio_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let ws_dir = root.join("workspace");
    let db_path = root.join("state.sqlite");
    let _ = std::fs::create_dir_all(&ws_dir);

    // ── Process #1: initialize, list 26 tools, create sample, run all 6 workbench tools ──
    let proc1_reqs = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "cursor-e2e" } }
        }),
        init_notif(),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "p2a_create_document",
                "arguments": {
                    "document_id": "e2e_aws_doc",
                    "sample_id": "aws_workload_discovery"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_layout_summary",
                "arguments": { "document_id": "e2e_aws_doc" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_terraform",
                "arguments": { "document_id": "e2e_aws_doc" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "p2a_estimate_pricing",
                "arguments": { "document_id": "e2e_aws_doc" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "p2a_run_simulation",
                "arguments": { "document_id": "e2e_aws_doc", "seed": 7, "initial_requests": 80, "max_events": 5000 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": { "target": "mock", "region": "us-east-1" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "e2e_aws_doc" } }
        }),
    ];

    let (resps1, stderr1) = run_mcp_session_script(&ws_dir, &db_path, &proc1_reqs);
    assert_eq!(resps1.len(), 9);
    assert!(stderr1.contains("stdio transport ready"));

    assert!(resps1[1]["result"]["tools"]
        .as_array()
        .is_some_and(|a| a.len() >= 26));
    assert_eq!(
        resps1[2]["result"]["structuredContent"]["status"],
        "created"
    );
    assert_eq!(
        resps1[3]["result"]["structuredContent"]["validation_errors"],
        0
    );
    assert_eq!(
        resps1[4]["result"]["structuredContent"]["requires_approval"],
        true
    );
    assert!(
        resps1[5]["result"]["structuredContent"]["pricing"]["total_monthly_usd_est"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0
    );
    assert_eq!(
        resps1[6]["result"]["structuredContent"]["simulation"]["metrics"]["seed"],
        7
    );
    assert_eq!(
        resps1[7]["result"]["structuredContent"]["requires_approval"],
        true
    );

    let topo_fp = resps1[8]["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!topo_fp.is_empty());

    // ── Process #2: Propose a topology patch & shut down cleanly ──
    let patch_json = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp,
        "summary": "Rename CloudFront via stdio E2E",
        "source": { "actor": { "mcp_agent": "cursor-e2e" }, "request_id": "e2e-req-1" },
        "operations": [{
            "op": "update_node",
            "id": "cloudfront",
            "changes": { "label": "Global Edge CDN" }
        }]
    })
    .to_string();

    let (resps2, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "cursor-e2e" } }
            }),
            init_notif(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "p2a_propose_topology_patch",
                    "arguments": { "document_id": "e2e_aws_doc", "patch_json": patch_json }
                }
            }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }),
        ],
    );
    let sc2 = &resps2[1]["result"]["structuredContent"];
    assert_eq!(sc2["status"], "pending_approval");
    assert_eq!(sc2["requires_human_approval"], true);
    assert!(sc2.get("approval_token").is_none());
    assert!(sc2.get("token_id").is_none());
    assert!(!resps2[1].to_string().contains("signature"));
    let proposal_id = sc2["proposal_id"].as_str().unwrap_or_default().to_string();
    assert!(!proposal_id.is_empty());

    // ── Process #3a (AFTER RESTART, BEFORE HUMAN APPROVAL): Self-approval MUST FAIL! ──
    let (resps3a, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "cursor-e2e" } }
            }),
            init_notif(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "p2a_commit_proposal",
                    "arguments": {
                        "document_id": "e2e_aws_doc",
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0
                    }
                }
            }),
        ],
    );
    assert_eq!(resps3a[1]["result"]["isError"], true);
    assert_eq!(
        resps3a[1]["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );

    // ── Human approves persisted proposal via shared workspace DB ──
    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws_dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let run = container
        .services
        .proposal_workflow()
        .get_run(&proposal_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run.status, "pending_approval");
    let token_id = run.artifact["approval_binding"]["token_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let orig_sig = run.artifact["approval_binding"]["signature"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!token_id.is_empty());
    assert!(!orig_sig.is_empty());

    // Tamper signature across restart -> MUST be rejected (proves !from_same_process bypass is gone!).
    let mut tampered_run = run.clone();
    tampered_run.run_id = format!("{proposal_id}_forged");
    tampered_run.status = "approved_by_human".to_string();
    tampered_run.artifact["approval_binding"]["signature"] = Value::String("aa".repeat(32));
    assert!(container
        .services
        .proposal_workflow()
        .save_run(&tampered_run)
        .is_ok());

    let (resps_forged, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "cursor-e2e" } }
            }),
            init_notif(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "p2a_commit_proposal",
                    "arguments": {
                        "document_id": "e2e_aws_doc",
                        "proposal_id": tampered_run.run_id,
                        "expected_document_revision": 0,
                        "approval_token_id": token_id
                    }
                }
            }),
        ],
    );
    assert_eq!(resps_forged[1]["result"]["isError"], true);
    assert_eq!(
        resps_forged[1]["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_010);

    // Mark authentic proposal approved_by_human via human reviewer CAS!
    let marked = container
        .services
        .proposal_workflow()
        .decide_mcp_proposal(DecideMcpProposalRequest {
            document_id: "e2e_aws_doc".to_string(),
            proposal_id: proposal_id.clone(),
            decision: McpProposalDecision::MarkApproved {
                nonce: "e2e-human-nonce-1".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            now_epoch_secs: now,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    let McpProposalDecisionOutcome::MarkedApproved {
        approval_token_id: token_id,
        ..
    } = marked
    else {
        unreachable!();
    };
    drop(container);

    // ── Process #3b (AFTER RESTART + HUMAN APPROVAL): Commit succeeds once, replay fails! ──
    let (resps3, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "clientInfo": { "name": "cursor-e2e" } }
            }),
            init_notif(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "p2a_commit_proposal",
                    "arguments": {
                        "document_id": "e2e_aws_doc",
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "approval_token_id": token_id
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "p2a_commit_proposal",
                    "arguments": {
                        "document_id": "e2e_aws_doc",
                        "proposal_id": proposal_id,
                        "expected_document_revision": 1,
                        "approval_token_id": token_id
                    }
                }
            }),
        ],
    );

    assert_eq!(resps3[1]["result"]["isError"], false);
    assert_eq!(resps3[1]["result"]["structuredContent"]["committed"], true);
    assert_eq!(
        resps3[1]["result"]["structuredContent"]["document"]["document_revision"],
        1
    );
    assert_eq!(resps3[2]["result"]["isError"], true);
    assert_eq!(
        resps3[2]["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stdio_e2e_protocol_replay_fixture_and_stale_cas_conflict() {
    let root = std::env::temp_dir().join(format!("p2a_mcp_protocol_replay_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let ws_dir = root.join("workspace");
    let db_path = root.join("replay.sqlite");
    let _ = std::fs::create_dir_all(&ws_dir);

    let fixture = include_str!("../../../fixtures/mcp/protocol-replay.jsonl");
    let requests: Vec<Value> = fixture
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l)
                .ok()
                .unwrap_or_else(|| unreachable!())
        })
        .collect();

    // Notifications produce no JSON-RPC response; 6 requests have `id` -> expect 6 responses.
    let (resps, _) = run_mcp_session_script(&ws_dir, &db_path, &requests);
    assert_eq!(resps.len(), 6);
    assert_eq!(resps[0]["result"]["protocolVersion"], "2025-03-26");
    assert!(resps[1]["result"]["tools"]
        .as_array()
        .is_some_and(|a| a.len() >= 26));
    assert!(
        resps[2]["result"].get("structuredContent").is_none(),
        "legacy 2025-03-26 must omit structuredContent"
    );
    let legacy_created: Value = serde_json::from_str(
        resps[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("{}"),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(legacy_created["status"], "created");
    assert!(resps[3]["result"]["resources"].is_array());
    assert!(resps[4]["result"]["contents"].is_array());
    assert!(resps[5].get("result").is_some());

    // Now test stale CAS conflict.
    let (topo_resps, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"cline-compat"}}}),
            init_notif(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"p2a_get_topology","arguments":{"document_id":"replay_doc"}}}),
        ],
    );
    let topo_fp = topo_resps[1]["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let page_id = topo_resps[1]["result"]["structuredContent"]["page_id"]
        .as_str()
        .unwrap_or("page_main")
        .to_string();
    let patch_json = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": topo_fp,
        "summary": "Rename API node",
        "source": { "actor": { "mcp_agent": "cline-compat" }, "request_id": "cas-1" },
        "operations": [{
            "op": "update_node",
            "id": "apigw",
            "changes": { "label": "Renamed API Gateway" }
        }]
    })
    .to_string();

    let (prop_resps, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"cline-compat"}}}),
            init_notif(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"p2a_propose_topology_patch","arguments":{"document_id":"replay_doc","patch_json":patch_json}}}),
        ],
    );
    let prop_sc = &prop_resps[1]["result"]["structuredContent"];
    assert_eq!(prop_sc["status"], "pending_approval");
    assert!(prop_sc.get("approval_token").is_none());
    let proposal_id = prop_sc["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let container = AppContainer::build(AppContainerConfig::from_p2a_config(P2aConfig {
        workspace_dir: ws_dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    let run = container
        .services
        .proposal_workflow()
        .get_run(&proposal_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    let _orig_token_id = run.artifact["approval_binding"]["token_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let now2 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_020);
    let marked = container
        .services
        .proposal_workflow()
        .decide_mcp_proposal(DecideMcpProposalRequest {
            document_id: "replay_doc".to_string(),
            proposal_id: proposal_id.clone(),
            decision: McpProposalDecision::MarkApproved {
                nonce: "e2e-human-nonce-2".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            now_epoch_secs: now2,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    let McpProposalDecisionOutcome::MarkedApproved {
        approval_token_id: token_id,
        ..
    } = marked
    else {
        unreachable!();
    };
    drop(container);

    // Commit with wrong/stale expected_document_revision (99 != 0) MUST fail with error!
    let (stale_resps, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"cline-compat"}}}),
            init_notif(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"p2a_commit_proposal","arguments":{"document_id":"replay_doc","proposal_id":proposal_id,"expected_document_revision":99,"approval_token_id":token_id}}}),
        ],
    );
    assert_eq!(stale_resps[1]["result"]["isError"], true);
    assert_eq!(
        stale_resps[1]["result"]["structuredContent"]["error"]["legacy_rpc_code"],
        -32009
    );

    // ECA-7 stdio E2E verification
    let (eca_resps, _) = run_mcp_session_script(
        &ws_dir,
        &db_path,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"eca-e2e"}}}),
            init_notif(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"p2a_review_architecture","arguments":{"document_id":"replay_doc","monthly_budget_usd":100.0}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"p2a_validate_iac","arguments":{"document_id":"replay_doc"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"p2a_import_iac_preview","arguments":{"source_kind":"terraform","content":"resource \"aws_s3_bucket\" \"logs\" { bucket = \"my-logs\" }"}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"p2a_compare_sources","arguments":{"document_id":"replay_doc","source_kind":"terraform","content":"resource \"aws_s3_bucket\" \"logs\" { bucket = \"my-logs\" }"}}}),
        ],
    );
    assert!(eca_resps[1]["result"]["structuredContent"]["bundle"]["review"]["findings"].is_array());
    assert_eq!(
        eca_resps[2]["result"]["structuredContent"]["report"]["valid"],
        true
    );
    assert_eq!(
        eca_resps[3]["result"]["structuredContent"]["requires_approval"],
        true
    );
    assert_eq!(
        eca_resps[4]["result"]["structuredContent"]["requires_approval"],
        true
    );

    if let Some(autofix_fid) = eca_resps[1]["result"]["structuredContent"]["bundle"]["review"]
        ["findings"]
        .as_array()
        .and_then(|arr| arr.iter().find(|f| f["autofix_available"] == true))
        .and_then(|f| f["finding_id"].as_str())
    {
        let (af_resps, _) = run_mcp_session_script(
            &ws_dir,
            &db_path,
            &[
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"eca-e2e"}}}),
                init_notif(),
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"p2a_preview_finding_autofix","arguments":{"document_id":"replay_doc","finding_id":autofix_fid}}}),
            ],
        );
        let af_sc = &af_resps[1]["result"]["structuredContent"];
        assert_eq!(af_sc["requires_approval"], true);
        assert_eq!(af_sc["committed"], false);
        assert!(af_sc.get("approval_token").is_none());
        assert!(!af_resps[1].to_string().contains("\"signature\""));
    }

    let _ = std::fs::remove_dir_all(&root);
}

struct MiniStackLoopbackGuard {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for MiniStackLoopbackGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn try_start_ministack_loopback_4566() -> Option<MiniStackLoopbackGuard> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:4566").ok()?;
    if std_listener.set_nonblocking(true).is_err() {
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
            .unwrap_or_else(|| unreachable!());
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(std_listener)
                .ok()
                .unwrap_or_else(|| unreachable!());
            while !stop_flag.load(Ordering::Relaxed) {
                let accepted =
                    tokio::time::timeout(Duration::from_millis(50), listener.accept()).await;
                let Ok(Ok((mut socket, _peer))) = accepted else {
                    continue;
                };
                tokio::spawn(async move {
                    let mut buf = [0_u8; 1024];
                    let n = tokio::time::timeout(Duration::from_millis(200), socket.read(&mut buf))
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    let body = if req.contains("DescribeVpcs") {
                        r#"{"Vpcs":[{"VpcId":"vpc-mcp-loopback"}]}"#
                    } else {
                        "{}"
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
    });
    Some(MiniStackLoopbackGuard {
        stop,
        handle: Some(handle),
    })
}

#[test]
fn stdio_e2e_ministack_live_discover_preview_completes_under_watchdog() {
    let root = std::env::temp_dir().join(format!("p2a_mcp_ministack_stdio_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let ws_dir = root.join("workspace");
    let db_path = root.join("ministack.sqlite");
    let _ = std::fs::create_dir_all(&ws_dir);

    let loopback_guard = try_start_ministack_loopback_4566();
    let reqs = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "stdio-async-e2e" } }
        }),
        init_notif(),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "p2a_discover_preview",
                "arguments": {
                    "target": "ministack-live",
                    "region": "us-east-1",
                    "ministack_endpoint": "http://127.0.0.1:4566"
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }),
    ];

    let (resps, _stderr) =
        run_mcp_session_with_watchdog(&ws_dir, &db_path, &reqs, Duration::from_secs(10));
    assert_eq!(resps.len(), 3);

    if loopback_guard.is_some() {
        assert_eq!(
            resps[1]["result"]["isError"], false,
            "p2a_discover_preview against loopback 127.0.0.1:4566 failed: {}",
            resps[1]
        );
        let sc = &resps[1]["result"]["structuredContent"];
        assert_eq!(sc["requires_approval"], true);
        assert!(sc["containers"].as_u64().unwrap_or(0) >= 1);
    } else {
        assert!(resps[1].get("result").is_some() || resps[1].get("error").is_some());
    }
    assert_eq!(resps[2]["result"]["status"], "shutdown");

    let _ = std::fs::remove_dir_all(&root);
}
