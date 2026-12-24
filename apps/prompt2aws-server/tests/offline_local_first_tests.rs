//! Milestone R17-C3: Cold-start offline local-first HTTP Axum router integration tests.
//!
//! Boots `build_router` over a fresh temp workspace with offline configuration
//! (`disable_os_keyring: true`, `use_embedded_catalog_only: true`, deny-all
//! `OutboundNetPolicy`, zero Docker/AWS/AI/external DB) and exercises the full HTTP
//! lifecycle end-to-end.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::{OsEntropySource, OutboundNetPolicy};
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_r17_c3_srv_{label}_{}_{nanos}",
        std::process::id()
    ))
}

fn setup_offline_router(
    workspace_dir: &Path,
) -> Result<(axum::Router, String), Box<dyn std::error::Error>> {
    let cfg = P2aConfig {
        workspace_dir: workspace_dir.to_path_buf(),
        db_path: workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        iac_cli_binary: None,
        outbound_net_policy_override: Some(OutboundNetPolicy::with_allowed_https_hosts(
            Vec::new(),
            false,
        )),
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    })?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    Ok((build_router(state), token))
}

async fn send_json(
    app: &axum::Router,
    method: &str,
    token: &str,
    uri: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:47831")
        .header("content-type", "application/json")
        .header("x-p2a-token", token);
    let req = match body {
        Some(v) => builder.body(Body::from(serde_json::to_vec(&v)?))?,
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

struct EgressTrapServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    _handle: thread::JoinHandle<()>,
}

impl Drop for EgressTrapServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.addr);
    }
}

fn spawn_egress_trap_server() -> Result<EgressTrapServer, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_srv = Arc::clone(&hits);
    let stop_srv = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while let Ok((mut sock, _)) = listener.accept() {
            if stop_srv.load(Ordering::SeqCst) {
                break;
            }
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 500 Trap Hit\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    Ok(EgressTrapServer {
        addr,
        hits,
        stop,
        _handle: handle,
    })
}

