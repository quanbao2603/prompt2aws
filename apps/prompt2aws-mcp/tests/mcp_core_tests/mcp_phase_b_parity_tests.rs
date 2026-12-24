//! Phase B MCP parity tests: PDF/PDF-multipage export, Mermaid import preview,
//! Architecture Spec generation, MiniStack sandbox plan + SSRF guard, and Simulation v2 overrides.

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use p2a_application::AppServices;
use p2a_infrastructure::AppContainer;
use prompt2aws_mcp::{ExportWriteFn, McpSession, McpSessionConfig, MCP_INITIALIZE_2025_06_18};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn Error>>;

fn temp_ws(label: &str) -> Result<PathBuf, Box<dyn Error>> {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir =
        std::env::temp_dir().join(format!("p2a_mcp_pb_{label}_{}_{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn setup_session(label: &str) -> Result<(McpSession, Arc<AppServices>, PathBuf), Box<dyn Error>> {
    let dir = temp_ws(label)?;
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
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
            "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": "pb-test" } }
        }),
    )?;
    assert!(init["result"]["protocolVersion"].is_string());
    let _ = session.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    Ok((session, services, dir))
}

fn call_json(session: &mut McpSession, req: Value) -> Result<Value, Box<dyn Error>> {
    let line = session.handle_line(&req.to_string()).ok_or("no reply")?;
    Ok(serde_json::from_str(&line)?)
}

fn call_tool(
    session: &mut McpSession,
    id: u64,
    name: &str,
    args: Value,
) -> Result<Value, Box<dyn Error>> {
    let mut reply = call_json(
        session,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }),
    )?;
    let structured = reply["result"]["structuredContent"].clone();
    if structured.is_object() && !structured.is_null() {
        return Ok(structured);
    }
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .ok_or("missing tool content text")?;
    if let Ok(parsed) = serde_json::from_str::<Value>(text) {
        reply = parsed;
    }
    Ok(reply)
}

fn tool_result_ok(reply: &Value) -> bool {
    reply.get("error").is_none() && reply["isError"].as_bool() != Some(true)
}

#[test]
fn mcp_phase_b_parity_tools_end_to_end() -> TestResult {
    let (mut session, services, dir) = setup_session("tools")?;

    // Seed document via p2a_create_document
    let created = call_tool(
        &mut session,
        2,
        "p2a_create_document",
        json!({
            "document_id": "doc_pb",
            "title": "Phase B Parity",
            "sample_id": "aws_workload_discovery"
        }),
    )?;
    assert!(
        tool_result_ok(&created),
        "create_document failed: {created}"
    );

    // 1. PDF and PDF-multipage export via p2a_export_architecture
    let pdf_exp = call_tool(
        &mut session,
        3,
        "p2a_export_architecture",
        json!({
            "document_id": "doc_pb",
            "format": "pdf",
            "scale": 2.0,
            "out_relative_path": "out/arch.pdf"
        }),
    )?;
    assert!(tool_result_ok(&pdf_exp), "pdf export failed: {pdf_exp}");
    assert_eq!(pdf_exp["format"], "pdf");
    let pdf_bytes = fs::read(dir.join("out").join("arch.pdf"))?;
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    let multi_exp = call_tool(
        &mut session,
        4,
        "p2a_export_architecture",
        json!({
            "document_id": "doc_pb",
            "format": "pdf_multipage",
            "scale": 1.5,
            "theme": "dark",
            "out_relative_path": "out/arch-all.pdf"
        }),
    )?;
    assert!(
        tool_result_ok(&multi_exp),
        "pdf_multipage export failed: {multi_exp}"
    );
    assert_eq!(multi_exp["format"], "pdf_multipage");
    let multi_bytes = fs::read(dir.join("out").join("arch-all.pdf"))?;
    assert!(multi_bytes.starts_with(b"%PDF-"));

    // 2. Mermaid import preview (proposal only, never auto-commits)
    let mmd = call_tool(
        &mut session,
        5,
        "p2a_import_mermaid_preview",
        json!({
            "mermaid": "flowchart LR\n  alb[ALB] --> ecs[ECS Service]\n  ecs --> db[RDS Database]\n",
            "document_id": "doc_mmd_pb",
            "page_name": "Imported"
        }),
    )?;
    assert!(tool_result_ok(&mmd), "import_mermaid_preview failed: {mmd}");
    assert_eq!(mmd["status"], "pending_approval");
    assert_eq!(mmd["committed"], false);
    assert_eq!(mmd["proposal_subtype"], "import_mermaid");

    // 3. Architecture Spec generation (read-only)
    let spec = call_tool(
        &mut session,
        6,
        "p2a_generate_spec",
        json!({ "document_id": "doc_pb" }),
    )?;
    assert!(tool_result_ok(&spec), "generate_spec failed: {spec}");
    let md = spec["spec"]["markdown"]
        .as_str()
        .ok_or("missing spec markdown")?;
    assert!(md.contains("## 1. Executive Overview"));
    assert_eq!(spec["spec"]["mode"], "offline");

    // 4. MiniStack sandbox plan + SSRF rejection
    let plan = call_tool(
        &mut session,
        7,
        "p2a_ministack_sandbox",
        json!({ "action": "plan", "document_id": "doc_pb" }),
    )?;
    assert!(tool_result_ok(&plan), "ministack plan failed: {plan}");
    assert!(
        plan["plan"]["supported"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "expected supported resources: {plan}"
    );
    let ssrf = call_tool(
        &mut session,
        8,
        "p2a_ministack_sandbox",
        json!({
            "action": "deploy",
            "document_id": "doc_pb",
            "endpoint": "http://169.254.169.254"
        }),
    )?;
    assert!(
        !tool_result_ok(&ssrf) && ssrf.get("error").is_some(),
        "expected SSRF endpoint rejection: {ssrf}"
    );
    assert_eq!(ssrf["error"]["code"], "POLICY_DENIED");

    // 5. Simulation v2 options + node_overrides
    let sim = call_tool(
        &mut session,
        9,
        "p2a_run_simulation",
        json!({
            "document_id": "doc_pb",
            "seed": 11,
            "initial_requests": 40,
            "max_events": 10000,
            "target_rps": 120.0,
            "burst_multiplier": 2.0,
            "routing_mode": "single_path",
            "include_control_flow": true,
            "node_overrides": [
                { "node_id": "bedrock", "latency_ms": 320.0, "failure_rate_pct": 15.0 }
            ]
        }),
    )?;
    assert!(tool_result_ok(&sim), "simulation v2 failed: {sim}");
    assert!(sim["simulation"]["run_id"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    let _ = services;
    Ok(())
}
