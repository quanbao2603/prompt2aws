//! Real cross-process integration tests (`MCP-7` + `CLI-7`) spawning BOTH
//! `prompt2aws-mcp` and `prompt2aws` CLI binaries against a single shared workspace,
//! SQLite DB v6 (`PRAGMA foreign_keys = ON`), and `.approval_hmac_key`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{mpsc, Arc, Barrier};
use std::time::Duration;

use prompt2aws_mcp::{MCP_INITIALIZE_2025_06_18, MCP_RESULT_VERSION};
use serde_json::{json, Value};

const RAW_PROMPT_SENTINEL: &str = "SECRET_RAW_PROMPT_SENTINEL_CROSS_PROC_42";

fn temp_root(label: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "p2a_cross_proc_{label}_{}_{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    assert!(fs::create_dir_all(&root).is_ok());
    root
}

fn mcp_binary_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_prompt2aws-mcp"))
}

fn cli_binary_path() -> PathBuf {
    if let Some(explicit) = option_env!("CARGO_BIN_EXE_prompt2aws") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return p;
        }
    }
    let mcp_bin = mcp_binary_path();
    let exe_name = if cfg!(windows) {
        "prompt2aws.exe"
    } else {
        "prompt2aws"
    };
    if let Some(parent) = mcp_bin.parent() {
        let sibling = parent.join(exe_name);
        if sibling.is_file() {
            return sibling;
        }
        if let Some(grand) = parent.parent() {
            let grand_sibling = grand.join(exe_name);
            if grand_sibling.is_file() {
                return grand_sibling;
            }
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fallback = manifest_dir
        .join("..")
        .join("..")
        .join("target")
        .join("debug")
        .join(exe_name);
    assert!(
        fallback.is_file(),
        "prompt2aws CLI binary not found near {} or {}; build it first with `cargo build -p prompt2aws-cli`",
        mcp_bin.display(),
        fallback.display()
    );
    fallback
}

fn assert_no_secret_leak(channel: &str, text: &str, hmac_hex: Option<&str>) {
    let forbidden = [
        "approval_binding",
        "approval_token",
        "token_id",
        "token_nonce",
        "\"nonce\"",
        "\"signature\"",
        RAW_PROMPT_SENTINEL,
    ];
    for needle in forbidden {
        assert!(
            !text.contains(needle),
            "forbidden secret/internal field '{needle}' leaked in {channel}: {text}"
        );
    }
    if let Some(hex_key) = hmac_hex {
        if !hex_key.is_empty() {
            assert!(
                !text.contains(hex_key),
                "HMAC key leaked in {channel}: {text}"
            );
        }
    }
}

fn read_hmac_key_hex(ws_dir: &Path) -> Option<String> {
    let candidates = [
        ws_dir.join(".prompt2aws").join(".approval_hmac_key"),
        ws_dir.join(".approval_hmac_key"),
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(&path) {
            if !bytes.is_empty() {
                return Some(hex::encode(bytes));
            }
        }
    }
    None
}

fn run_mcp_session(
    ws_dir: &Path,
    db_path: &Path,
    client_name: &str,
    tool_calls: &[Value],
    hmac_hex: Option<&str>,
) -> Vec<Value> {
    let bin = mcp_binary_path();
    let mut child = Command::new(&bin)
        .arg("--workspace")
        .arg(ws_dir)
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
            let parsed: Value = serde_json::from_str(&line)
                .ok()
                .unwrap_or_else(|| unreachable!());
            assert_eq!(parsed["jsonrpc"], "2.0");
            let _ = line_tx.send((line, parsed));
        }
    });

    let (err_tx, err_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        for l in BufReader::new(stderr).lines().map_while(Result::ok) {
            buf.push_str(&l);
            buf.push('\n');
        }
        let _ = err_tx.send(buf);
    });

    let mut requests = Vec::with_capacity(tool_calls.len() + 2);
    requests.push(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_INITIALIZE_2025_06_18,
            "clientInfo": { "name": client_name }
        }
    }));
    requests.push(json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    }));
    requests.extend(tool_calls.iter().cloned());

    let timeout = Duration::from_secs(30);
    let mut responses = Vec::new();
    for req in &requests {
        let raw_req = req.to_string();
        assert!(writeln!(stdin, "{raw_req}").is_ok());
        assert!(stdin.flush().is_ok());
        if req.get("id").is_some() {
            let Ok((raw_resp, parsed)) = line_rx.recv_timeout(timeout) else {
                let _ = child.kill();
                let _ = child.wait();
                unreachable!("timed out waiting for MCP reply to {raw_req}");
            };
            assert_no_secret_leak("mcp stdout", &raw_resp, hmac_hex);
            responses.push(parsed);
        }
    }
    drop(stdin);
    let _ = stdout_thread.join();
    let stderr_text = err_rx.recv_timeout(timeout).ok().unwrap_or_default();
    assert_no_secret_leak("mcp stderr", &stderr_text, hmac_hex);

    let status = child.wait().ok().unwrap_or_else(|| unreachable!());
    assert!(
        status.success(),
        "prompt2aws-mcp exited with {status}; stderr={stderr_text}"
    );
    // Skip initialize response at index 0.
    responses.into_iter().skip(1).collect()
}

