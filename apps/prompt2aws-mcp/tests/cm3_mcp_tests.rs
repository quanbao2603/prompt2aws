//! Wave CM-3 (`M3-1`..`M3-4`) MCP tests: subscriptions, workspace policy, handoff, HTTP bridge, and MCP Apps.

use std::collections::BTreeSet;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use p2a_application::{
    compute_workspace_id_hash, AppServices, CreateFromSampleRequest, LoopbackRuntimeDescriptor,
    MONTHLY_BUDGET_ENFORCED, WORKSPACE_POLICY_REL_PATH,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::AtomicCancelFlag;
use prompt2aws_mcp::protocol::mcp_apps::ui_resource_uri_for_tool;
use prompt2aws_mcp::protocol::{
    META_CLIENT_CAPABILITIES_KEY, META_CLIENT_INFO_KEY, META_SUBSCRIPTION_ID_KEY,
};
use prompt2aws_mcp::{
    load_workspace_policy, run_transport_with_io, validate_mcp_app_html_invariants, ExportWriteFn,
    McpHttpBridge, McpHttpConfig, McpHttpRejection, McpHttpRequest, McpHttpResponse, McpSession,
    McpSessionConfig, McpTransportConfig, DIAGRAM_VIEWER_HTML, MAX_MCP_APP_HTML_BYTES,
    MAX_MCP_HTTP_BODY_BYTES, MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE, MCP_MODERN_PROTOCOL_VERSION,
    MCP_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY, PROPOSAL_DIFF_HTML, UI_URI_DIAGRAM_VIEWER,
    UI_URI_PROPOSAL_DIFF,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_TF_GOOD: &str = r#"
resource "aws_vpc" "main" {
  cidr_block = "10.0.0.0/16"
}
"#;

fn unique_temp_dir(label: &str) -> PathBuf {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    std::env::temp_dir().join(format!("p2a_cm3_{label}_{}_{}", std::process::id(), ts))
}

fn setup_workspace(
    label: &str,
) -> Result<(Arc<AppServices>, ExportWriteFn, PathBuf), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir(label);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    Ok((services, writer, dir))
}

fn call_json(session: &mut McpSession, req: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let raw = session
        .handle_line(&req.to_string())
        .ok_or("expected JSON-RPC reply")?;
    Ok(serde_json::from_str(&raw)?)
}

fn modern_req(id: i64, method: &str, mut params: Value) -> Value {
    if let Some(obj) = params.as_object_mut() {
        let mut meta = obj
            .remove("_meta")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        meta.insert(
            META_PROTOCOL_VERSION_KEY.to_string(),
            json!(MCP_MODERN_PROTOCOL_VERSION),
        );
        obj.insert("_meta".to_string(), Value::Object(meta));
    }
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let avail = self.fill_buf()?;
        if avail.is_empty() {
            return Ok(0);
        }
        let n = avail.len().min(out.len());
        out[..n].copy_from_slice(&avail[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for ChannelReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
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

struct ChannelLineWriter {
    tx: mpsc::Sender<String>,
    buf: Vec<u8>,
}

impl ChannelLineWriter {
    fn new(tx: mpsc::Sender<String>) -> Self {
        Self {
            tx,
            buf: Vec::new(),
        }
    }
}

impl Write for ChannelLineWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes)
                .trim_end_matches(&['\r', '\n'][..])
                .to_string();
            let _ = self.tx.send(line);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn send_line(tx: &mpsc::Sender<Vec<u8>>, val: &Value) -> TestResult {
    let mut line = val.to_string();
    line.push('\n');
    tx.send(line.into_bytes())?;
    Ok(())
}

fn recv_until<F>(rx: &mpsc::Receiver<String>, timeout_ms: u64, mut pred: F) -> Result<Value, String>
where
    F: FnMut(&Value) -> bool,
{
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(50)) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if pred(&v) {
                    return Ok(v);
                }
            }
        }
    }
    Err("timed out waiting for expected JSON-RPC frame".to_string())
}

