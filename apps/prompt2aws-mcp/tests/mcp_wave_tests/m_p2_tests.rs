//! Milestone `M3B-MCP-P2` (`P2-1` & `P2-2`) integration tests.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use p2a_application::{
    AppServices, DecideProposalCasRequest, ExportArchitectureRequest, ExportFormat,
    McpProposalDecision, WORKSPACE_POLICY_REL_PATH,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use prompt2aws_mcp::protocol::logging::{
    emit_mcp_log_notification, format_log_notification, McpLogLevel,
};
use prompt2aws_mcp::protocol::mcp_apps::{ui_resource_uri_for_tool, ANTIGRAVITY_UI_EXTENSION_ID};
use prompt2aws_mcp::protocol::{META_CLIENT_CAPABILITIES_KEY, META_PROTOCOL_VERSION_KEY};
use prompt2aws_mcp::{
    registered_tools, validate_mcp_app_html_invariants, ExportWriteFn, McpHttpBridge,
    McpHttpConfig, McpHttpRequest, McpHttpResponse, McpHttpSseRequest, McpSession,
    McpSessionConfig, DIAGRAM_VIEWER_HTML, MAX_MCP_APP_HTML_BYTES, MCP_APPS_EXTENSION_ID,
    MCP_APP_MIME_TYPE, MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION,
    MCP_PROTOCOL_VERSION, PROPOSAL_DIFF_HTML, UI_URI_PROPOSAL_DIFF,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[allow(dead_code)]
fn proposal_now(services: &p2a_application::AppServices, proposal_id: &str) -> u64 {
    services
        .proposal_workflow()
        .get_run(proposal_id)
        .ok()
        .flatten()
        .map(|r| r.created_at_epoch_secs)
        .unwrap_or(4_102_444_800)
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let ts = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!("p2a_mp2_{label}_{}_{}", std::process::id(), ts))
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

fn modern_meta() -> Value {
    json!({ META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION })
}

fn legacy_post(body: Value, session_id: Option<&str>, proto_ver: Option<&str>) -> McpHttpRequest {
    McpHttpRequest {
        body: body.to_string().into_bytes(),
        content_type: Some("application/json".to_string()),
        accept: Some("application/json".to_string()),
        mcp_protocol_version: proto_ver.map(str::to_string),
        mcp_method: None,
        mcp_name: None,
        mcp_session_id: session_id.map(str::to_string),
        client_label: Some("legacy-client".to_string()),
    }
}

fn modern_post(body: Value) -> McpHttpRequest {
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
        content_type: Some("application/json".to_string()),
        accept: Some("application/json, text/event-stream".to_string()),
        mcp_protocol_version: Some(MCP_MODERN_PROTOCOL_VERSION.to_string()),
        mcp_method: method,
        mcp_name: name,
        mcp_session_id: None,
        client_label: Some("modern-client".to_string()),
    }
}