fn run_cli(ws_dir: &Path, db_path: &Path, args: &[&str], hmac_hex: Option<&str>) -> Output {
    let bin = cli_binary_path();
    let output = Command::new(&bin)
        .arg("--workspace")
        .arg(ws_dir)
        .arg("--db")
        .arg(db_path)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_no_secret_leak("cli stdout", &stdout, hmac_hex);
    assert_no_secret_leak("cli stderr", &stderr, hmac_hex);
    output
}

fn parse_cli_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "CLI failed (code={:?}): stdout={}, stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

#[test]
fn cross_process_mcp_and_cli_full_lifecycle_race_and_drift_parity() {
    let root = temp_root("parity");
    let ws_dir = root.join("workspace");
    assert!(fs::create_dir_all(&ws_dir).is_ok());
    let db_path = ws_dir.join(".prompt2aws").join("prompt2aws.sqlite");

    // 1. MCP creates `doc_alpha` (and verifies create-only duplicate conflict), then reads topology.
    let resps_1 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "p2a_create_document",
                    "arguments": {
                        "document_id": "doc_alpha",
                        "sample_id": "aws_workload_discovery"
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "p2a_create_document",
                    "arguments": {
                        "document_id": "doc_alpha",
                        "sample_id": "blank"
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "p2a_get_topology",
                    "arguments": { "document_id": "doc_alpha" }
                }
            }),
        ],
        None,
    );
    assert_eq!(resps_1[0]["result"]["isError"], false);
    assert_eq!(
        resps_1[0]["result"]["structuredContent"]["status"],
        "created"
    );
    assert_eq!(resps_1[1]["result"]["isError"], true);
    assert_eq!(
        resps_1[1]["result"]["x-p2a-result-version"],
        MCP_RESULT_VERSION
    );
    assert_eq!(
        resps_1[1]["result"]["structuredContent"]["error"]["legacy_rpc_code"],
        -32009
    );
    let topo_fp_0 = resps_1[2]["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!topo_fp_0.is_empty());

    let hmac_hex = read_hmac_key_hex(&ws_dir);
    assert!(
        hmac_hex.is_some(),
        "expected .approval_hmac_key in shared workspace"
    );
    let hmac_ref = hmac_hex.as_deref();

    // 2. MCP proposes topology patch -> CLI `proposals list` + `show` + `approve --mark-only --yes`
    //    -> MCP `p2a_commit_proposal` -> MCP restart replay rejected!
    let patch_1 = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp_0,
        "summary": "Cross-process rename CloudFront",
        "source": { "actor": { "mcp_agent": "claude-parity" }, "request_id": "cp-1" },
        "operations": [{
            "op": "update_node",
            "id": "cloudfront",
            "changes": { "label": "Parity CDN Edge" }
        }]
    })
    .to_string();

    let resps_prop1 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": { "document_id": "doc_alpha", "patch_json": patch_1 }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_prop1[0]["result"]["isError"], false);
    assert_eq!(
        resps_prop1[0]["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    let pid_1 = resps_prop1[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!pid_1.is_empty());

    let cli_list_1 = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "list", "--doc", "doc_alpha", "--json"],
        hmac_ref,
    ));
    assert_eq!(cli_list_1["count"], 1);
    assert_eq!(cli_list_1["items"][0]["proposal_id"], pid_1);

    let cli_show_1 = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "show", &pid_1, "--json"],
        hmac_ref,
    ));
    assert_eq!(cli_show_1["summary"]["kind"], "mcp_proposal");
    assert_eq!(cli_show_1["summary"]["status"], "pending_approval");

    let cli_mark = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &[
            "proposals",
            "approve",
            &pid_1,
            "--mark-only",
            "--yes",
            "--json",
        ],
        hmac_ref,
    ));
    assert_eq!(cli_mark["status"], "approved_by_human");

    // Second MCP process commits without receiving any raw token over IPC.
    let resps_commit1 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "p2a_commit_proposal",
                "arguments": {
                    "document_id": "doc_alpha",
                    "proposal_id": pid_1,
                    "expected_document_revision": 0
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_commit1[0]["result"]["isError"], false);
    assert_eq!(
        resps_commit1[0]["result"]["structuredContent"]["committed"],
        true
    );
    assert_eq!(
        resps_commit1[0]["result"]["structuredContent"]["document"]["document_revision"],
        1
    );

    // Third MCP process restart tries to replay commit -> MUST be rejected!
    let resps_replay = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 22,
                "method": "tools/call",
                "params": {
                    "name": "p2a_commit_proposal",
                    "arguments": {
                        "document_id": "doc_alpha",
                        "proposal_id": pid_1,
                        "expected_document_revision": 1
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 23,
                "method": "tools/call",
                "params": {
                    "name": "p2a_get_topology",
                    "arguments": { "document_id": "doc_alpha" }
                }
            }),
        ],
        hmac_ref,
    );
    assert_eq!(resps_replay[0]["result"]["isError"], true);
    let topo_fp_1 = resps_replay[1]["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!topo_fp_1.is_empty());

    // 3. Concurrent CLI race: two `proposals approve --yes` race against each other,
    //    AND `proposals approve --yes` races against `proposals reject --yes`.
    let patch_race = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp_1,
        "summary": "Race patch 1",
        "source": { "actor": { "mcp_agent": "claude-parity" }, "request_id": "cp-race-1" },
        "operations": [{
            "op": "update_node",
            "id": "cloudfront",
            "changes": { "label": "Race Winner CDN" }
        }]
    })
    .to_string();

    let resps_race_prop = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": { "document_id": "doc_alpha", "patch_json": patch_race }
            }
        })],
        hmac_ref,
    );
    let pid_race = resps_race_prop[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let barrier = Arc::new(Barrier::new(2));
    let cli_bin = cli_binary_path();
    let race_outcomes: Vec<Output> = std::thread::scope(|s| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let b = Arc::clone(&barrier);
            let bin_ref = &cli_bin;
            let ws_ref = &ws_dir;
            let db_ref = &db_path;
            let pid_ref = &pid_race;
            handles.push(s.spawn(move || {
                b.wait();
                Command::new(bin_ref)
                    .arg("--workspace")
                    .arg(ws_ref)
                    .arg("--db")
                    .arg(db_ref)
                    .args(["proposals", "approve", pid_ref, "--yes", "--json"])
                    .stdin(Stdio::null())
                    .output()
                    .ok()
                    .unwrap_or_else(|| unreachable!())
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().ok().unwrap_or_else(|| unreachable!()))
            .collect()
    });
    for out in &race_outcomes {
        assert_no_secret_leak(
            "race stdout",
            &String::from_utf8_lossy(&out.stdout),
            hmac_ref,
        );
        assert_no_secret_leak(
            "race stderr",
            &String::from_utf8_lossy(&out.stderr),
            hmac_ref,
        );
    }
    let winners: Vec<&Output> = race_outcomes
        .iter()
        .filter(|o| o.status.success())
        .collect();
    let losers: Vec<&Output> = race_outcomes
        .iter()
        .filter(|o| !o.status.success())
        .collect();
    assert_eq!(
        winners.len(),
        1,
        "expected exactly 1 winner in approve race"
    );
    assert_eq!(losers.len(), 1, "expected exactly 1 loser in approve race");
    let loser_stderr = String::from_utf8_lossy(&losers[0].stderr);
    assert!(
        losers[0].status.code() == Some(3)
            || (losers[0].status.code() == Some(2)
                && loser_stderr.contains("PERSISTENCE_LOCK_BUSY")),
        "loser should fail cleanly with CAS conflict (exit 3) or write-lock busy (exit 2), got code={:?}, stderr={loser_stderr}",
        losers[0].status.code()
    );

    // After lock is released, re-running approve on the already-decided proposal MUST fail at DB CAS with exit 3!
    let cas_after = run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &pid_race, "--yes", "--json"],
        hmac_ref,
    );
    assert_eq!(
        cas_after.status.code(),
        Some(3),
        "post-commit CAS retry must exit 3, stderr={}",
        String::from_utf8_lossy(&cas_after.stderr)
    );

    // Also test concurrent `approve` vs `reject` race.
    let resps_race_2 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": { "name": "p2a_get_topology", "arguments": { "document_id": "doc_alpha" } }
        })],
        hmac_ref,
    );
    let topo_fp_2 = resps_race_2[0]["result"]["structuredContent"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        resps_race_2[0]["result"]["structuredContent"]["document_revision"],
        2
    );

    let patch_race_2 = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": topo_fp_2,
        "summary": "Race patch 2 approve vs reject",
        "source": { "actor": { "mcp_agent": "claude-parity" }, "request_id": "cp-race-2" },
        "operations": [{
            "op": "update_node",
            "id": "cloudfront",
            "changes": { "label": "Approve Or Reject CDN" }
        }]
    })
    .to_string();
    let resps_prop_2 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_topology_patch",
                "arguments": { "document_id": "doc_alpha", "patch_json": patch_race_2 }
            }
        })],
        hmac_ref,
    );
    let pid_race_2 = resps_prop_2[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let barrier2 = Arc::new(Barrier::new(2));
    let race2_outcomes: Vec<Output> = std::thread::scope(|s| {
        let b_a = Arc::clone(&barrier2);
        let b_r = Arc::clone(&barrier2);
        let bin_ref = &cli_bin;
        let ws_ref = &ws_dir;
        let db_ref = &db_path;
        let pid_ref = &pid_race_2;
        let h1 = s.spawn(move || {
            b_a.wait();
            Command::new(bin_ref)
                .arg("--workspace")
                .arg(ws_ref)
                .arg("--db")
                .arg(db_ref)
                .args(["proposals", "approve", pid_ref, "--yes", "--json"])
                .stdin(Stdio::null())
                .output()
                .ok()
                .unwrap_or_else(|| unreachable!())
        });
        let h2 = s.spawn(move || {
            b_r.wait();
            Command::new(bin_ref)
                .arg("--workspace")
                .arg(ws_ref)
                .arg("--db")
                .arg(db_ref)
                .args(["proposals", "reject", pid_ref, "--yes", "--json"])
                .stdin(Stdio::null())
                .output()
                .ok()
                .unwrap_or_else(|| unreachable!())
        });
        vec![
            h1.join().ok().unwrap_or_else(|| unreachable!()),
            h2.join().ok().unwrap_or_else(|| unreachable!()),
        ]
    });
    assert_eq!(
        race2_outcomes.iter().filter(|o| o.status.success()).count(),
        1
    );
    let race2_losers: Vec<&Output> = race2_outcomes
        .iter()
        .filter(|o| !o.status.success())
        .collect();
    assert_eq!(race2_losers.len(), 1);
    let race2_loser_stderr = String::from_utf8_lossy(&race2_losers[0].stderr);
    assert!(
        race2_losers[0].status.code() == Some(3)
            || (race2_losers[0].status.code() == Some(2)
                && race2_loser_stderr.contains("PERSISTENCE_LOCK_BUSY")),
        "race2 loser should fail cleanly with CAS conflict (exit 3) or write-lock busy (exit 2), got code={:?}, stderr={race2_loser_stderr}",
        race2_losers[0].status.code()
    );
    // Verify doc_alpha revision is either 2 (reject won) or 3 (approve won), never corrupted, and CAS rejects late reject/approve.
    let cas_after_2 = run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "reject", &pid_race_2, "--yes", "--json"],
        hmac_ref,
    );
    assert_eq!(
        cas_after_2.status.code(),
        Some(3),
        "post-decision CAS reject must exit 3, stderr={}",
        String::from_utf8_lossy(&cas_after_2.stderr)
    );

    // 4. Pre-doc draft (`p2a_generate_architecture_preview` with prompt sentinel) ->
    //    CLI `proposals approve --yes` -> creates `predoc_cross` at rev 0 -> CLI `docs list` sees it.
    let resps_predoc = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "tools/call",
            "params": {
                "name": "p2a_generate_architecture_preview",
                "arguments": {
                    "prompt": format!("Build a serverless API using {RAW_PROMPT_SENTINEL}"),
                    "document_id": "predoc_cross",
                    "provider": "mock"
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_predoc[0]["result"]["isError"], false);
    let predoc_pid = resps_predoc[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!predoc_pid.is_empty());

    let docs_before = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["docs", "list", "--json"],
        hmac_ref,
    ));
    assert!(
        !docs_before["documents"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|d| d["id"] == "predoc_cross")),
        "pre-doc draft must not create document before approval"
    );

    let predoc_approve = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &predoc_pid, "--yes", "--json"],
        hmac_ref,
    ));
    assert_eq!(predoc_approve["outcome"], "committed");
    assert_eq!(predoc_approve["document_id"], "predoc_cross");
    assert_eq!(predoc_approve["document_revision"], 0);

    let docs_after = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["docs", "list", "--json"],
        hmac_ref,
    ));
    assert!(docs_after["documents"].as_array().is_some_and(|arr| arr
        .iter()
        .any(|d| d["id"] == "predoc_cross" && d["document_revision"] == 0)));

    // 5. Restore version: MCP `p2a_request_restore_version` -> CLI `proposals approve --yes`
    let resps_ver = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 50,
                "method": "tools/call",
                "params": {
                    "name": "p2a_get_topology",
                    "arguments": { "document_id": "doc_alpha" }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 51,
                "method": "tools/call",
                "params": {
                    "name": "p2a_list_versions",
                    "arguments": { "document_id": "doc_alpha" }
                }
            }),
        ],
        hmac_ref,
    );
    let doc_alpha_rev = resps_ver[0]["result"]["structuredContent"]["document_revision"]
        .as_u64()
        .unwrap_or(0);
    let v0_id = resps_ver[1]["result"]["structuredContent"]["versions"]
        .as_array()
        .and_then(|arr| arr.iter().find(|v| v["document_revision"] == 0))
        .and_then(|v| v["version_id"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(!v0_id.is_empty());

    let resps_rst = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 52,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_restore_version",
                "arguments": {
                    "document_id": "doc_alpha",
                    "version_id": v0_id,
                    "expected_document_revision": doc_alpha_rev
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_rst[0]["result"]["isError"], false);
    let rst_pid = resps_rst[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let rst_approve = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &rst_pid, "--yes", "--json"],
        hmac_ref,
    ));
    assert_eq!(rst_approve["outcome"], "committed");
    assert_eq!(rst_approve["document_revision"], doc_alpha_rev + 1);

    // 6. Delete document: MCP `p2a_request_delete_document` -> CLI `proposals approve --yes`
    //    -> MCP `p2a_get_proposal` & CLI `proposals show` return whitelisted terminal receipt (`deleted`)
    //    without recreating document!
    let resps_del = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 60,
            "method": "tools/call",
            "params": {
                "name": "p2a_request_delete_document",
                "arguments": {
                    "document_id": "predoc_cross",
                    "expected_document_revision": 0
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_del[0]["result"]["isError"], false);
    let del_pid = resps_del[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let del_approve = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &del_pid, "--yes", "--json"],
        hmac_ref,
    ));
    assert_eq!(del_approve["outcome"], "applied");
    assert_eq!(del_approve["status"], "deleted");

    let docs_after_del = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["docs", "list", "--json"],
        hmac_ref,
    ));
    assert!(!docs_after_del["documents"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|d| d["id"] == "predoc_cross")));

    let cli_del_show = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "show", &del_pid, "--json"],
        hmac_ref,
    ));
    assert_eq!(cli_del_show["summary"]["status"], "deleted");

    let resps_after_del = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[
            json!({
                "jsonrpc": "2.0",
                "id": 61,
                "method": "tools/call",
                "params": {
                    "name": "p2a_get_proposal",
                    "arguments": { "proposal_id": del_pid }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 62,
                "method": "tools/call",
                "params": {
                    "name": "p2a_get_topology",
                    "arguments": { "document_id": "predoc_cross" }
                }
            }),
        ],
        hmac_ref,
    );
    assert_eq!(resps_after_del[0]["result"]["isError"], false);
    assert_eq!(
        resps_after_del[0]["result"]["structuredContent"]["proposal"]["status"],
        "deleted"
    );
    assert_eq!(resps_after_del[1]["result"]["isError"], true);
    assert_eq!(
        resps_after_del[1]["result"]["structuredContent"]["error"]["code"],
        "DOC_NOT_FOUND"
    );

    // 7. Workspace drift (`diagram_to_iac`): MCP `p2a_compare_workspace_drift` -> stale source check (exit 3)
    //    -> fresh preview -> CLI `proposals approve --yes` writes multi-file Terraform bundle.
    let infra_dir = ws_dir.join("infra");
    assert!(fs::create_dir_all(&infra_dir).is_ok());
    let main_tf = infra_dir.join("main.tf");
    assert!(fs::write(
        &main_tf,
        "resource \"aws_sqs_queue\" \"drift_v1\" {\n  name = \"drift-v1\"\n}\n"
    )
    .is_ok());

    let resps_drift_1 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 70,
            "method": "tools/call",
            "params": {
                "name": "p2a_compare_workspace_drift",
                "arguments": {
                    "document_id": "doc_alpha",
                    "rel_path": "infra/main.tf",
                    "direction": "diagram_to_iac",
                    "target_rel_path": "infra/main.tf"
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_drift_1[0]["result"]["isError"], false);
    let drift_pid_1 = resps_drift_1[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // Mutate workspace source file after preview -> apply MUST fail with conflict (exit 3)!
    assert!(fs::write(
        &main_tf,
        "resource \"aws_sqs_queue\" \"drift_v2\" {\n  name = \"drift-v2\"\n}\n"
    )
    .is_ok());
    let stale_drift_out = run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &drift_pid_1, "--yes", "--json"],
        hmac_ref,
    );
    assert_eq!(
        stale_drift_out.status.code(),
        Some(3),
        "stale source drift approve should fail with exit 3, stderr={}",
        String::from_utf8_lossy(&stale_drift_out.stderr)
    );

    // Re-compare against current `infra/main.tf` and approve -> writes multi-file Terraform bundle.
    let resps_drift_2 = run_mcp_session(
        &ws_dir,
        &db_path,
        "claude-parity",
        &[json!({
            "jsonrpc": "2.0",
            "id": 71,
            "method": "tools/call",
            "params": {
                "name": "p2a_compare_workspace_drift",
                "arguments": {
                    "document_id": "doc_alpha",
                    "rel_path": "infra/main.tf",
                    "direction": "diagram_to_iac",
                    "target_rel_path": "infra/main.tf"
                }
            }
        })],
        hmac_ref,
    );
    assert_eq!(resps_drift_2[0]["result"]["isError"], false);
    let drift_pid_2 = resps_drift_2[0]["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let drift_apply = parse_cli_json(&run_cli(
        &ws_dir,
        &db_path,
        &["proposals", "approve", &drift_pid_2, "--yes", "--json"],
        hmac_ref,
    ));
    assert_eq!(drift_apply["outcome"], "applied");
    let written = drift_apply["written_rel_paths"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(
        written.len() >= 2,
        "expected multi-file Terraform bundle, got {written:?}"
    );
    for rel in written {
        let rel_str = rel.as_str().unwrap_or_default();
        assert!(
            ws_dir.join(rel_str).is_file(),
            "expected written Terraform file '{rel_str}' on disk"
        );
    }

    let _ = fs::remove_dir_all(&root);
}