#[test]
fn m3_1_modern_subscriptions_ack_first_demux_and_cleanup() -> TestResult {
    let (services, writer, dir) = setup_workspace("m3_1_modern")?;
    let actor = p2a_ports::ApprovalActor::McpAgent {
        client: "setup".to_string(),
    };
    services
        .document_commands()
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: "blank".to_string(),
                document_id: Some("doc-sub".to_string()),
                title: Some("Sub Doc".to_string()),
            },
            &actor,
            1_700_000_000,
        )?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let session = McpSession::with_config(
        services.clone(),
        writer,
        Some(rt.handle().clone()),
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);
    let shared = session.shared_state();
    let subs = session.subscriptions();
    assert!(!subs.is_watcher_running());

    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
    let (out_tx, out_rx) = mpsc::channel::<String>();
    let shared_for_task = Arc::clone(&shared);
    let transport_task = rt.spawn(async move {
        run_transport_with_io(
            shared_for_task,
            McpTransportConfig::default(),
            move || ChannelReader::new(in_rx),
            ChannelLineWriter::new(out_tx),
            false,
        )
        .await
    });

    send_line(
        &in_tx,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": {
                "_meta": {
                    META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
                    META_CLIENT_INFO_KEY: { "name": "cm3-sub" }
                }
            }
        }),
    )?;
    let disc = recv_until(&out_rx, 2_000, |v| v["id"] == 1)?;
    assert_eq!(disc["result"]["resultType"], "complete");
    assert!(disc["result"]["capabilities"]["subscriptions"].is_object());
    assert!(disc["result"]["capabilities"]["resources"]
        .get("subscribe")
        .is_none());
    assert!(disc["result"]["capabilities"].get("roots").is_none());

    // Empty notifications filter yields ACK with empty notifications and no resource updates.
    send_line(
        &in_tx,
        &modern_req(9, "subscriptions/listen", json!({ "notifications": {} })),
    )?;
    let ack_empty = recv_until(&out_rx, 2_000, |v| {
        v["method"] == "notifications/subscriptions/acknowledged"
            && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 9
    })?;
    assert_eq!(ack_empty["params"]["notifications"], json!({}));
    assert!(ack_empty["params"].get("subscriptionId").is_none());

    // Legacy non-spec `uris` / `notificationTypes` rejected with -32602.
    send_line(
        &in_tx,
        &modern_req(
            99,
            "subscriptions/listen",
            json!({ "uris": ["p2a://documents"] }),
        ),
    )?;
    let bad_listen = recv_until(&out_rx, 2_000, |v| v["id"] == 99)?;
    assert_eq!(bad_listen["error"]["code"], -32602);

    send_line(
        &in_tx,
        &modern_req(
            10,
            "subscriptions/listen",
            json!({
                "notifications": {
                    "resourceSubscriptions": ["p2a://documents/doc-sub/topology"]
                }
            }),
        ),
    )?;
    let ack1 = recv_until(&out_rx, 2_000, |v| {
        v["method"] == "notifications/subscriptions/acknowledged"
            && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 10
    })?;
    assert_eq!(
        ack1["params"]["notifications"]["resourceSubscriptions"],
        json!(["p2a://documents/doc-sub/topology"])
    );
    assert!(ack1["params"].get("subscriptionId").is_none());
    assert!(subs.is_watcher_running());

    send_line(
        &in_tx,
        &modern_req(
            11,
            "subscriptions/listen",
            json!({
                "notifications": {
                    "resourcesListChanged": true,
                    "toolsListChanged": true,
                    "promptsListChanged": true
                }
            }),
        ),
    )?;
    let ack2 = recv_until(&out_rx, 2_000, |v| {
        v["method"] == "notifications/subscriptions/acknowledged"
            && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 11
    })?;
    assert_eq!(
        ack2["params"]["notifications"]["resourcesListChanged"],
        true
    );
    assert_eq!(ack2["params"]["notifications"]["toolsListChanged"], true);
    assert!(ack2["params"]["notifications"]
        .get("promptsListChanged")
        .is_none());
    assert_eq!(subs.active_subscriber_count(), 3);

    // Trigger doc mutation & proposal creation -> assert demux by `_meta["io.modelcontextprotocol/subscriptionId"]`!
    let user_actor = p2a_ports::ApprovalActor::WebUser;
    let mut doc = services
        .document_queries()
        .get_document("doc-sub")?
        .ok_or("missing doc-sub")?;
    doc.meta.title = "Sub Doc Updated".to_string();
    services.document_commands().import_or_replace_document(
        doc,
        Some(0),
        &user_actor,
        "cm3 doc update",
        1_700_000_010,
    )?;

    let upd = recv_until(&out_rx, 3_000, |v| {
        v["method"] == "notifications/resources/updated"
            && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 10
    })?;
    assert_eq!(upd["params"]["uri"], "p2a://documents/doc-sub/topology");
    assert!(upd["params"].get("subscriptionId").is_none());

    send_line(
        &in_tx,
        &modern_req(
            20,
            "tools/call",
            json!({
                "name": "p2a_request_delete_document",
                "arguments": { "document_id": "doc-sub", "expected_document_revision": 1 }
            }),
        ),
    )?;
    let _ = recv_until(&out_rx, 3_000, |v| v["id"] == 20)?;
    let prop_notif = recv_until(&out_rx, 3_000, |v| {
        v["method"] == "notifications/resources/list_changed"
            && v["params"]["_meta"][META_SUBSCRIPTION_ID_KEY] == 11
    })?;
    assert_eq!(prop_notif["params"]["_meta"][META_SUBSCRIPTION_ID_KEY], 11);

    // Modern 2026-07-28 does NOT expose custom `subscriptions/unsubscribe` or `subscriptions/cancel`.
    for (idx, bad_m) in ["subscriptions/unsubscribe", "subscriptions/cancel"]
        .into_iter()
        .enumerate()
    {
        send_line(
            &in_tx,
            &modern_req(12 + idx as i64, bad_m, json!({ "subscriptionId": 10 })),
        )?;
        let unsub = recv_until(&out_rx, 2_000, |v| v["id"] == 12 + idx as i64)?;
        assert_eq!(unsub["error"]["code"], -32601);
    }

    for cid in [9, 10, 11] {
        send_line(
            &in_tx,
            &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": cid } }),
        )?;
        let _ = recv_until(&out_rx, 2_000, |v| v["id"] == cid)?;
    }

    drop(in_tx);
    rt.block_on(transport_task)??;
    assert!(!subs.is_watcher_running());
    assert_eq!(subs.active_subscriber_count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m3_1_legacy_subscribe_isolated_and_roots_list_absent() -> TestResult {
    let (services, writer, dir) = setup_workspace("m3_1_legacy")?;
    let mut modern_sess = McpSession::with_config(
        services.clone(),
        writer.clone(),
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);
    let _ = call_json(
        &mut modern_sess,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} }),
    )?;
    let cross_sub = call_json(
        &mut modern_sess,
        modern_req(
            2,
            "resources/subscribe",
            json!({ "uri": "p2a://documents" }),
        ),
    )?;
    assert_eq!(cross_sub["error"]["code"], -32601);
    let roots_mod = call_json(&mut modern_sess, modern_req(3, "roots/list", json!({})))?;
    assert_eq!(roots_mod["error"]["code"], -32601);
    let batch_listen = call_json(
        &mut modern_sess,
        json!([modern_req(
            4,
            "subscriptions/listen",
            json!({ "notifications": { "resourceSubscriptions": ["p2a://documents"] } })
        )]),
    )?;
    assert_eq!(batch_listen[0]["error"]["code"], -32600);

    let mut legacy = McpSession::with_config(services, writer, None, McpSessionConfig::default())
        .with_workspace_root(&dir);
    let init = call_json(
        &mut legacy,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_PROTOCOL_VERSION, "clientInfo": { "name": "leg" } }
        }),
    )?;
    assert_eq!(
        init["result"]["capabilities"]["resources"]["subscribe"],
        true
    );
    let _ = legacy.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    let ok_sub = call_json(
        &mut legacy,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/subscribe", "params": { "uri": "p2a://documents" } }),
    )?;
    assert!(ok_sub.get("result").is_some());
    assert_eq!(legacy.subscriptions().active_subscriber_count(), 1);
    let cross_listen = call_json(
        &mut legacy,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "subscriptions/listen", "params": { "notifications": { "resourceSubscriptions": ["p2a://documents"] } } }),
    )?;
    assert_eq!(cross_listen["error"]["code"], -32601);
    let ok_unsub = call_json(
        &mut legacy,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/unsubscribe", "params": { "uri": "p2a://documents" } }),
    )?;
    assert!(ok_unsub.get("result").is_some());
    assert_eq!(legacy.subscriptions().active_subscriber_count(), 0);
    let roots_leg = call_json(
        &mut legacy,
        json!({ "jsonrpc": "2.0", "id": 5, "method": "roots/list", "params": {} }),
    )?;
    assert_eq!(roots_leg["error"]["code"], -32601);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m3_2_workspace_policy_fail_closed_export_globs_waivers_and_handoff() -> TestResult {
    let (services, writer, dir) = setup_workspace("m3_2_policy")?;
    assert!(load_workspace_policy(&services)?.is_none());

    let p2a_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&p2a_dir)?;
    std::fs::write(p2a_dir.join("mcp-policy.yaml"), "schema_version: 99\n")?;
    assert!(load_workspace_policy(&services).is_err());

    let waivers_yaml = r#"