#[test]
fn p2_1_legacy_http_bridge_opt_in_session_isolation_and_lifecycle() -> TestResult {
    let (services, writer, dir) = setup_workspace("p2_1_legacy_http")?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let cancel = Arc::new(AtomicCancelFlag::new());

    // 1. Default bridge (`enable_mcp_http_legacy = false`) rejects GET/DELETE with 405 & rejects Mcp-Session-Id.
    let default_bridge = McpHttpBridge::new(
        Arc::clone(&services),
        Arc::clone(&writer),
        McpHttpConfig::new(&dir),
    )?;
    assert!(!default_bridge.is_legacy_enabled());
    assert_eq!(
        default_bridge
            .handle_legacy_get(McpHttpSseRequest::default(), Arc::clone(&cancel))
            .err()
            .map(|r| r.status_code),
        Some(405)
    );
    assert_eq!(
        default_bridge
            .handle_legacy_delete(Some("abc"))
            .err()
            .map(|r| r.status_code),
        Some(405)
    );
    let mut bad_sid_modern = modern_post(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": modern_meta() }
    }));
    bad_sid_modern.mcp_session_id = Some("abc".to_string());
    assert_eq!(
        rt.block_on(default_bridge.handle_post(bad_sid_modern, Arc::clone(&cancel)))
            .err()
            .map(|r| (r.status_code, r.code)),
        Some((400, "HEADER_MISMATCH".to_string()))
    );

    // 2. Opt-in legacy bridge (`enable_mcp_http_legacy = true`) isolates legacy sessions from modern 2026-07-28.
    let mut legacy_cfg = McpHttpConfig::new(&dir);
    legacy_cfg.enable_mcp_http_legacy = true;
    let bridge = McpHttpBridge::new(Arc::clone(&services), writer, legacy_cfg)?;
    assert!(bridge.is_legacy_enabled());

    rt.block_on(async {
        // Initialize 2025-11-25 -> graceful downgrade to 2025-06-18 + CSPRNG Mcp-Session-Id.
        let init_resp = bridge
            .handle_post(
                legacy_post(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "initialize",
                        "params": { "protocolVersion": "2025-11-25", "clientInfo": { "name": "old-ide" } }
                    }),
                    None,
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        let (sid, init_val) = match init_resp {
            McpHttpResponse::LegacySessionJson { value, session_id } => (session_id, value),
            other => return Err(format!("expected LegacySessionJson, got {other:?}").into()),
        };
        assert_eq!(sid.len(), 32);
        assert_eq!(init_val["result"]["protocolVersion"], MCP_INITIALIZE_2025_06_18);

        // Request before notifications/initialized -> -32600.
        let not_ready = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
                    Some(&sid),
                    Some(MCP_INITIALIZE_2025_06_18),
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        match not_ready {
            McpHttpResponse::LegacySessionJson { value, .. } => {
                assert_eq!(value["error"]["code"], -32600);
            }
            other => return Err(format!("expected -32600, got {other:?}").into()),
        }

        // Send notifications/initialized -> 202 Accepted with session_id.
        let ack = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
                    Some(&sid),
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        assert!(matches!(ack, McpHttpResponse::LegacySessionAccepted { .. }));

        // 2025-06-18 missing MCP-Protocol-Version header -> 400 HEADER_MISMATCH.
        let missing_ver = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {} }),
                    Some(&sid),
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await;
        assert_eq!(
            missing_ver.err().map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );

        // Modern _meta cannot be mixed with legacy Mcp-Session-Id.
        let mixed_meta = bridge
            .handle_post(
                legacy_post(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 4,
                        "method": "tools/list",
                        "params": { "_meta": { META_PROTOCOL_VERSION_KEY: MCP_INITIALIZE_2025_06_18 } }
                    }),
                    Some(&sid),
                    Some(MCP_INITIALIZE_2025_06_18),
                ),
                Arc::clone(&cancel),
            )
            .await;
        assert_eq!(
            mixed_meta.err().map(|r| (r.status_code, r.code)),
            Some((400, "HEADER_MISMATCH".to_string()))
        );

        // Valid 2025-06-18 tools/list succeeds with outputSchema.
        let ok_list = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list", "params": { "limit": 100 } }),
                    Some(&sid),
                    Some(MCP_INITIALIZE_2025_06_18),
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        match ok_list {
            McpHttpResponse::LegacySessionJson { value, session_id } => {
                assert_eq!(session_id, sid);
                let tools = value["result"]["tools"].as_array().ok_or("tools array")?;
                assert!(tools.iter().any(|t| t.get("outputSchema").is_some()));
            }
            other => return Err(format!("expected LegacySessionJson, got {other:?}").into()),
        }

        // Modern 2026-07-28 POST on same bridge works statelessly without Mcp-Session-Id.
        let mod_resp = bridge
            .handle_post(
                modern_post(json!({
                    "jsonrpc": "2.0",
                    "id": 6,
                    "method": "tools/list",
                    "params": { "_meta": modern_meta() }
                })),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        assert!(matches!(mod_resp, McpHttpResponse::Json(_)));

        // Legacy GET /mcp opens SSE stream; duplicate GET returns 409; DELETE cleans up session -> 404.
        let sse_res = bridge
            .handle_legacy_get(
                McpHttpSseRequest {
                    accept: Some("text/event-stream".to_string()),
                    mcp_protocol_version: Some(MCP_INITIALIZE_2025_06_18.to_string()),
                    mcp_session_id: Some(sid.clone()),
                    client_label: None,
                },
                Arc::clone(&cancel),
            )
            .map_err(|e| format!("{e:?}"))?;
        assert!(matches!(sse_res, McpHttpResponse::LegacySseStream { .. }));
        let dup_sse = bridge.handle_legacy_get(
            McpHttpSseRequest {
                accept: Some("text/event-stream".to_string()),
                mcp_protocol_version: Some(MCP_INITIALIZE_2025_06_18.to_string()),
                mcp_session_id: Some(sid.clone()),
                client_label: None,
            },
            Arc::clone(&cancel),
        );
        assert_eq!(dup_sse.err().map(|r| r.status_code), Some(409));

        bridge
            .handle_legacy_delete(Some(&sid))
            .map_err(|e| format!("{e:?}"))?;
        let after_del = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list", "params": {} }),
                    Some(&sid),
                    Some(MCP_INITIALIZE_2025_06_18),
                ),
                Arc::clone(&cancel),
            )
            .await;
        assert_eq!(
            after_del.err().map(|r| (r.status_code, r.code)),
            Some((404, "SESSION_NOT_FOUND".to_string()))
        );

        // 2025-03-26 session permits omitting MCP-Protocol-Version header and strips outputSchema.
        let init_2025 = bridge
            .handle_post(
                legacy_post(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 8,
                        "method": "initialize",
                        "params": { "protocolVersion": MCP_PROTOCOL_VERSION }
                    }),
                    None,
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        let sid_2025 = match init_2025 {
            McpHttpResponse::LegacySessionJson { session_id, value } => {
                assert_eq!(value["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
                session_id
            }
            other => return Err(format!("expected LegacySessionJson, got {other:?}").into()),
        };
        let _ = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} }),
                    Some(&sid_2025),
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        let tools_2025 = bridge
            .handle_post(
                legacy_post(
                    json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list", "params": {} }),
                    Some(&sid_2025),
                    None,
                ),
                Arc::clone(&cancel),
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        match tools_2025 {
            McpHttpResponse::LegacySessionJson { value, .. } => {
                let tools = value["result"]["tools"].as_array().ok_or("tools")?;
                assert!(tools.iter().all(|t| t.get("outputSchema").is_none()));
            }
            other => return Err(format!("expected LegacySessionJson, got {other:?}").into()),
        }
        bridge.shutdown_and_await().await;
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn p2_2_import_drawio_and_document_preview_only_with_zero_self_approval() -> TestResult {
    let (services, writer, dir) = setup_workspace("p2_2_import")?;
    let mut sess = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);

    // Export golden fixture to Draw.io XML first so we test genuine lossless/fidelity round-trip.
    let parsed_doc = p2a_schema::parse_yaml(GOLDEN_AWS)?;
    let cancel = AtomicCancelFlag::new();
    let exported_drawio = services.render_export().export_architecture(
        &parsed_doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Drawio,
            ..Default::default()
        },
        &cancel,
    )?;
    let drawio_xml = String::from_utf8(exported_drawio.output.bytes)?;

    let call = |s: &mut McpSession,
                id: i64,
                name: &str,
                args: Value|
     -> Result<Value, Box<dyn std::error::Error>> {
        let raw = s
            .handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "tools/call",
                    "params": {
                        "_meta": modern_meta(),
                        "name": name,
                        "arguments": args
                    }
                })
                .to_string(),
            )
            .ok_or("expected reply")?;
        Ok(serde_json::from_str(&raw)?)
    };

    // 1. p2a_import_drawio_preview persists ONLY pending_approval proposal, NEVER commits to documents!
    let imp_drawio = call(
        &mut sess,
        1,
        "p2a_import_drawio_preview",
        json!({ "xml": drawio_xml, "document_id": "imported-drawio-doc" }),
    )?;
    assert_eq!(
        imp_drawio["result"]["isError"], false,
        "unexpected: {imp_drawio}"
    );
    let sc = &imp_drawio["result"]["structuredContent"];
    assert_eq!(sc["status"], "pending_approval");
    assert_eq!(sc["committed"], false);
    assert_eq!(sc["requires_approval"], true);
    assert!(sc["fidelity_report"]["mapped_count"].as_u64().unwrap_or(0) > 0);
    assert!(sc["fidelity_report"]["unmapped_count"].is_u64());
    assert!(sc["fidelity_report"]["opaque_warnings"].is_array());
    assert!(sc["review_handoff"].is_object());
    let pid_drawio = sc["proposal_id"].as_str().ok_or("proposal_id")?.to_string();
    assert!(services
        .document_queries()
        .get_document("imported-drawio-doc")?
        .is_none());

    // Self-commit without human approval MUST fail!
    let self_commit = call(
        &mut sess,
        2,
        "p2a_commit_proposal",
        json!({
            "document_id": "imported-drawio-doc",
            "proposal_id": pid_drawio,
            "expected_document_revision": 0
        }),
    )?;
    assert_eq!(self_commit["result"]["isError"], true);
    assert_eq!(
        self_commit["result"]["structuredContent"]["error"]["code"],
        "APP_APPROVAL_REJECTED"
    );

    // Human approval -> MCP commit succeeds!
    services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: pid_drawio.clone(),
            document_id: Some("imported-drawio-doc".to_string()),
            decision: McpProposalDecision::MarkApproved {
                nonce: "human-nonce-drawio".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: None,
            expected_state_revision: None,
            now_epoch_secs: proposal_now(&services, &pid_drawio),
        })?;
    let ok_commit = call(
        &mut sess,
        3,
        "p2a_commit_proposal",
        json!({
            "document_id": "imported-drawio-doc",
            "proposal_id": pid_drawio,
            "expected_document_revision": 0
        }),
    )?;
    assert_eq!(
        ok_commit["result"]["isError"], false,
        "commit failed: {ok_commit}"
    );
    assert!(services
        .document_queries()
        .get_document("imported-drawio-doc")?
        .is_some());

    // 2. p2a_import_document_preview parses .p2a.yaml without saving directly to documents.
    let imp_doc = call(
        &mut sess,
        4,
        "p2a_import_document_preview",
        json!({ "content": GOLDEN_AWS, "format": "yaml", "document_id": "imported-yaml-doc" }),
    )?;
    assert_eq!(imp_doc["result"]["isError"], false, "unexpected: {imp_doc}");
    assert_eq!(
        imp_doc["result"]["structuredContent"]["status"],
        "pending_approval"
    );
    assert_eq!(imp_doc["result"]["structuredContent"]["committed"], false);
    assert!(services
        .document_queries()
        .get_document("imported-yaml-doc")?
        .is_none());

    // Oversize > 2 MiB rejected fail-closed.
    let huge = "a".repeat(2 * 1024 * 1024 + 10);
    let too_big = call(
        &mut sess,
        5,
        "p2a_import_document_preview",
        json!({ "content": huge }),
    )?;
    assert_eq!(too_big["result"]["isError"], true);
    assert_eq!(
        too_big["result"]["structuredContent"]["error"]["code"],
        "INPUT_TOO_LARGE"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn p2_2_export_sarif_and_multipage_zip_bundles_with_policy_glob_enforcement() -> TestResult {
    let (services, writer, dir) = setup_workspace("p2_2_exports")?;
    let mut doc = p2a_schema::parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "bundle-doc".to_string();
    let mut p2 = doc.pages[0].clone();
    p2.id = "page-2".to_string();
    p2.name = "Secondary Region".to_string();
    doc.pages.push(p2);
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        1_700_000_000,
    )?;

    let mut sess = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir);

    let export_call = |s: &mut McpSession,
                       id: i64,
                       fmt: &str,
                       out_path: &str|
     -> Result<Value, Box<dyn std::error::Error>> {
        let raw = s
            .handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "tools/call",
                    "params": {
                        "_meta": modern_meta(),
                        "name": "p2a_export_architecture",
                        "arguments": {
                            "document_id": "bundle-doc",
                            "format": fmt,
                            "out_relative_path": out_path
                        }
                    }
                })
                .to_string(),
            )
            .ok_or("expected reply")?;
        Ok(serde_json::from_str(&raw)?)
    };

    // 1. SARIF 2.1.0 export
    let sarif_res = export_call(&mut sess, 1, "sarif", "exports/review.sarif.json")?;
    assert_eq!(
        sarif_res["result"]["isError"], false,
        "sarif err: {sarif_res}"
    );
    let sarif_json: Value =
        serde_json::from_slice(&std::fs::read(dir.join("exports/review.sarif.json"))?)?;
    assert_eq!(sarif_json["version"], "2.1.0");
    assert_eq!(
        sarif_json["runs"][0]["tool"]["driver"]["name"],
        "prompt2aws"
    );

    // 2. Multi-page SVG ZIP bundle
    let svg_zip_res = export_call(&mut sess, 2, "svg_zip", "exports/diagrams-svg.zip")?;
    assert_eq!(
        svg_zip_res["result"]["isError"], false,
        "svg_zip err: {svg_zip_res}"
    );
    let svg_zip_bytes = std::fs::read(dir.join("exports/diagrams-svg.zip"))?;
    let mut svg_arch = zip::ZipArchive::new(Cursor::new(svg_zip_bytes))?;
    assert_eq!(svg_arch.len(), 3); // 2 pages + manifest.json
    assert!(svg_arch.by_name("manifest.json").is_ok());

    // 3. Multi-page PNG ZIP bundle
    let png_zip_res = export_call(&mut sess, 3, "png_zip", "exports/diagrams-png.zip")?;
    assert_eq!(
        png_zip_res["result"]["isError"], false,
        "png_zip err: {png_zip_res}"
    );
    let png_zip_bytes = std::fs::read(dir.join("exports/diagrams-png.zip"))?;
    let png_arch = zip::ZipArchive::new(Cursor::new(png_zip_bytes))?;
    assert_eq!(png_arch.len(), 3);

    // 4. Policy glob blocks export outside allowed pattern
    std::fs::create_dir_all(dir.join(".prompt2aws"))?;
    std::fs::write(
        dir.join(WORKSPACE_POLICY_REL_PATH),
        "schema_version: 1\nmcp:\n  allowed_export_globs:\n    - \"approved/*.sarif\"\n",
    )?;
    let blocked = export_call(&mut sess, 4, "sarif", "exports/blocked.sarif.json")?;
    assert_eq!(blocked["result"]["isError"], true);
    assert_eq!(
        blocked["result"]["structuredContent"]["error"]["code"],
        "PATH_POLICY_BLOCKED"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn p2_2_compact_resources_apps_theming_and_stdio_logging() -> TestResult {
    let (services, writer, dir) = setup_workspace("p2_2_polish")?;
    for idx in 1..=8 {
        let mut doc = p2a_schema::parse_yaml(GOLDEN_AWS)?;
        doc.meta.id = format!("doc-{idx:02}");
        services.document_commands().save_document(
            None,
            &doc,
            &ApprovalActor::CliUser,
            "seed",
            None,
            1_700_000_000,
        )?;
    }
    let mut sess = McpSession::with_config(
        Arc::clone(&services),
        writer,
        None,
        McpSessionConfig::default(),
    )
    .with_workspace_root(&dir)
    .with_mcp_apps_enabled(true);

    // 1. Registered tool count is 48 & import tools map to proposal-diff UI.
    assert_eq!(registered_tools().len(), 48);
    assert_eq!(
        ui_resource_uri_for_tool("p2a_import_drawio_preview"),
        Some(UI_URI_PROPOSAL_DIFF)
    );
    assert_eq!(
        ui_resource_uri_for_tool("p2a_import_document_preview"),
        Some(UI_URI_PROPOSAL_DIFF)
    );

    // 2. Compact resources/list: bounded to root static + at most 5 active /topology summaries.
    let rlist: Value = serde_json::from_str(
        &sess
            .handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "resources/list",
                    "params": { "_meta": modern_meta(), "limit": 200 }
                })
                .to_string(),
            )
            .ok_or("resources/list")?,
    )?;
    let uris: Vec<&str> = rlist["result"]["resources"]
        .as_array()
        .ok_or("resources")?
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    assert!(uris.contains(&"p2a://policy"));
    assert!(uris.contains(&"p2a://schemas/topology-patch"));
    let doc_uris: Vec<&&str> = uris
        .iter()
        .filter(|u| u.starts_with("p2a://documents/"))
        .collect();
    assert_eq!(
        doc_uris.len(),
        5,
        "expected bounded 5 active summaries, got {doc_uris:?}"
    );
    assert!(uris
        .iter()
        .all(|u| !u.ends_with("/review") && !u.ends_with("/pricing")));

    // 3. server/discover omits dead logging capability, while supporting com.google.antigravity/ui aux_pane when advertised.
    let disc: Value = serde_json::from_str(
        &sess
            .handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "server/discover",
                    "params": {
                        "_meta": {
                            META_CLIENT_CAPABILITIES_KEY: {
                                "extensions": {
                                    MCP_APPS_EXTENSION_ID: { "mimeTypes": [MCP_APP_MIME_TYPE] },
                                    ANTIGRAVITY_UI_EXTENSION_ID: { "displayModes": ["aux_pane"] }
                                }
                            }
                        }
                    }
                })
                .to_string(),
            )
            .ok_or("discover")?,
    )?;
    assert!(disc["result"]["capabilities"].get("logging").is_none());
    assert_eq!(
        disc["result"]["capabilities"]["extensions"][ANTIGRAVITY_UI_EXTENSION_ID]["displayModes"],
        json!(["aux_pane"])
    );

    let tools_agy: Value = serde_json::from_str(
        &sess
            .handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/list",
                    "params": {
                        "limit": 100,
                        "_meta": {
                            META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
                            META_CLIENT_CAPABILITIES_KEY: {
                                "extensions": {
                                    MCP_APPS_EXTENSION_ID: { "mimeTypes": [MCP_APP_MIME_TYPE] },
                                    ANTIGRAVITY_UI_EXTENSION_ID: { "displayModes": ["aux_pane"] }
                                }
                            }
                        }
                    }
                })
                .to_string(),
            )
            .ok_or("tools/list")?,
    )?;
    let imp_tool = tools_agy["result"]["tools"]
        .as_array()
        .ok_or("tools")?
        .iter()
        .find(|t| t["name"] == "p2a_import_drawio_preview")
        .ok_or("p2a_import_drawio_preview")?;
    assert_eq!(imp_tool["_meta"]["ui"]["resourceUri"], UI_URI_PROPOSAL_DIFF);
    assert_eq!(
        imp_tool["_meta"][ANTIGRAVITY_UI_EXTENSION_ID]["displayMode"],
        "aux_pane"
    );

    // 4. HTML invariants, light/dark theming, and structured cli_argv polish.
    assert!(DIAGRAM_VIEWER_HTML.len() < MAX_MCP_APP_HTML_BYTES);
    assert!(PROPOSAL_DIFF_HTML.len() < MAX_MCP_APP_HTML_BYTES);
    assert_eq!(
        validate_mcp_app_html_invariants(DIAGRAM_VIEWER_HTML),
        Ok(())
    );
    assert_eq!(validate_mcp_app_html_invariants(PROPOSAL_DIFF_HTML), Ok(()));
    assert!(DIAGRAM_VIEWER_HTML.contains("data-theme"));
    assert!(PROPOSAL_DIFF_HTML.contains("data-theme"));
    assert!(PROPOSAL_DIFF_HTML.contains("Inspect-only CLI argv"));

    // 5. Stdio notification sender / formatter emits redacted `notifications/message` cleanly.
    let shared = sess.shared_state();
    let frame = format_log_notification(
        &shared,
        McpLogLevel::Warning,
        "test",
        json!({ "secret": "AKIAIOSFODNN7EXAMPLE" }),
    )
    .ok_or("expected formatted log notification")?;
    assert!(!frame.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(frame.contains("notifications/message"));
    emit_mcp_log_notification(&shared, McpLogLevel::Warning, "test", json!({ "ok": true }));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