#[tokio::test]
async fn server_cold_start_offline_local_first_routes_end_to_end() -> TestResult {
    let ws_dir = unique_temp_dir("lifecycle");
    let _ = fs::remove_dir_all(&ws_dir);
    let (app, token) = setup_offline_router(&ws_dir)?;

    // 0. Health check works offline.
    let (st_health, health) = send_json(&app, "GET", &token, "/api/v1/health", None).await?;
    assert_eq!(st_health, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["catalog_asset_mode"], "metadata-only");

    // 1. POST /api/v1/documents (create project) + GET /api/v1/documents + POST /documents/from-sample.
    let initial_doc = json!({
        "schema_version": 1,
        "meta": {
            "id": "offline_http_doc",
            "title": "Offline HTTP Core Diagram",
            "default_region": "us-east-1"
        },
        "pages": [{
            "id": "page_main",
            "name": "Primary",
            "direction": "LR",
            "profiles": ["aws"],
            "topology": {
                "containers": [],
                "nodes": [],
                "edges": []
            }
        }]
    });
    let (st_create, create_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": null,
            "summary": "Initial offline save",
            "document": initial_doc
        })),
    )
    .await?;
    assert_eq!(st_create, StatusCode::OK, "create failed: {create_body}");
    assert_eq!(create_body["document"]["document_revision"], 0);

    let (st_list, list_body) = send_json(&app, "GET", &token, "/api/v1/documents", None).await?;
    assert_eq!(st_list, StatusCode::OK);
    assert!(list_body["documents"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|d| d["id"] == "offline_http_doc")));

    let (st_sample, sample_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/from-sample",
        Some(json!({
            "sample_id": "ha_three_tier",
            "document_id": "offline_http_sample"
        })),
    )
    .await?;
    assert_eq!(
        st_sample,
        StatusCode::OK,
        "from-sample failed: {sample_body}"
    );
    assert_eq!(sample_body["is_example"], true);

    // 2. /pages CRUD: add -> rename -> add temp -> delete page.
    let (st_add_pg, add_pg) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/pages",
        Some(json!({
            "expected_document_revision": 0,
            "name": "Workers",
            "direction": "LR"
        })),
    )
    .await?;
    assert_eq!(st_add_pg, StatusCode::OK, "add page failed: {add_pg}");
    assert_eq!(add_pg["document_revision"], 1);
    let page2_id = add_pg["page_id"]
        .as_str()
        .ok_or("missing page_id")?
        .to_string();

    let (st_ren_pg, ren_pg) = send_json(
        &app,
        "PATCH",
        &token,
        &format!("/api/v1/documents/offline_http_doc/pages/{page2_id}"),
        Some(json!({
            "expected_document_revision": 1,
            "name": "Async Workers"
        })),
    )
    .await?;
    assert_eq!(st_ren_pg, StatusCode::OK, "rename page failed: {ren_pg}");
    assert_eq!(ren_pg["document_revision"], 2);

    let (st_tmp_pg, tmp_pg) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/pages",
        Some(json!({
            "expected_document_revision": 2,
            "name": "Temp"
        })),
    )
    .await?;
    assert_eq!(st_tmp_pg, StatusCode::OK);
    let tmp_pg_id = tmp_pg["page_id"]
        .as_str()
        .ok_or("missing temp page_id")?
        .to_string();

    let (st_del_pg, del_pg) = send_json(
        &app,
        "DELETE",
        &token,
        &format!("/api/v1/documents/offline_http_doc/pages/{tmp_pg_id}"),
        Some(json!({
            "expected_document_revision": 3,
            "approved": false
        })),
    )
    .await?;
    assert_eq!(st_del_pg, StatusCode::OK, "delete page failed: {del_pg}");
    assert_eq!(del_pg["document_revision"], 4);

    // 3. /commands/add-element (containers + nodes + edge).
    let (st_c1, c1) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/add-element",
        Some(json!({
            "expected_document_revision": 4,
            "page_id": "page_main",
            "element_type": "container",
            "container_kind": "aws_cloud",
            "label": "AWS Cloud"
        })),
    )
    .await?;
    assert_eq!(st_c1, StatusCode::OK, "add aws_cloud failed: {c1}");
    let cloud_id = c1["added_id"]
        .as_str()
        .ok_or("missing cloud_id")?
        .to_string();

    let (st_c2, c2) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/add-element",
        Some(json!({
            "expected_document_revision": 5,
            "page_id": "page_main",
            "element_type": "container",
            "container_kind": "vpc",
            "label": "Main VPC",
            "preferred_parent_id": cloud_id
        })),
    )
    .await?;
    assert_eq!(st_c2, StatusCode::OK);
    let vpc_id = c2["added_id"].as_str().ok_or("missing vpc_id")?.to_string();

    let (st_c3, c3) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/add-element",
        Some(json!({
            "expected_document_revision": 6,
            "page_id": "page_main",
            "element_type": "container",
            "container_kind": "private_subnet",
            "label": "App Subnet",
            "preferred_parent_id": vpc_id
        })),
    )
    .await?;
    assert_eq!(st_c3, StatusCode::OK);
    let subnet_id = c3["added_id"]
        .as_str()
        .ok_or("missing subnet_id")?
        .to_string();

    let (st_n1, n1) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/add-element",
        Some(json!({
            "expected_document_revision": 7,
            "page_id": "page_main",
            "element_type": "node",
            "slug": "aws-lambda",
            "label": "API Lambda",
            "preferred_parent_id": subnet_id
        })),
    )
    .await?;
    assert_eq!(st_n1, StatusCode::OK);
    let lambda_id = n1["added_id"]
        .as_str()
        .ok_or("missing lambda_id")?
        .to_string();

    let (st_n2, n2) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/add-element",
        Some(json!({
            "expected_document_revision": 8,
            "page_id": "page_main",
            "element_type": "node",
            "slug": "amazon-dynamodb",
            "label": "Orders Table",
            "preferred_parent_id": vpc_id,
            "quick_connect_from": {
                "source_node_id": lambda_id,
                "edge_label": "WriteItem"
            }
        })),
    )
    .await?;
    assert_eq!(st_n2, StatusCode::OK);
    assert!(n2["added_edge_id"].is_string());

    // 4. /commands/duplicate.
    let (st_dup, dup) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/commands/duplicate",
        Some(json!({
            "expected_document_revision": 9,
            "source_page_id": "page_main",
            "target_page_id": "page_main",
            "selected_container_ids": [],
            "selected_node_ids": [lambda_id]
        })),
    )
    .await?;
    assert_eq!(st_dup, StatusCode::OK, "duplicate failed: {dup}");
    assert_eq!(dup["summary"]["document_revision"], 10);
    assert_eq!(
        dup["document"]["pages"][0]["topology"]["nodes"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );

    // 5. GET /layout.
    let (st_layout, layout_body) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/offline_http_doc/layout",
        None,
    )
    .await?;
    assert_eq!(st_layout, StatusCode::OK);
    assert_eq!(layout_body["layouts"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        layout_body["validation"]["errors"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        0
    );

    // 6. /undo and /redo.
    let (st_undo, undo_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/undo",
        Some(json!({ "expected_document_revision": 10 })),
    )
    .await?;
    assert_eq!(st_undo, StatusCode::OK, "undo failed: {undo_body}");
    assert_eq!(undo_body["document"]["document_revision"], 11);
    assert_eq!(
        undo_body["document"]["pages"][0]["topology"]["nodes"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(undo_body["history_cursor"]["can_redo"], true);

    let (st_redo, redo_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/redo",
        Some(json!({ "expected_document_revision": 11 })),
    )
    .await?;
    assert_eq!(st_redo, StatusCode::OK, "redo failed: {redo_body}");
    assert_eq!(redo_body["document"]["document_revision"], 12);
    assert_eq!(
        redo_body["document"]["pages"][0]["topology"]["nodes"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );

    // 7. GET /review (Well-Architected + offline pricing).
    let (st_rev, rev_body) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/offline_http_doc/review?budget=500",
        None,
    )
    .await?;
    assert_eq!(st_rev, StatusCode::OK, "review failed: {rev_body}");
    assert!(rev_body["bundle"]["review"]["ruleset_hash"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    assert!(rev_body["bundle"]["pricing"]["total_monthly_usd_est"].is_number());

    // 8. POST /workbench/simulate (bounded offline simulation).
    let (st_sim, sim_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/workbench/simulate",
        Some(json!({
            "page_id": "page_main",
            "seed": 42,
            "initial_requests": 80,
            "max_events": 4000
        })),
    )
    .await?;
    assert_eq!(st_sim, StatusCode::OK, "simulate failed: {sim_body}");
    assert_eq!(sim_body["provenance"]["seed"], 42);
    assert_eq!(sim_body["simulation"]["status"], "succeeded");

    // 9. GET /workbench/terraform (+ CloudFormation & CDK formats).
    let (st_tf, tf_body) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/offline_http_doc/workbench/terraform?page_id=page_main",
        None,
    )
    .await?;
    assert_eq!(st_tf, StatusCode::OK, "terraform failed: {tf_body}");
    assert!(tf_body["bundle"]["files"]["main.tf"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    let (st_cfn, cfn_body) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/offline_http_doc/workbench/terraform?format=cloudformation&page_id=page_main",
        None,
    )
    .await?;
    assert_eq!(st_cfn, StatusCode::OK);
    assert!(cfn_body["bundle"]["files"]
        .as_object()
        .is_some_and(|m| !m.is_empty()));

    let (st_cdk, cdk_body) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/offline_http_doc/workbench/terraform?format=cdk&page_id=page_main",
        None,
    )
    .await?;
    assert_eq!(st_cdk, StatusCode::OK);
    assert!(cdk_body["bundle"]["files"]
        .as_object()
        .is_some_and(|m| !m.is_empty()));

    // 10. POST /export for svg (zero <foreignObject>), drawio, mermaid, yaml, json.
    let (st_svg, svg_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/export",
        Some(json!({ "format": "svg", "page_id": "page_main" })),
    )
    .await?;
    assert_eq!(st_svg, StatusCode::OK, "svg export failed: {svg_body}");
    let svg_str = svg_body["content"]["data"]
        .as_str()
        .ok_or("missing svg data")?;
    assert!(svg_str.contains("<svg"));
    assert!(
        !svg_str.contains("<foreignObject") && !svg_str.contains("foreignObject"),
        "HTTP SVG export MUST NOT contain <foreignObject>"
    );

    let (st_drawio, drawio_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/export",
        Some(json!({ "format": "drawio", "page_id": "page_main" })),
    )
    .await?;
    assert_eq!(st_drawio, StatusCode::OK);
    assert!(drawio_body["content"]["data"]
        .as_str()
        .is_some_and(|s| s.contains("<mxfile") && s.contains("<mxGraphModel")));

    let (st_mmd, mmd_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/offline_http_doc/export",
        Some(json!({ "format": "mermaid", "page_id": "page_main" })),
    )
    .await?;
    assert_eq!(st_mmd, StatusCode::OK);
    assert!(mmd_body["content"]["data"]
        .as_str()
        .is_some_and(|s| s.contains("flowchart") || s.contains("graph ")));

    for fmt in ["yaml", "json"] {
        let (st_fmt, fmt_body) = send_json(
            &app,
            "POST",
            &token,
            "/api/v1/documents/offline_http_doc/export",
            Some(json!({ "format": fmt })),
        )
        .await?;
        assert_eq!(st_fmt, StatusCode::OK, "export {fmt} failed");
        assert!(fmt_body["content"]["data"]
            .as_str()
            .is_some_and(|s| s.contains("offline_http_doc")));
    }

    // 11. Denied-egress HTTP checks fail closed without touching trap socket.
    let trap = spawn_egress_trap_server()?;
    let (st_ai_compat, ai_compat_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/session/models/test",
        Some(json!({
            "protocol": "openai_compatible",
            "model_id": "test-model",
            "base_url": "https://openrouter.ai/api/v1",
            "api_key": "sk-offline-dummy"
        })),
    )
    .await?;
    assert_eq!(st_ai_compat, StatusCode::OK);
    assert_eq!(ai_compat_body["ok"], false);
    assert_eq!(ai_compat_body["status"], "invalid_url");

    let (st_ollama, ollama_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/session/models/test",
        Some(json!({
            "protocol": "ollama",
            "model_id": "llama3.1:8b",
            "base_url": format!("http://127.0.0.1:{}", trap.addr.port())
        })),
    )
    .await?;
    assert_eq!(st_ollama, StatusCode::OK);
    assert_eq!(ollama_body["ok"], false);
    assert_eq!(ollama_body["status"], "invalid_url");

    let (st_disc_trap, _) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/preview",
        Some(json!({
            "target": "ministack-live",
            "region": "us-east-1",
            "ministack_endpoint": format!("http://127.0.0.1:{}", trap.addr.port())
        })),
    )
    .await?;
    assert_eq!(st_disc_trap, StatusCode::FORBIDDEN);
    assert_eq!(
        trap.hits.load(Ordering::SeqCst),
        0,
        "HTTP denied-egress calls MUST NOT attempt any TCP egress"
    );

    drop(app);
    let _ = fs::remove_dir_all(&ws_dir);
    Ok(())
}