schema_version: 1
waivers: []
"#;
    std::fs::write(p2a_dir.join("waivers.yaml"), waivers_yaml)?;
    let policy_yaml = r#"
schema_version: 1
mcp:
  enforce_read_only: true
  allowed_toolsets: ["core", "eca"]
  allowed_profiles: ["full"]
  denied_tools: ["p2a_validate_iac"]
  allowed_export_globs: ["exports/**"]
governance:
  default_waivers_file: ".prompt2aws/waivers.yaml"
  fail_on: high
  fail_on_expired_waivers: true
  monthly_budget_usd: 50.0
"#;
    std::fs::write(dir.join(WORKSPACE_POLICY_REL_PATH), policy_yaml)?;
    let loaded = load_workspace_policy(&services)?.ok_or("expected parsed policy")?;

    let mut session = McpSession::with_config(
        services.clone(),
        writer.clone(),
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir)
    .with_workspace_policy(Some(&loaded))?;
    assert!(session.effective_policy().read_only);
    assert!(!session.effective_policy().allow_mutations);
    const {
        assert!(!MONTHLY_BUDGET_ENFORCED);
    }

    // Empty toolset intersection fails closed!
    let mut bad_set = BTreeSet::new();
    bad_set.insert(prompt2aws_mcp::ToolToolset::Ai);
    assert!(McpSession::with_config(
        services.clone(),
        writer.clone(),
        None,
        McpSessionConfig {
            read_only: false,
            enabled_toolsets: bad_set,
            tool_profile: prompt2aws_mcp::ToolProfile::Full,
        },
    )
    .with_workspace_policy(Some(&loaded))
    .is_err());

    let _ = call_json(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} }),
    )?;
    let listed = call_json(
        &mut session,
        modern_req(2, "tools/list", json!({ "limit": 100 })),
    )?;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .ok_or("tools array")?
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(!names.contains(&"p2a_validate_iac"));
    assert!(!names.contains(&"p2a_propose_ai_edit"));
    assert!(names.contains(&"p2a_export_architecture"));

    let denied_call = call_json(
        &mut session,
        modern_req(
            3,
            "tools/call",
            json!({ "name": "p2a_validate_iac", "arguments": { "files": [] } }),
        ),
    )?;
    assert_eq!(denied_call["error"]["code"], -32601);

    let hidden_wb = call_json(
        &mut session,
        modern_req(
            4,
            "tools/call",
            json!({ "name": "p2a_create_document", "arguments": { "title": "Blocked" } }),
        ),
    )?;
    assert_eq!(hidden_wb["error"]["code"], -32601);

    let ro_call = call_json(
        &mut session,
        modern_req(
            14,
            "tools/call",
            json!({
                "name": "p2a_propose_topology_patch",
                "arguments": { "document_id": "nonexistent", "patch": { "operations": [] } }
            }),
        ),
    )?;
    assert_eq!(ro_call["result"]["isError"], true);
    assert_eq!(
        ro_call["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    let actor = p2a_ports::ApprovalActor::McpAgent {
        client: "setup".to_string(),
    };
    services
        .document_commands()
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: "blank".to_string(),
                document_id: Some("doc-exp".to_string()),
                title: Some("Export Doc".to_string()),
            },
            &actor,
            1_700_000_000,
        )?;

    let export_when_ro = call_json(
        &mut session,
        modern_req(
            5,
            "tools/call",
            json!({
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-exp",
                    "format": "svg",
                    "out_relative_path": "exports/diag.svg"
                }
            }),
        ),
    )?;
    assert_eq!(export_when_ro["result"]["isError"], true);
    assert_eq!(
        export_when_ro["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    // Non-read-only policy with allowed_export_globs + governance checks.
    let rw_policy_yaml = r#"
schema_version: 1
mcp:
  enforce_read_only: false
  allowed_toolsets: ["core", "eca"]
  allowed_profiles: ["full"]
  denied_tools: ["p2a_validate_iac"]
  allowed_export_globs: ["exports/**"]
governance:
  default_waivers_file: ".prompt2aws/waivers.yaml"
  fail_on: high
  fail_on_expired_waivers: true
  monthly_budget_usd: 50.0
"#;
    std::fs::write(dir.join(WORKSPACE_POLICY_REL_PATH), rw_policy_yaml)?;
    let rw_loaded = load_workspace_policy(&services)?.ok_or("expected rw policy")?;
    let mut rw_session =
        McpSession::with_config(services.clone(), writer, None, McpSessionConfig::default())
            .with_workspace_root(&dir)
            .with_workspace_policy(Some(&rw_loaded))?;
    let _ = call_json(
        &mut rw_session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} }),
    )?;

    let blocked_exp = call_json(
        &mut rw_session,
        modern_req(
            5,
            "tools/call",
            json!({
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-exp",
                    "format": "svg",
                    "out_relative_path": "outside/diag.svg"
                }
            }),
        ),
    )?;
    assert_eq!(blocked_exp["result"]["isError"], true);
    assert_eq!(
        blocked_exp["result"]["structuredContent"]["error"]["code"],
        "PATH_POLICY_BLOCKED"
    );
    assert!(!dir.join("outside/diag.svg").exists());

    let ok_exp = call_json(
        &mut rw_session,
        modern_req(
            6,
            "tools/call",
            json!({
                "name": "p2a_export_architecture",
                "arguments": {
                    "document_id": "doc-exp",
                    "format": "svg",
                    "out_relative_path": "exports/diag.svg"
                }
            }),
        ),
    )?;
    assert_eq!(ok_exp["result"]["isError"], false);
    assert!(dir.join("exports/diag.svg").exists());

    let downgrade = call_json(
        &mut rw_session,
        modern_req(
            7,
            "tools/call",
            json!({
                "name": "p2a_evaluate_guardrails",
                "arguments": { "document_id": "doc-exp", "strict": false }
            }),
        ),
    )?;
    assert_eq!(downgrade["result"]["isError"], true);
    assert_eq!(
        downgrade["result"]["structuredContent"]["error"]["code"],
        "POLICY_FAIL_ON_DOWNGRADE"
    );

    let guard = call_json(
        &mut rw_session,
        modern_req(
            8,
            "tools/call",
            json!({
                "name": "p2a_evaluate_guardrails",
                "arguments": { "document_id": "doc-exp", "monthly_budget_usd": 50.0 }
            }),
        ),
    )?;
    assert_eq!(guard["result"]["isError"], false);
    let g_sc = &guard["result"]["structuredContent"];
    assert_eq!(g_sc["monthly_budget_advisory_only"], true);
    assert_eq!(g_sc["monthly_budget_enforced"], false);

    // Import GOLDEN_AWS and verify expired waiver + fail_on_expired_waivers forces guardrail_passed=false
    let mut waiver_doc = p2a_schema::parse_yaml(GOLDEN_AWS)?;
    waiver_doc.meta.id = "doc-waiver-exp".to_string();
    let (ws_sum, _, _) = services.document_commands().import_or_replace_document(
        waiver_doc,
        None,
        &p2a_ports::ApprovalActor::CliUser,
        "seed waiver doc",
        1_700_000_000,
    )?;
    let seed_guard = call_json(
        &mut rw_session,
        modern_req(
            9,
            "tools/call",
            json!({
                "name": "p2a_evaluate_guardrails",
                "arguments": {
                    "document_id": "doc-waiver-exp",
                    "monthly_budget_usd": 1.0,
                    "strict": true
                }
            }),
        ),
    )?;
    assert_eq!(
        seed_guard["result"]["isError"], false,
        "seed_guard failed: {seed_guard}"
    );
    let first_fid = seed_guard["result"]["structuredContent"]["findings"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|f| matches!(f["status"].as_str(), Some("open" | "unknown")))
        })
        .and_then(|f| f["finding_id"].as_str())
        .ok_or("expected open/unknown finding in GOLDEN_AWS")?;
    std::fs::write(
        p2a_dir.join("waivers.yaml"),
        serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "waivers": [{
                "waiver_id": "wvr-exp-1",
                "finding_id": first_fid,
                "reason": "Expired exception",
                "owner": "secops",
                "created_at_epoch_secs": 100,
                "expires_at_epoch_secs": 200,
                "approved_by": "lead",
                "source_revision": ws_sum.document_revision
            }]
        }))?,
    )?;
    let exp_guard = call_json(
        &mut rw_session,
        modern_req(
            10,
            "tools/call",
            json!({
                "name": "p2a_evaluate_guardrails",
                "arguments": {
                    "document_id": "doc-waiver-exp",
                    "monthly_budget_usd": 1.0,
                    "strict": true
                }
            }),
        ),
    )?;
    assert_eq!(exp_guard["result"]["isError"], false);
    let eg_sc = &exp_guard["result"]["structuredContent"];
    assert_eq!(eg_sc["summary"]["expired_waivers_count"], 1);
    assert_eq!(eg_sc["guardrail_passed"], false);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m3_2_review_handoff_url_mismatch_and_zero_secrets() -> TestResult {
    let (services, writer, dir) = setup_workspace("m3_2_handoff")?;
    let canon = std::fs::canonicalize(&dir)?;
    let ws_id = compute_workspace_id_hash(&canon.to_string_lossy());
    let desc = LoopbackRuntimeDescriptor::new(
        ws_id,
        1234,
        "inst-abc".to_string(),
        "127.0.0.1".to_string(),
        45123,
        true,
        1_700_000_000,
    )?;
    let p2a_dir = dir.join(".prompt2aws");
    std::fs::create_dir_all(&p2a_dir)?;
    std::fs::write(
        p2a_dir.join("server-runtime.json"),
        serde_json::to_string_pretty(&desc)?,
    )?;

    let actor = p2a_ports::ApprovalActor::McpAgent {
        client: "setup".to_string(),
    };
    services
        .document_commands()
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: "blank".to_string(),
                document_id: Some("doc-hand-1".to_string()),
                title: Some("Handoff Doc".to_string()),
            },
            &actor,
            1_700_000_000,
        )?;

    let mut session = McpSession::with_config(
        services.clone(),
        writer.clone(),
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);
    let _ = call_json(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} }),
    )?;
    let del_resp = call_json(
        &mut session,
        modern_req(
            2,
            "tools/call",
            json!({
                "name": "p2a_request_delete_document",
                "arguments": { "document_id": "doc-hand-1", "expected_document_revision": 0 }
            }),
        ),
    )?;
    assert_eq!(del_resp["result"]["isError"], false);
    let sc = &del_resp["result"]["structuredContent"];
    assert_eq!(sc["status"], "pending_approval");
    let handoff = &sc["review_handoff"];
    assert_eq!(handoff["liveness_status"], "liveness_unverified");
    assert_eq!(handoff["descriptor_status"], "available_unverified");
    let url = handoff["web_canvas_url"]
        .as_str()
        .ok_or("expected web_canvas_url")?;
    assert!(url.starts_with("http://127.0.0.1:45123/#doc=doc-hand-1&proposal="));
    assert!(!url.contains("token"));
    assert_eq!(handoff["cli_argv"][0], "prompt2aws");
    assert_eq!(handoff["cli_argv"][1], "proposals");
    assert_eq!(handoff["cli_argv"][2], "show");
    assert_eq!(handoff["cli_argv"][4], "--doc");
    assert_eq!(handoff["cli_argv"][5], "doc-hand-1");

    // RFC 3986 encoding check for reserved characters in fragment params.
    let encoded_url = prompt2aws_mcp::build_web_canvas_handoff_url(
        &desc,
        Some("doc hand/1"),
        None,
        Some("prop?a=1&b=2"),
    )?;
    assert_eq!(
        encoded_url,
        "http://127.0.0.1:45123/#doc=doc%20hand%2F1&proposal=prop%3Fa%3D1%26b%3D2"
    );

    // Workspace mismatch rejects URL without suppressing cli_argv.
    let wrong_desc = LoopbackRuntimeDescriptor::new(
        compute_workspace_id_hash("some-other-workspace-root"),
        99,
        "inst-bad".to_string(),
        "127.0.0.1".to_string(),
        45124,
        true,
        1_700_000_001,
    )?;
    std::fs::write(
        p2a_dir.join("server-runtime.json"),
        serde_json::to_string_pretty(&wrong_desc)?,
    )?;
    let del_mismatch = call_json(
        &mut session,
        modern_req(
            3,
            "tools/call",
            json!({
                "name": "p2a_request_delete_document",
                "arguments": { "document_id": "doc-hand-1", "expected_document_revision": 0 }
            }),
        ),
    )?;
    let h2 = &del_mismatch["result"]["structuredContent"]["review_handoff"];
    assert_eq!(h2["descriptor_status"], "workspace_mismatch");
    assert!(h2["web_canvas_url"].is_null());
    assert_eq!(h2["cli_argv"][0], "prompt2aws");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m3_3_http_bridge_validation_sse_cancellation_and_actor_pinning() -> TestResult {
    let (services, writer, dir) = setup_workspace("m3_3_http")?;
    let canon = std::fs::canonicalize(&dir)?;
    let ws_id = compute_workspace_id_hash(&canon.to_string_lossy());
    let desc = LoopbackRuntimeDescriptor::new(
        ws_id,
        42,
        "http-inst".to_string(),
        "127.0.0.1".to_string(),
        49999,
        true,
        1_700_000_000,
    )?;
    let mut cfg = McpHttpConfig::new(&dir);
    cfg.runtime_descriptor = Some(desc);
    let bridge = McpHttpBridge::new(services.clone(), writer, cfg)?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let req_post = |body: Value| {
        let method = body
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string);
        let name = match method.as_deref() {
            Some("tools/call" | "prompts/get") => body
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string),
            Some("resources/read") => body
                .get("params")
                .and_then(|p| p.get("uri"))
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        };
        McpHttpRequest {
            body: body.to_string().into_bytes(),
            content_type: Some("application/json; charset=utf-8".to_string()),
            accept: Some("application/json, text/event-stream".to_string()),
            mcp_protocol_version: Some(MCP_MODERN_PROTOCOL_VERSION.to_string()),
            mcp_method: method,
            mcp_name: name,
            mcp_session_id: None,
            client_label: Some("cursor-http".to_string()),
        }
    };

    rt.block_on(async {
        let cancel = Arc::new(AtomicCancelFlag::new());
        // Oversize > 1 MiB -> 413
        let big = McpHttpRequest {
            body: vec![b' '; MAX_MCP_HTTP_BODY_BYTES + 1],
            content_type: Some("application/json".to_string()),
            ..Default::default()
        };
        assert_eq!(
            bridge.handle_post(big, Arc::clone(&cancel)).await.err(),
            Some(McpHttpRejection {
                status_code: 413,
                code: "BODY_TOO_LARGE".to_string(),
                message: format!(
                    "HTTP /mcp request body exceeds {MAX_MCP_HTTP_BODY_BYTES} byte limit"
                ),
            })
        );

        // Mandatory headers check: missing MCP-Protocol-Version / Mcp-Method / Mcp-Name -> 400 HEADER_MISMATCH
        let mut missing_ver = req_post(modern_req(90, "tools/list", json!({})));
        missing_ver.mcp_protocol_version = None;
        assert_eq!(
            bridge
                .handle_post(missing_ver, Arc::clone(&cancel))
                .await
                .err()
                .map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );
        let mut missing_method = req_post(modern_req(91, "tools/list", json!({})));
        missing_method.mcp_method = None;
        assert_eq!(
            bridge
                .handle_post(missing_method, Arc::clone(&cancel))
                .await
                .err()
                .map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );
        let mut missing_name = req_post(modern_req(
            92,
            "tools/call",
            json!({ "name": "p2a_list_documents", "arguments": {} }),
        ));
        missing_name.mcp_name = None;
        assert_eq!(
            bridge
                .handle_post(missing_name, Arc::clone(&cancel))
                .await
                .err()
                .map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );

        // Base64 sentinel decode on Mcp-Name succeeds for matching name & rejects malformed/mismatch.
        let mut b64_name = req_post(modern_req(
            93,
            "tools/call",
            json!({ "name": "p2a_list_documents", "arguments": {} }),
        ));
        b64_name.mcp_name = Some(format!(
            "=?base64?{}?=",
            BASE64_STANDARD.encode("p2a_list_documents")
        ));
        assert!(matches!(
            bridge.handle_post(b64_name, Arc::clone(&cancel)).await,
            Ok(McpHttpResponse::Json(_))
        ));

        let mut bad_b64 = req_post(modern_req(
            94,
            "tools/call",
            json!({ "name": "p2a_list_documents", "arguments": {} }),
        ));
        bad_b64.mcp_name = Some("=?base64?not_valid_b64!!!?=".to_string());
        assert_eq!(
            bridge
                .handle_post(bad_b64, Arc::clone(&cancel))
                .await
                .err()
                .map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );

        // Notification carve-out: POST notification without request-only headers returns 202 Accepted.
        let notif_carveout = McpHttpRequest {
            body: json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {} })
                .to_string()
                .into_bytes(),
            content_type: Some("application/json".to_string()),
            accept: Some("application/json, text/event-stream".to_string()),
            ..Default::default()
        };
        assert!(matches!(
            bridge.handle_post(notif_carveout, Arc::clone(&cancel)).await,
            Ok(McpHttpResponse::AcceptedNotification)
        ));

        // Legacy initialize & missing _meta checks
        let leg = bridge
            .handle_post(
                req_post(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })),
                Arc::clone(&cancel),
            )
            .await;
        match leg {
            Ok(McpHttpResponse::Json(v)) => assert_eq!(v["error"]["code"], -32601),
            other => return Err(format!("expected -32601 json, got {other:?}").into()),
        }

        // Header MCP-Protocol-Version CANNOT substitute missing body _meta
        let no_meta = bridge
            .handle_post(
                req_post(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })),
                Arc::clone(&cancel),
            )
            .await;
        match no_meta {
            Ok(McpHttpResponse::Json(v)) => {
                assert_eq!(v["error"]["data"]["error"], "UnsupportedProtocolVersionError");
            }
            other => return Err(format!("expected UnsupportedProtocolVersionError, got {other:?}").into()),
        }

        // Create document & attempt commit without human approval -> blocked + pinned actor
        let create = bridge
            .handle_post(
                req_post(modern_req(
                    3,
                    "tools/call",
                    json!({ "name": "p2a_create_document", "arguments": { "document_id": "http-doc", "title": "HTTP Doc" } }),
                )),
                Arc::clone(&cancel),
            )
            .await;
        match create {
            Ok(McpHttpResponse::Json(v)) => assert_eq!(v["result"]["isError"], false),
            other => return Err(format!("expected created doc, got {other:?}").into()),
        }

        let http_doc = services
            .document_queries()
            .get_document("http-doc")?
            .ok_or("missing http-doc")?;
        let topo_fp = p2a_schema::fingerprint_topology(&http_doc)?;
        let target_page_id = http_doc
            .pages
            .first()
            .ok_or("missing page in http-doc")?
            .id
            .clone();
        let valid_patch = json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": target_page_id,
            "base_topology_fingerprint": topo_fp,
            "summary": "Add SQS queue from HTTP MCP",
            "source": { "actor": { "mcp_agent": "cursor-http" }, "request_id": "http-4" },
            "operations": [{
                "op": "add_node",
                "node": {
                    "id": "http_sqs_queue",
                    "kind": "service",
                    "label": "HTTP Queue",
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

        let prop = bridge
            .handle_post(
                req_post(modern_req(
                    4,
                    "tools/call",
                    json!({
                        "name": "p2a_propose_topology_patch",
                        "arguments": { "document_id": "http-doc", "patch_json": valid_patch }
                    }),
                )),
                Arc::clone(&cancel),
            )
            .await;
        let pid = match prop {
            Ok(McpHttpResponse::Json(v)) => {
                assert_eq!(v["result"]["isError"], false);
                let sc = &v["result"]["structuredContent"];
                assert_eq!(
                    sc["review_handoff"]["descriptor_status"],
                    "available_unverified"
                );
                sc["proposal_id"].as_str().ok_or("proposal_id")?.to_string()
            }
            other => return Err(format!("expected proposal, got {other:?}").into()),
        };

        let commit = bridge
            .handle_post(
                req_post(modern_req(
                    5,
                    "tools/call",
                    json!({
                        "name": "p2a_commit_proposal",
                        "arguments": {
                            "document_id": "http-doc",
                            "proposal_id": pid,
                            "expected_document_revision": 0
                        }
                    }),
                )),
                Arc::clone(&cancel),
            )
            .await;
        match commit {
            Ok(McpHttpResponse::Json(v)) => {
                assert_eq!(v["result"]["isError"], true);
                assert_eq!(
                    v["result"]["structuredContent"]["error"]["code"],
                    "APP_APPROVAL_REJECTED"
                );
            }
            other => return Err(format!("expected APPROVAL_REQUIRED, got {other:?}").into()),
        }
        let audits = services
            .workspace_policy()
            .list_audit_events(Some("http-doc"), 10)?;
        assert!(audits
            .iter()
            .any(|ev| ev.actor == "mcp-agent:cursor-http"));

        // SSE subscription + semaphore separation (4 active SSE subscriptions do NOT block RPCs!) + cleanup
        let mut sub_streams = Vec::new();
        for sid in 6..10 {
            let mut sub_req = req_post(modern_req(
                sid,
                "subscriptions/listen",
                json!({
                    "notifications": {
                        "resourceSubscriptions": ["p2a://documents/http-doc/topology"]
                    }
                }),
            ));
            sub_req.accept = Some("text/event-stream".to_string());
            let sub_cancel = Arc::new(AtomicCancelFlag::new());
            let sse_res = bridge.handle_post(sub_req, Arc::clone(&sub_cancel)).await;
            let mut rx = match sse_res {
                Ok(McpHttpResponse::SseStream(rx)) => rx,
                other => return Err(format!("expected SseStream, got {other:?}").into()),
            };
            let first = rx.recv().await.ok_or("expected ACK SSE event")?;
            let ack_json: Value = serde_json::from_str(&first.data)?;
            assert_eq!(
                ack_json["method"],
                "notifications/subscriptions/acknowledged"
            );
            assert_eq!(ack_json["params"]["_meta"][META_SUBSCRIPTION_ID_KEY], sid);
            sub_streams.push((sub_cancel, rx));
        }
        assert!(bridge.subscriptions().is_watcher_running());
        assert_eq!(bridge.subscriptions().active_subscriber_count(), 4);

        // Short RPC still succeeds even with 4 active SSE subscriptions (separate semaphore!).
        let rpc_during_subs = bridge
            .handle_post(
                req_post(modern_req(50, "tools/list", json!({}))),
                Arc::clone(&cancel),
            )
            .await;
        assert!(
            matches!(rpc_during_subs, Ok(McpHttpResponse::Json(_))),
            "short RPC must not be blocked by active subscription SSE streams"
        );

        for (sc, rx) in sub_streams {
            sc.cancel();
            drop(rx);
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(bridge.subscriptions().active_subscriber_count(), 0);
        bridge.shutdown_and_await().await;
        assert!(!bridge.subscriptions().is_watcher_running());
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn m3_4_mcp_apps_double_gated_and_strict_html_security_invariants() -> TestResult {
    assert!(DIAGRAM_VIEWER_HTML.len() < MAX_MCP_APP_HTML_BYTES);
    assert!(PROPOSAL_DIFF_HTML.len() < MAX_MCP_APP_HTML_BYTES);
    assert!(!DIAGRAM_VIEWER_HTML.contains("frame-ancestors"));
    assert!(!PROPOSAL_DIFF_HTML.contains("frame-ancestors"));
    assert!(DIAGRAM_VIEWER_HTML.contains("ui/initialize"));
    assert!(DIAGRAM_VIEWER_HTML.contains("ui/notifications/initialized"));
    assert!(DIAGRAM_VIEWER_HTML.contains("ui/notifications/size-changed"));
    assert!(DIAGRAM_VIEWER_HTML.contains("ResizeObserver"));
    assert!(PROPOSAL_DIFF_HTML.contains("ui/initialize"));
    assert!(PROPOSAL_DIFF_HTML.contains("ui/open-link"));
    assert!(!PROPOSAL_DIFF_HTML.contains("target=\"_blank\""));
    validate_mcp_app_html_invariants(DIAGRAM_VIEWER_HTML)
        .map_err(|e| format!("diagram_viewer invariant error: {e}"))?;
    validate_mcp_app_html_invariants(PROPOSAL_DIFF_HTML)
        .map_err(|e| format!("proposal_diff invariant error: {e}"))?;

    for tool in [
        "p2a_import_iac_preview",
        "p2a_import_cloudformation_preview",
        "p2a_discover_preview",
        "p2a_compare_sources",
    ] {
        assert_eq!(
            ui_resource_uri_for_tool(tool),
            Some(UI_URI_PROPOSAL_DIFF),
            "missing UI resource mapping for {tool}"
        );
    }

    for (server_opt_in, client_ui_cap, expect_active) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let (services, writer, dir) = setup_workspace("m3_4_gate")?;
        let mut sess = McpSession::with_config(services, writer, None, McpSessionConfig::default())
            .with_workspace_root(&dir)
            .with_mcp_apps_enabled(server_opt_in);

        let caps = if client_ui_cap {
            json!({
                "extensions": {
                    MCP_APPS_EXTENSION_ID: { "mimeTypes": [MCP_APP_MIME_TYPE] }
                }
            })
        } else {
            json!({})
        };
        let disc = call_json(
            &mut sess,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "server/discover",
                "params": {
                    "_meta": {
                        META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
                        META_CLIENT_CAPABILITIES_KEY: caps.clone()
                    }
                }
            }),
        )?;
        assert_eq!(
            disc["result"]["capabilities"]
                .get("extensions")
                .and_then(|e| e.get(MCP_APPS_EXTENSION_ID))
                .is_some(),
            expect_active
        );

        // Modern requests are strictly per-request: omitting clientCapabilities must NOT inherit UI from server/discover.
        let res_no_caps = call_json(
            &mut sess,
            modern_req(20, "resources/list", json!({ "limit": 100 })),
        )?;
        let no_caps_uris: Vec<&str> = res_no_caps["result"]["resources"]
            .as_array()
            .ok_or("resources")?
            .iter()
            .filter_map(|r| r["uri"].as_str())
            .collect();
        assert!(!no_caps_uris.contains(&UI_URI_DIAGRAM_VIEWER));

        let res_list = call_json(
            &mut sess,
            modern_req(
                2,
                "resources/list",
                json!({ "limit": 100, "_meta": { META_CLIENT_CAPABILITIES_KEY: caps.clone() } }),
            ),
        )?;
        let uris: Vec<&str> = res_list["result"]["resources"]
            .as_array()
            .ok_or("resources")?
            .iter()
            .filter_map(|r| r["uri"].as_str())
            .collect();
        assert_eq!(uris.contains(&UI_URI_DIAGRAM_VIEWER), expect_active);
        assert_eq!(uris.contains(&UI_URI_PROPOSAL_DIFF), expect_active);

        let tools_list = call_json(
            &mut sess,
            modern_req(
                3,
                "tools/list",
                json!({ "limit": 100, "_meta": { META_CLIENT_CAPABILITIES_KEY: caps.clone() } }),
            ),
        )?;
        let topo_tool = tools_list["result"]["tools"]
            .as_array()
            .ok_or("tools")?
            .iter()
            .find(|t| t["name"] == "p2a_get_topology")
            .ok_or("p2a_get_topology")?;
        assert_eq!(
            topo_tool
                .get("_meta")
                .and_then(|m| m.get("ui"))
                .and_then(|u| u.get("resourceUri"))
                .and_then(Value::as_str),
            expect_active.then_some(UI_URI_DIAGRAM_VIEWER)
        );

        let read_ui = call_json(
            &mut sess,
            modern_req(
                4,
                "resources/read",
                json!({ "uri": UI_URI_PROPOSAL_DIFF, "_meta": { META_CLIENT_CAPABILITIES_KEY: caps } }),
            ),
        )?;
        if expect_active {
            assert_eq!(
                read_ui["result"]["contents"][0]["mimeType"],
                MCP_APP_MIME_TYPE
            );
            assert!(read_ui["result"]["contents"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("Copy CLI Args"));
        } else {
            assert_eq!(read_ui["error"]["code"], -32601);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Legacy initialize negotiates `capabilities.extensions["io.modelcontextprotocol/ui"]`.
    let (services, writer, dir) = setup_workspace("m3_4_legacy_ui")?;
    let mut leg = McpSession::with_config(services, writer, None, McpSessionConfig::default())
        .with_workspace_root(&dir)
        .with_mcp_apps_enabled(true);
    let init = call_json(
        &mut leg,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "extensions": {
                        MCP_APPS_EXTENSION_ID: { "mimeTypes": [MCP_APP_MIME_TYPE] }
                    }
                }
            }
        }),
    )?;
    assert!(init["result"]["capabilities"]["extensions"]
        .get(MCP_APPS_EXTENSION_ID)
        .is_some());
    let _ = leg.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    let leg_tools = call_json(
        &mut leg,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "limit": 100 } }),
    )?;
    let leg_topo = leg_tools["result"]["tools"]
        .as_array()
        .ok_or("leg tools")?
        .iter()
        .find(|t| t["name"] == "p2a_get_topology")
        .ok_or("leg p2a_get_topology")?;
    assert_eq!(
        leg_topo["_meta"]["ui"]["resourceUri"],
        UI_URI_DIAGRAM_VIEWER
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Confirm valid non-empty HCL syntax helper constant doesn't go unused
    assert!(Path::new(WORKSPACE_POLICY_REL_PATH).file_name().is_some());
    assert!(SAMPLE_TF_GOOD.contains("aws_vpc"));
    Ok(())
}
