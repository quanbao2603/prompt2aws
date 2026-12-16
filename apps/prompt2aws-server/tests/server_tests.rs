//! Integration tests for `prompt2aws-server` security middleware, CAS concurrency,
//! layout patching, AI preview/commit, version restore, and export (`phase-5` §3 5C).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig};
use p2a_ports::{ApprovalActor, ApprovalToken};
use p2a_schema::{fingerprint_full, fingerprint_topology, parse_yaml};
use p2a_security::{OsEntropySource, OutboundNetPolicy};
use prompt2aws_server::state::ROTATED_TOKEN_GRACE_SECS;
use prompt2aws_server::{
    build_router, generate_session_token_with, is_allowed_host, is_allowed_origin, ServerState,
};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn fresh_token() -> String {
    generate_session_token_with(&OsEntropySource)
        .ok()
        .unwrap_or_else(|| unreachable!())
}

async fn read_http_request_full(sock: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt as _;

    const MAX_REQ_BYTES: usize = 256 * 1024;
    let mut req_buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        let room = MAX_REQ_BYTES.saturating_sub(req_buf.len());
        req_buf.extend_from_slice(&tmp[..n.min(room)]);
        if header_end.is_none() {
            if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let hdr_str = String::from_utf8_lossy(&req_buf[..pos]);
                for line in hdr_str.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
                header_end = Some(pos + 4);
            }
        }
        if let Some(he) = header_end {
            if req_buf.len() >= he.saturating_add(content_len) || req_buf.len() >= MAX_REQ_BYTES {
                break;
            }
        } else if req_buf.len() >= MAX_REQ_BYTES {
            break;
        }
    }
    String::from_utf8_lossy(&req_buf).to_string()
}

async fn write_http_response_close(
    sock: &mut tokio::net::TcpStream,
    status_line: &str,
    extra_headers: &str,
    body: &str,
) {
    use tokio::io::AsyncWriteExt as _;

    let resp = format!(
        "HTTP/1.1 {status_line}\r\n{extra_headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len(),
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.flush().await;
    let _ = sock.shutdown().await;
}

fn make_test_app() -> (axum::Router, String) {
    let dir = std::env::temp_dir().join("p2a_server_int_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(state), token)
}

#[tokio::test]
async fn server_rejects_missing_token_foreign_origin_and_foreign_host() {
    let (app, token) = make_test_app();

    // Missing token -> 401
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // Foreign Origin (CSRF) -> 403
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("origin", "https://evil.example.com")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Foreign Host (DNS rebinding) -> 403
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "attacker.example.com:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Valid loopback Host + Origin + X-P2A-Token -> 200
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("origin", "http://127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn server_full_http_flow_save_layout_patch_conflict_ai_restore_and_export() {
    let (app, token) = make_test_app();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let orig_topo_fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let orig_full_fp = fingerprint_full(&doc).ok().unwrap_or_default();

    // 1. Save Golden Fixture #1
    let save_body = serde_json::json!({
        "expected_document_revision": null,
        "summary": "Initial load",
        "document": doc
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(save_body.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let save_bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let save_json: serde_json::Value = serde_json::from_slice(&save_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let initial_version_id = save_json["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!initial_version_id.is_empty());

    // 2. Apply LayoutPatch (pins cloudfront, keeps topology_fingerprint unchanged!)
    let patch_body = serde_json::json!({
        "expected_document_revision": 0,
        "patch": {
            "patch_kind": "layout",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_full_fingerprint": orig_full_fp,
            "source": { "actor": "canvas", "request_id": "drag-1" },
            "operations": [{
                "op": "pin_node",
                "id": "cloudfront",
                "position": { "x": 384.0, "y": 192.0 }
            }]
        }
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(patch_body.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let lp_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let lp_json: serde_json::Value = serde_json::from_slice(&lp_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(lp_json["summary"]["document_revision"], 1);
    assert_eq!(lp_json["summary"]["topology_fingerprint"], orig_topo_fp);

    // 3. Stale expected_document_revision=0 returns 409 Conflict!
    let stale_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(patch_body.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_resp.status(), StatusCode::CONFLICT);

    // 4. AI propose (offline mock) -> preview only -> commit with approved=true
    let ai_req = serde_json::json!({
        "prompt": "Add worker Lambda",
        "provider": "mock"
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(ai_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let prop_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let prop_json: serde_json::Value = serde_json::from_slice(&prop_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_json["committed"], false);
    let proposal_id = prop_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let commit_req = serde_json::json!({
        "proposal_id": proposal_id,
        "expected_document_revision": 1,
        "expected_topology_fingerprint": orig_topo_fp,
        "approved": true
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(commit_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);

    // 5. Export SVG verifies zero <foreignObject>
    let exp_req = serde_json::json!({ "format": "svg" });
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(exp_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let exp_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let exp_json: serde_json::Value = serde_json::from_slice(&exp_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svg = exp_json["content"]["data"].as_str().unwrap_or_default();
    assert!(svg.contains("<svg "));
    assert!(!svg.contains("foreignObject"));
}

#[tokio::test]
async fn server_rejects_query_tokens_dns_rebinding_and_enforces_token_rotation_and_expiry() {
    let dir = std::env::temp_dir().join("p2a_server_r8_token_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token1 = fresh_token();
    let state = ServerState::new(container.services(), token1.clone(), None);
    let app = build_router(Arc::clone(&state));

    // Query-string token leak MUST be rejected with 401 even if header is present.
    let q_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/health?token={token1}"))
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token1)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(q_resp.status(), StatusCode::UNAUTHORIZED);

    // DNS rebinding Host `127.0.0.1.evil.com` MUST be rejected with 403.
    let rebind = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1.evil.com:47831")
                .header("x-p2a-token", &token1)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rebind.status(), StatusCode::FORBIDDEN);

    // Rotate session token: new token works and sets no-referrer / nosniff headers.
    let token2 = fresh_token();
    state.session_auth.rotate_session_token(token2.clone(), 600);
    let rotated = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token2)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rotated.status(), StatusCode::OK);
    assert_eq!(
        rotated
            .headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        rotated
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // Expired token MUST be rejected with 401.
    state.session_auth.expire_session_token_now();
    let expired = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token2)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(expired.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn server_serves_static_web_assets_and_blocks_traversal() {
    let dir = std::env::temp_dir().join("p2a_server_static_assets_test");
    let _ = std::fs::remove_dir_all(&dir);
    let assets_dir = dir.join("assets");
    let _ = std::fs::create_dir_all(&assets_dir);
    let _ = std::fs::write(
        dir.join("index.html"),
        "<!doctype html><html><head></head><body><div id=\"root\"></div></body></html>",
    );
    let _ = std::fs::write(assets_dir.join("app.js"), "console.log('ok');");

    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let state = ServerState::new(container.services(), fresh_token(), Some(dir.clone()));
    let app = build_router(state);

    // Missing Host header on static assets MUST be rejected with 403 (P0-4).
    let missing_host = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_host.status(), StatusCode::FORBIDDEN);

    let ok_js = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_js.status(), StatusCode::OK);
    assert_eq!(
        ok_js
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/javascript; charset=utf-8")
    );

    let traversal = app
        .oneshot(
            Request::builder()
                .uri("/assets/../../Cargo.toml")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        traversal.status() == StatusCode::FORBIDDEN || traversal.status() == StatusCode::NOT_FOUND
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_sprint1_from_sample_import_yaml_and_topology_patch_with_cas() {
    let (app, token) = make_test_app();

    // 1. POST /api/v1/documents/from-sample creates golden fixture
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "sample_id": "aws_workload_discovery" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let sample_json: serde_json::Value = serde_json::from_slice(&body_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_id = sample_json["summary"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let topo_fp = sample_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!doc_id.is_empty());
    assert!(!topo_fp.is_empty());
    assert!(sample_json["layouts"].is_array());

    // 2. POST /api/v1/documents/{id}/topology-patch updates label + increments revision
    let topo_patch = serde_json::json!({
        "expected_document_revision": 0,
        "patch": {
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": topo_fp,
            "summary": "Rename CloudFront node",
            "source": { "actor": "canvas", "request_id": "web-upd-1" },
            "operations": [{
                "op": "update_node",
                "id": "cloudfront",
                "changes": { "label": "Edge CloudFront CDN" }
            }]
        }
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/documents/{doc_id}/topology-patch"))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(topo_patch.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let patch_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let patch_json: serde_json::Value = serde_json::from_slice(&patch_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(patch_json["summary"]["document_revision"], 1);

    // 3. Stale revision on topology-patch -> 409 Conflict
    let stale = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/documents/{doc_id}/topology-patch"))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(topo_patch.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale.status(), StatusCode::CONFLICT);

    // 4. POST /api/v1/documents/import-yaml validates and persists .p2a.yaml
    let import_req = serde_json::json!({
        "content": GOLDEN_AWS,
        "format": "yaml",
        "save": true,
        "document_id_override": "imported_yaml_doc"
    });
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/import-yaml")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(import_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let imp_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let imp_json: serde_json::Value = serde_json::from_slice(&imp_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(imp_json["saved"], true);
    assert_eq!(imp_json["summary"]["id"], "imported_yaml_doc");
}

#[tokio::test]
async fn server_sprint1_ai_generate_preview_and_approve_commit_creates_new_doc() {
    let (app, token) = make_test_app();

    let gen_req = serde_json::json!({
        "prompt": "Build a serverless AWS API with Lambda and DynamoDB",
        "provider": "mock",
        "document_id": "ai_generated_new",
        "document_title": "AI Serverless Stack"
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(gen_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let gen_bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let gen_json: serde_json::Value = serde_json::from_slice(&gen_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_json["committed"], false);
    let proposal_id = gen_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let base_fp = gen_json["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(!proposal_id.is_empty());

    // Approve & commit brand-new generated doc
    let commit_req = serde_json::json!({
        "proposal_id": proposal_id,
        "expected_document_revision": 0,
        "expected_topology_fingerprint": base_fp,
        "approved": true
    });
    let commit_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/ai_generated_new/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(commit_req.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(commit_resp.status(), StatusCode::OK);

    // Verify new document now exists in GET /api/v1/documents/ai_generated_new
    let get_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/ai_generated_new")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn server_sprint1_workbench_terraform_pricing_simulate_and_discovery_preview() {
    let (app, token) = make_test_app();

    // Seed sample doc first
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "aws_workload_discovery",
                        "document_id": "wb_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);

    // 1. Terraform HCL baseline
    let tf_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/wb_doc/workbench/terraform")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_resp.status(), StatusCode::OK);
    let tf_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(tf_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_json["bundle"]["requires_approval"], true);
    assert!(tf_json["bundle"]["files"]["main.tf"].is_string());

    // 2. Offline Pricing
    let pr_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/wb_doc/workbench/pricing")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(pr_resp.status(), StatusCode::OK);
    let pr_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(pr_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(
        pr_json["pricing"]["total_monthly_usd_est"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0
    );

    // 3. Bounded Simulation
    let sim_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wb_doc/workbench/simulate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "seed": 42, "initial_requests": 100, "max_events": 10000 })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sim_resp.status(), StatusCode::OK);
    let sim_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(sim_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(sim_json["simulation"]["metrics"]["seed"], 42);

    // 4. Read-only Discovery Preview
    let disc_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/discovery/preview")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "target": "mock", "region": "us-east-1" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_resp.status(), StatusCode::OK);
    let disc_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(disc_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_json["requires_approval"], true);
}

#[tokio::test]
async fn server_sprint1_byok_ram_only_never_exposes_secrets_and_sse_events_connects() {
    let (app, token) = make_test_app();

    // Set volatile RAM-only OpenAI key
    let secret_val = "sk-live-super-secret-value-9999";
    let set_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "openai", "api_key": secret_val }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(set_resp.status(), StatusCode::OK);
    let set_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(set_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!set_raw.contains(secret_val));
    assert!(set_raw.contains("\"openai\":true"));

    // GET /api/v1/session/byok returns booleans only
    let get_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_resp.status(), StatusCode::OK);
    let get_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(get_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!get_raw.contains(secret_val));
    assert!(get_raw.contains("\"openai\":true"));

    // GET /api/v1/events returns text/event-stream
    let sse_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/events")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert!(sse_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .contains("text/event-stream"));
}

#[tokio::test]
async fn server_hardening_concurrent_web_and_external_writer_cas_and_error_envelopes() {
    let dir = std::env::temp_dir().join("p2a_hardening_s2_two_writer_web_mcp");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("shared.sqlite");

    let cfg_web = p2a_infrastructure::P2aConfig {
        workspace_dir: dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    };
    let cfg_mcp = p2a_infrastructure::P2aConfig {
        workspace_dir: dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    };

    let container_web = AppContainer::build(AppContainerConfig::from_p2a_config(cfg_web))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let container_mcp = AppContainer::build(AppContainerConfig::from_p2a_config(cfg_mcp))
        .ok()
        .unwrap_or_else(|| unreachable!());

    let token = fresh_token();
    let app = build_router(ServerState::new(
        container_web.services(),
        token.clone(),
        None,
    ));

    // 1. Web server creates sample document at rev 0.
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "shorthand_single_page",
                        "document_id": "shared_cas_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);
    let seed_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(seed.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let orig_full_fp = seed_json["full_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 2. External writer (MCP/CLI sharing the same SQLite DB) updates document rev 0 -> rev 1.
    let mut external_doc = container_mcp
        .services
        .document_queries()
        .get_document("shared_cas_doc")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    external_doc.meta.title = "Updated by MCP Writer".to_string();
    external_doc.document_revision = 1;
    let (ext_saved, _) = container_mcp
        .services
        .document_commands()
        .save_document(
            Some(0),
            &external_doc,
            &ApprovalActor::McpAgent {
                client: "external-test".to_string(),
            },
            "External MCP write",
            None,
            1_700_000_010,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ext_saved.document_revision, 1);

    // 3. Web writer attempts stale rev 0 layout patch -> MUST get 409 Conflict with structured JSON error envelope!
    let stale_patch = serde_json::json!({
        "expected_document_revision": 0,
        "patch": {
            "patch_kind": "layout",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_full_fingerprint": orig_full_fp,
            "source": { "actor": "canvas", "request_id": "web-stale-1" },
            "operations": [{
                "op": "pin_node",
                "id": "api_gw",
                "position": { "x": 128.0, "y": 128.0 }
            }]
        }
    });
    let conflict = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/shared_cas_doc/layout-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(stale_patch.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let conflict_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(conflict.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(conflict_json["code"].is_string());
    assert!(conflict_json["message"].is_string());

    // 4. Missing document returns structured 404 envelope; missing token on SSE returns 401 envelope.
    let not_found = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/does_not_exist_doc")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
    let nf_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(not_found.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(nf_json["code"].is_string());

    let sse_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/events")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sse_unauth.status(), StatusCode::UNAUTHORIZED);

    // 5. SSE subscriber connects and disconnects cleanly without blocking subsequent health calls.
    {
        let sse = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/events")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(sse.status(), StatusCode::OK);
        drop(sse);
    }
    let health_after = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(health_after.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_eca_review_iac_validate_drift_compare_and_import_preview() {
    let (app, token) = make_test_app();

    // 1. Seed Golden #1 document via /documents/from-sample
    let sample_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "aws_workload_discovery",
                        "document_id": "eca_server_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(sample_resp.status(), StatusCode::OK);

    // 2. GET /api/v1/documents/eca_server_doc/review?budget=300
    let rev_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/eca_server_doc/review?budget=300")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let rev_bytes = axum::body::to_bytes(rev_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let rev_json: serde_json::Value = serde_json::from_slice(&rev_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(rev_json["bundle"]["review"]["findings"].is_array());
    assert!(rev_json["bundle"]["markdown_report"]
        .as_str()
        .unwrap_or_default()
        .contains("Well-Architected"));

    // 3. POST /api/v1/documents/eca_server_doc/iac/validate (auto-generated Terraform)
    let val_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/eca_server_doc/iac/validate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from("{}"))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(val_resp.status(), StatusCode::OK);
    let val_bytes = axum::body::to_bytes(val_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let val_json: serde_json::Value = serde_json::from_slice(&val_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(val_json["report"]["valid"], true);

    // 4. POST /api/v1/documents/eca_server_doc/drift/compare
    let drift_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/eca_server_doc/drift/compare")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "source_kind": "terraform",
                        "source_id": "prod.tf",
                        "content": "resource \"aws_s3_bucket\" \"analytics\" { bucket = \"analytics-data\" }"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drift_resp.status(), StatusCode::OK);
    let drift_bytes = axum::body::to_bytes(drift_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let drift_json: serde_json::Value = serde_json::from_slice(&drift_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drift_json["requires_approval"], true);
    assert!(drift_json["comparison"]["drift"]["items"].is_array());

    // 5. POST /api/v1/import/iac-preview (CloudFormation)
    let imp_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/import/iac-preview")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "source_kind": "cloudformation",
                        "source_id": "stack.yaml",
                        "content": "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  DataBucket:\n    Type: AWS::S3::Bucket\n"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(imp_resp.status(), StatusCode::OK);
    let imp_bytes = axum::body::to_bytes(imp_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let imp_json: serde_json::Value = serde_json::from_slice(&imp_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(imp_json["requires_approval"], true);
    assert_eq!(imp_json["preview"]["mapped_count"], 1);
}

#[tokio::test]
async fn server_examples_reset_and_save_copy_persists_user_project() {
    let (app, token) = make_test_app();

    // 1. Create the new High-Availability 3-Tier AWS example and Event-Driven EDA example + Blank user project.
    for (sample_id, expect_example) in [
        ("ha_three_tier", true),
        ("event_driven_eda", true),
        ("blank", false),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/from-sample")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({ "sample_id": sample_id }).to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let json: serde_json::Value = serde_json::from_slice(&bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(json["is_example"], expect_example);
        assert!(json["layouts"].as_array().is_some_and(|a| !a.is_empty()));
    }

    // 2. Delete a node from sample_ha_three_tier via /topology-patch, confirm node count drops.
    let get_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/sample_ha_three_tier/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_before.status(), StatusCode::OK);
    let before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(get_before.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let initial_node_count = before_json["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0);
    assert!(initial_node_count >= 5);
    let topo_fp = before_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let rev = before_json["document_revision"].as_u64().unwrap_or(0);
    let page_id = before_json["document"]["pages"][0]["id"]
        .as_str()
        .unwrap_or("page_ha")
        .to_string();

    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/sample_ha_three_tier/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": rev,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": page_id,
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Delete rds_primary for reset test",
                            "source": { "actor": "canvas", "request_id": "test-del-1" },
                            "operations": [
                                { "op": "delete_node", "id": "rds_primary", "cascade": true }
                            ]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        del_json["document"]["pages"][0]["topology"]["nodes"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        initial_node_count - 1
    );

    // 3. POST /reset-sample restores the example back to its pristine original nodes.
    let reset_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/sample_ha_three_tier/reset-sample")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(reset_resp.status(), StatusCode::OK);
    let reset_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(reset_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(reset_json["reset"], true);
    assert_eq!(
        reset_json["document"]["pages"][0]["topology"]["nodes"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        initial_node_count
    );

    // 4. POST /save-copy creates a persistent user project that rejects /reset-sample.
    let copy_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/sample_ha_three_tier/save-copy")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(copy_resp.status(), StatusCode::OK);
    let copy_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(copy_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let copy_id = copy_json["summary"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(copy_id.starts_with("my_ha_three_tier_"));
    let copy_tags = copy_json["document"]["meta"]["tags"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(!copy_tags.iter().any(|t| t == "p2a-example"));
    assert!(copy_tags.iter().any(|t| t == "user-project"));

    let bad_reset = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/documents/{copy_id}/reset-sample"))
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_reset.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn server_ai_5_pillar_upgrade_byok_test_preview_selection_sse_progress_and_vision() {
    let dir = std::env::temp_dir().join("p2a_server_ai_5_pillar_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let mut sse_rx = state.sse_hub.subscribe();
    let app = build_router(Arc::clone(&state));

    // 1. BYOK supports bedrock + openai_compatible with SSRF-validated custom base_url
    let bad_byok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider": "openai_compatible",
                        "api_key": "sk-or-secret-value-1234",
                        "base_url": "http://169.254.169.254/latest/meta-data/"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_byok.status(), StatusCode::BAD_REQUEST);

    let ok_compat_byok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider": "openai_compatible",
                        "api_key": "sk-or-secret-value-1234",
                        "base_url": "https://openrouter.ai/api/v1/chat/completions"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_compat_byok.status(), StatusCode::OK);
    let byok_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(ok_compat_byok.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!byok_raw.contains("sk-or-secret-value-1234"));
    let byok_json: serde_json::Value = serde_json::from_str(&byok_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(byok_json["providers"]["openai_compatible"], true);
    assert_eq!(
        byok_json["openai_compatible_base_url"],
        "https://openrouter.ai/api/v1/chat/completions"
    );

    // Clearing openai_compatible with explicit null base_url resets BOTH key and base URL from RAM.
    let clear_compat = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider": "openai_compatible",
                        "api_key": null,
                        "base_url": null
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(clear_compat.status(), StatusCode::OK);
    let cleared_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(clear_compat.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(cleared_json["providers"]["openai_compatible"], false);
    assert!(cleared_json["openai_compatible_base_url"].is_null());

    // Confirm GET /api/v1/session/byok reflects the cleared RAM state as well.
    let get_after_clear = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_after_clear.status(), StatusCode::OK);
    let get_cleared_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(get_after_clear.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(get_cleared_json["providers"]["openai_compatible"], false);
    assert!(get_cleared_json["openai_compatible_base_url"].is_null());

    // 2. POST /api/v1/session/byok/test for mock (connected) & missing bedrock key (missing_key)
    let test_mock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "mock" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(test_mock.status(), StatusCode::OK);
    let test_mock_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(test_mock.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(test_mock_json["ok"], true);
    assert_eq!(test_mock_json["status"], "connected");

    let test_bedrock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "bedrock" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(test_bedrock.status(), StatusCode::OK);
    let test_bedrock_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(test_bedrock.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(test_bedrock_json["ok"], false);
    assert_eq!(test_bedrock_json["status"], "missing_key");

    // 3. Vision Generate returns proposed_document, preview_layout, diff, AND emits ai_progress SSE events!
    let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let vis_gen = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Reconstruct this uploaded AWS diagram",
                        "provider": "mock",
                        "document_id": "vision_gen_doc",
                        "request_id": "req-vis-gen-1",
                        "image": {
                            "mime_type": "image/png",
                            "base64_data": tiny_png_b64
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(vis_gen.status(), StatusCode::OK);
    let vis_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(vis_gen.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(vis_json["committed"], false);
    assert!(vis_json["proposed_document"].is_object());
    assert!(vis_json["preview_layout"].is_object());
    assert!(vis_json["preview_layout"]["nodes"]["vision_cloudfront"].is_object());
    assert!(vis_json["preview_layout"]["nodes"]["vision_rds"].is_object());
    assert!(vis_json["diff"]["added_nodes"]
        .as_array()
        .is_some_and(|a| a.len() >= 5));
    assert!(vis_json["diff"]["summary"].is_string());

    // Drain SSE events and confirm realtime ai_progress stages were emitted for req-vis-gen-1
    let mut progress_stages = Vec::new();
    while let Ok(raw_ev) = sse_rx.try_recv() {
        if let Ok(env) = serde_json::from_str::<serde_json::Value>(&raw_ev) {
            if env["event"] == "ai_progress" && env["data"]["request_id"] == "req-vis-gen-1" {
                if let Some(st) = env["data"]["stage"].as_str() {
                    progress_stages.push(st.to_string());
                }
            }
        }
    }
    assert!(progress_stages.iter().any(|s| s == "calling_provider"));
    assert!(progress_stages.iter().any(|s| s == "parsing"));
    assert!(progress_stages.iter().any(|s| s == "validating"));
    assert!(progress_stages.iter().any(|s| s == "rendering_preview"));
    assert!(progress_stages.iter().any(|s| s == "ready"));

    // 4. Seed sample doc and test ai_propose with selected_nodes/selected_containers + preview_layout
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "aws_workload_discovery",
                        "document_id": "propose_preview_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);

    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/propose_preview_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda near CloudFront",
                        "provider": "mock",
                        "request_id": "req-prop-preview-1",
                        "selection": {
                            "selected_nodes": ["cloudfront"],
                            "selected_containers": ["aws_cloud"]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(prop_json["proposed_document"].is_object());
    assert!(prop_json["preview_layout"].is_object());
    assert!(prop_json["preview_layout"]["nodes"]["mock_lambda_api"].is_object());
    assert!(prop_json["diff"]["added_nodes"].is_array());

    // 5. Invalid image MIME & oversized image (>5.6 MB base64) return 422 AI_INVALID_IMAGE
    let bad_mime = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Reconstruct",
                        "provider": "mock",
                        "image": {
                            "mime_type": "image/gif",
                            "base64_data": "R0lGODlhAQABAAAAACw="
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_mime.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_mime_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_mime.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_mime_json["code"], "AI_INVALID_IMAGE");

    // 5_600_001 bytes base64 (> 4 MiB default body limit, within 8 MiB AI route body limit) -> 422 AI_INVALID_IMAGE!
    let huge_b64 = "A".repeat(p2a_ports::MAX_IMAGE_BASE64_BYTES + 1);
    let bad_size = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Reconstruct",
                        "provider": "mock",
                        "image": {
                            "mime_type": "image/png",
                            "base64_data": huge_b64
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_size.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_size_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_size.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_size_json["code"], "AI_INVALID_IMAGE");
}

#[tokio::test]
async fn server_session_models_crud_ssrf_test_and_model_profile_id_routing() {
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join("p2a_server_session_models_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. Initial GET /api/v1/session/models is empty
    let list_empty = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_empty.status(), StatusCode::OK);
    let list_empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_empty.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        list_empty_json["models"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(99),
        0
    );

    // 2. Reject SSRF URL and invalid protocol on POST /api/v1/session/models
    let bad_ssrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-never-stored-1234567890",
                        "base_url": "http://169.254.169.254/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_ssrf.status(), StatusCode::BAD_REQUEST);

    let bad_proto = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Unknown",
                        "protocol": "unsupported_proto",
                        "model_id": "foo-1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_proto.status(), StatusCode::BAD_REQUEST);

    // P0-5: Default openai/anthropic compatible policy MUST block local loopback ports (e.g. 47831).
    let bad_loopback_default = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Local Loopback SSRF",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-never-stored-1234567890",
                        "base_url": "http://127.0.0.1:47831/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_loopback_default.status(), StatusCode::BAD_REQUEST);

    // 3. Spin up local loopback Anthropic mock server for /test, /documents/generate, and /ai/propose
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    // Explicitly allow this single ephemeral loopback port alongside standard public HTTPS hosts (P0-5).
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let mock_server = tokio::spawn(async move {
        // Call 1: POST /api/v1/session/models/test (probe)
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await.to_ascii_lowercase();
            assert!(req_text.starts_with("post /v1/messages "));
            assert!(req_text.contains("x-api-key: sk-ant-session-secret-11223344"));
            assert!(req_text.contains("anthropic-version: 2023-06-01"));
            let body = r#"{"id":"msg_probe","model":"claude-3-7-sonnet-20250219","content":[{"type":"text","text":"OK"}],"usage":{"input_tokens":4,"output_tokens":2}}"#;
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                body,
            )
            .await;
        }
        // Call 2: POST /api/v1/documents/generate using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await;
            let req_lower = req_text.to_ascii_lowercase();
            assert!(req_lower.contains("x-api-key: sk-ant-session-secret-11223344"));
            assert!(req_lower.contains("claude-3-7-sonnet-20250219"));
            let body_json: serde_json::Value = req_text
                .split_once("\r\n\r\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let user_prompt = body_json["messages"][0]["content"]
                .as_str()
                .unwrap_or_default();
            let wire_val: serde_json::Value = user_prompt
                .split_once("WIRE CONTEXT (JSON):\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let base_fp = wire_val["base_topology_fingerprint"]
                .as_str()
                .unwrap_or("sha256:0");

            let patch_json = serde_json::json!({
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": base_fp,
                "summary": "Claude generated Lambda in AWS Cloud",
                "source": {
                    "actor": "ai",
                    "provider": "anthropic_compatible",
                    "request_id": "test-ant-gen"
                },
                "operations": [
                    {
                        "op": "add_container",
                        "container": {
                            "id": "aws_cloud",
                            "kind": "aws_cloud",
                            "label": "AWS Cloud"
                        }
                    },
                    {
                        "op": "add_node",
                        "node": {
                            "id": "ant_lambda",
                            "kind": "service",
                            "label": "Claude Lambda",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-official",
                                "entry_id": "service:compute:aws-lambda",
                                "kind": "service",
                                "category": "compute",
                                "slug": "aws-lambda"
                            }
                        }
                    }
                ]
            })
            .to_string();
            let body = serde_json::json!({
                "id": "msg_gen",
                "model": "claude-3-7-sonnet-20250219",
                "content": [{ "type": "text", "text": patch_json }],
                "usage": { "input_tokens": 50, "output_tokens": 30 }
            })
            .to_string();
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                &body,
            )
            .await;
        }
        // Call 3: POST /api/v1/documents/{id}/ai/propose using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await;
            let req_lower = req_text.to_ascii_lowercase();
            assert!(req_lower.contains("x-api-key: sk-ant-session-secret-11223344"));
            let body_json: serde_json::Value = req_text
                .split_once("\r\n\r\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let user_prompt = body_json["messages"][0]["content"]
                .as_str()
                .unwrap_or_default();
            let wire_val: serde_json::Value = user_prompt
                .split_once("WIRE CONTEXT (JSON):\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let base_fp = wire_val["base_topology_fingerprint"]
                .as_str()
                .unwrap_or("sha256:0");

            let patch_json = serde_json::json!({
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": base_fp,
                "summary": "Claude added SQS queue",
                "source": {
                    "actor": "ai",
                    "provider": "anthropic_compatible",
                    "request_id": "test-ant-patch"
                },
                "operations": [
                    {
                        "op": "add_node",
                        "node": {
                            "id": "ant_sqs_queue",
                            "kind": "service",
                            "label": "Claude Queue",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-official",
                                "entry_id": "service:application-integration:amazon-simple-queue-service",
                                "kind": "service",
                                "category": "application-integration",
                                "slug": "amazon-simple-queue-service"
                            }
                        }
                    }
                ]
            })
            .to_string();
            let body = serde_json::json!({
                "id": "msg_patch",
                "model": "claude-3-7-sonnet-20250219",
                "content": [{ "type": "text", "text": patch_json }],
                "usage": { "input_tokens": 45, "output_tokens": 25 }
            })
            .to_string();
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                &body,
            )
            .await;
        }
    });

    // 4. Save an Anthropic Compatible profile (URL auto-normalized to /v1/messages, API key never echoed)
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-session-secret-11223344",
                        "base_url": format!("http://{addr}/v1")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!save_raw.contains("sk-ant-session-secret-11223344"));
    let save_json: serde_json::Value = serde_json::from_str(&save_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(profile_id.starts_with("model_"));
    assert_eq!(save_json["model"]["has_api_key"], true);
    assert_eq!(
        save_json["model"]["base_url"],
        format!("http://{addr}/v1/messages")
    );
    assert!(save_json["model"].get("api_key").is_none());

    // 5. Updating existing profile with omitted api_key preserves its RAM key
    let update_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "id": profile_id,
                        "provider_preset": "Anthropic Proxy",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "base_url": format!("http://{addr}")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(update_resp.status(), StatusCode::OK);
    let update_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(update_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(update_json["model"]["has_api_key"], true);
    assert_eq!(update_json["model"]["provider_preset"], "Anthropic Proxy");

    // 6. Test inline unsaved model without key -> missing_key (never mutates saved profiles)
    let inline_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(inline_missing.status(), StatusCode::OK);
    let inline_missing_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(inline_missing.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(inline_missing_json["ok"], false);
    assert_eq!(inline_missing_json["status"], "missing_key");

    // 7. Test saved profile_id -> hits loopback Anthropic server and returns connected
    let saved_test = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "profile_id": profile_id,
                        "protocol": "anthropic_compatible"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(saved_test.status(), StatusCode::OK);
    let saved_test_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(saved_test.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!saved_test_raw.contains("sk-ant-session-secret-11223344"));
    let saved_test_json: serde_json::Value = serde_json::from_str(&saved_test_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(saved_test_json["ok"], true);
    assert_eq!(saved_test_json["status"], "connected");

    // 8. POST /api/v1/documents/generate using model_profile_id
    let gen_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Create a Lambda in AWS Cloud",
                        "document_id": "ant_gen_doc",
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_resp.status(), StatusCode::OK);
    let gen_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(gen_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_json["committed"], false);
    assert!(gen_json["preview_layout"]["nodes"]["ant_lambda"].is_object());

    // 9. Seed a doc and call POST /api/v1/documents/{id}/ai/propose using model_profile_id
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "blank",
                        "document_id": "ant_patch_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);

    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/ant_patch_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add SQS queue",
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_json["committed"], false);
    assert!(prop_json["preview_layout"]["nodes"]["ant_sqs_queue"].is_object());

    let _ = mock_server.await;

    // 10. DELETE /api/v1/session/models/{id} removes profile AND wipes its RAM secret
    assert!(state
        .app
        .auth_model()
        .get_profile(&profile_id)
        .ok()
        .flatten()
        .is_some_and(|p| p.has_api_key));
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/session/models/{profile_id}"))
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(del_json["deleted_id"], profile_id);
    assert_eq!(del_json["models"].as_array().map(Vec::len).unwrap_or(99), 0);
    assert!(state
        .app
        .auth_model()
        .get_profile(&profile_id)
        .ok()
        .flatten()
        .is_none());

    // Subsequent test against deleted profile returns 404 MODEL_NOT_FOUND
    let missing_after_del = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "profile_id": profile_id,
                        "protocol": "anthropic_compatible"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_after_del.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn server_r11_host_guard_ipv6_non_utf8_and_rotated_bootstrap_token() {
    assert!(is_allowed_host("127.0.0.1"));
    assert!(is_allowed_host("127.0.0.1:47831"));
    assert!(is_allowed_host("localhost:5173"));
    assert!(is_allowed_host("[::1]"));
    assert!(is_allowed_host("[::1]:47831"));
    assert!(!is_allowed_host("evil.example"));
    assert!(!is_allowed_host("[::1]:99999"));
    assert!(!is_allowed_host("[::1]:"));
    assert!(!is_allowed_host("::1"));
    assert!(!is_allowed_host("127.0.0.1@evil.example"));
    assert!(is_allowed_origin("http://[::1]:47831"));
    assert!(!is_allowed_origin("https://evil.example"));

    let dir = std::env::temp_dir().join("p2a_server_r11_host_guard_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token1 = fresh_token();
    let state = ServerState::new(container.services(), token1.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. GET / with evil Host -> 403 (DNS rebinding MUST NOT leak bootstrap token!)
    let evil_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "evil.example")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(evil_root.status(), StatusCode::FORBIDDEN);
    let evil_body = String::from_utf8_lossy(
        &axum::body::to_bytes(evil_root.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!evil_body.contains(&token1));

    // 2. GET / with missing Host -> 403
    let no_host_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_host_root.status(), StatusCode::FORBIDDEN);

    // 3. Fallback/unmatched route with evil Host -> 403 (covered by host_guard)
    let evil_fallback = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/does-not-exist")
                .header("host", "evil.example")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(evil_fallback.status(), StatusCode::FORBIDDEN);

    // 4. GET / with IPv6 loopback Host: [::1]:47831 -> 200 and embeds token1
    let ipv6_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "[::1]:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ipv6_root.status(), StatusCode::OK);
    let ipv6_html = String::from_utf8_lossy(
        &axum::body::to_bytes(ipv6_root.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(ipv6_html.contains(&token1));

    // 5. Non-UTF-8 Host header -> 403 (never silently skipped!)
    let bad_utf8_host = HeaderValue::from_bytes(&[0xff, 0xfe, b'x'])
        .ok()
        .unwrap_or_else(|| unreachable!());
    let non_utf8_host_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", bad_utf8_host.clone())
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_host_resp.status(), StatusCode::FORBIDDEN);

    // 6. Non-UTF-8 Origin header -> 403 (on both / and /api/v1/*)
    let bad_utf8_origin = HeaderValue::from_bytes(&[0x80, 0x81, b'y'])
        .ok()
        .unwrap_or_else(|| unreachable!());
    let non_utf8_origin_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .header("origin", bad_utf8_origin.clone())
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_origin_root.status(), StatusCode::FORBIDDEN);

    let non_utf8_origin_api = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("origin", bad_utf8_origin)
                .header("x-p2a-token", &token1)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_origin_api.status(), StatusCode::FORBIDDEN);

    // 7. Rotate token: GET / HTML reflects live rotated token2 AND previous_token grace is strictly 300s!
    let token2 = fresh_token();
    let now_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);
    state
        .session_auth
        .rotate_session_token_at(token2.clone(), 3600, now_epoch);

    let rotated_root = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "[::1]:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rotated_root.status(), StatusCode::OK);
    let rotated_html = String::from_utf8_lossy(
        &axum::body::to_bytes(rotated_root.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(rotated_html.contains(&token2));
    assert!(!rotated_html.contains(&token1));

    // Grace period check: previous token valid at +299s, rejected at +300s (5 min), active token still valid.
    assert_eq!(ROTATED_TOKEN_GRACE_SECS, 300);
    assert!(state
        .session_auth
        .verify_session_token(&token1, now_epoch + 299));
    assert!(!state
        .session_auth
        .verify_session_token(&token1, now_epoch + 300));
    assert!(state
        .session_auth
        .verify_session_token(&token2, now_epoch + 300));
}

#[tokio::test]
async fn server_r11_crypto_approval_forgery_replay_restore_destructive_and_mcp_decide() {
    let dir = std::env::temp_dir().join("p2a_server_r11_crypto_approval_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let token = fresh_token();
    let state = ServerState::new(Arc::clone(&services), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. Seed document via /from-sample
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "ha_three_tier",
                        "document_id": "r11_crypto_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);
    let seed_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(seed.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let ver0_id = seed_json["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let topo_fp = seed_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 2. Propose AI edit
    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "prompt": "Add worker Lambda", "provider": "mock" })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let proposal_id = prop_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);

    // 3. Unsigned AI commit token MUST be rejected with 403 AND proposal stays in cache!
    let unsigned_tok = ApprovalToken {
        token_id: "tok_unsigned".to_string(),
        proposal_id: proposal_id.clone(),
        action: "commit_ai_proposal".to_string(),
        actor: ApprovalActor::WebUser,
        document_id: "r11_crypto_doc".to_string(),
        expected_revision: 0,
        topology_fingerprint: topo_fp.clone(),
        expires_at_epoch_secs: now + 600,
        nonce: "nonce_unsigned".to_string(),
        signature: None,
    };
    let unsigned_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true,
                        "approval_token": unsigned_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(unsigned_resp.status(), StatusCode::FORBIDDEN);
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 4. Forged HMAC signature MUST be rejected with 403 AND proposal stays in cache!
    let mut forged_tok = unsigned_tok;
    forged_tok.signature = Some("00".repeat(32));
    let forged_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true,
                        "approval_token": forged_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_resp.status(), StatusCode::FORBIDDEN);
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 5. Stale revision 409 conflict MUST NOT destroy the proposal in cache!
    let conflict_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 99,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 6. Valid commit succeeds once, then replay is rejected with 409 CONFLICT!
    let ok_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_commit.status(), StatusCode::OK);

    let replay_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_commit.status(), StatusCode::CONFLICT);

    // 7. Restore version rejects approved=false (428), rejects forged token (403), succeeds with approved=true and returns target_version_revision=0
    let unapproved_restore = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/documents/r11_crypto_doc/versions/{ver0_id}/restore"
                ))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "approved": false
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        unapproved_restore.status(),
        StatusCode::PRECONDITION_REQUIRED
    );

    let ok_restore = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/documents/r11_crypto_doc/versions/{ver0_id}/restore"
                ))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_restore.status(), StatusCode::OK);
    let restore_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ok_restore.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(restore_json["target_version_revision"], 0);
    assert_eq!(restore_json["document"]["document_revision"], 2);

    // 8. Destructive topology delete with cascade=false & approve_destructive=false MUST be rejected (428)
    let bad_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Unconfirmed delete of rds_primary with edge",
                            "source": { "actor": "canvas", "request_id": "unconfirmed-del-1" },
                            "operations": [
                                { "op": "delete_node", "id": "rds_primary", "cascade": false }
                            ]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_del.status(), StatusCode::PRECONDITION_REQUIRED);

    // 9. MCP proposal decide: rejects tampered signature (403) and invalid proposed_doc (422) without burning run!
    let mut bad_doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(restore_json["document"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    // Introduce dangling edge -> validation error!
    let broken_edge: p2a_schema::Edge = serde_json::from_value(serde_json::json!({
        "id": "broken_edge",
        "from": "nonexistent_a",
        "to": "nonexistent_b"
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    bad_doc.pages[0].topology.edges.push(broken_edge);
    assert!(services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "mcp_prop_invalid".to_string(),
            document_id: "r11_crypto_doc".to_string(),
            subtype: p2a_application::ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 2,
            base_topology_fingerprint: topo_fp,
            proposer_actor: ApprovalActor::McpAgent {
                client: "test-agent".to_string(),
            },
            proposed_document: bad_doc,
            diff: serde_json::json!({ "patch_summary": "Invalid dangling edge" }),
            approval_binding: None,
            engine_version: "prompt2aws-mcp/test".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })
        .is_ok());

    let decide_invalid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_invalid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "decision": "approve", "expected_document_revision": 2 })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(decide_invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Proposal MUST NOT be burned when validation blocks!
    let run_after = services
        .proposal_workflow()
        .records()
        .get_run("mcp_prop_invalid")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run_after.status, "pending_approval");

    // 10. Valid MCP proposal: forged token rejected (403), mark_approved transitions to approved_by_human,
    //     approve commits cleanly once and replay returns 409 CONFLICT!
    let valid_doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(restore_json["document"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    let valid_fp = fingerprint_topology(&valid_doc).ok().unwrap_or_default();
    let prop_rec = services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "mcp_prop_valid".to_string(),
            document_id: "r11_crypto_doc".to_string(),
            subtype: p2a_application::ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 2,
            base_topology_fingerprint: valid_fp,
            proposer_actor: ApprovalActor::McpAgent {
                client: "test-agent".to_string(),
            },
            proposed_document: valid_doc,
            diff: serde_json::json!({ "patch_summary": "Valid MCP update" }),
            approval_binding: None,
            engine_version: "prompt2aws-mcp/test".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut bad_mcp_tok: ApprovalToken =
        serde_json::from_value(prop_rec.artifact["approval_binding"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    bad_mcp_tok.signature = Some("ff".repeat(32));
    let decide_forged = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2,
                        "approval_token": bad_mcp_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(decide_forged.status(), StatusCode::FORBIDDEN);

    let mark_approved = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "mark_approved",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mark_approved.status(), StatusCode::OK);
    let run_marked = services
        .proposal_workflow()
        .records()
        .get_run("mcp_prop_valid")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run_marked.status, "approved_by_human");

    let approve_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(approve_commit.status(), StatusCode::OK);

    let replay_decide = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_decide.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn server_r12c_live_catalog_swap_propagates_to_validator_layout_export_and_ai() {
    use std::collections::BTreeMap;

    use p2a_catalog::{
        compute_catalog_content_hash, SyncedCatalogOutput, GENERATED_CATALOG_SCHEMA_VERSION,
    };
    use p2a_infrastructure::{write_staged_catalog, P2aConfig};
    use p2a_schema::catalog::{
        CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
    };
    use p2a_schema::CatalogEntryKind;

    let root = std::env::temp_dir().join(format!(
        "p2a_server_r12c_live_catalog_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let ws_dir = root.join("workspace");
    let cat_dir = root.join("icons_cache");
    let _ = std::fs::create_dir_all(&ws_dir);

    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: ws_dir,
            catalog_dir: Some(cat_dir.clone()),
            ..Default::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: true,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };
    let container = AppContainer::build(cfg)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    let initial_hash = container
        .services
        .catalog
        .snapshot()
        .catalog()
        .content_hash
        .clone();

    // 1. Seed a document containing a brand-new synthetic AWS service NOT present in the embedded catalog.
    let doc_yaml = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "live_cat_doc"
  title: "Live Catalog Swap Verification"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "quantum_node"
          label: "Amazon Quantum Ledger V2"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:custom-quantum:amazon-quantum-ledger-v2"
            kind: "service"
            category: "custom-quantum"
            slug: "amazon-quantum-ledger-v2"
            asset: "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg"
      edges: []
"#;
    let doc = parse_yaml(doc_yaml).ok().unwrap_or_else(|| unreachable!());
    // Saving a doc with an unknown catalog entry through POST /api/v1/documents is blocked with 422 before catalog swap.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed live catalog doc",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Seed directly into DocumentRepository to verify pre-swap /layout and /export blocking vs post-swap pass.
    assert!(container
        .services()
        .seed_raw_document_for_test(None, &doc, 1_700_000_000)
        .is_ok());

    // Also seed a baseline valid doc (`aws-lambda`) to verify pre-swap vs post-swap export & AI provenance.
    let base_yaml = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "live_cat_base_doc"
  title: "Live Catalog Baseline Doc"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "fn_base"
          label: "AWS Lambda"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
      edges: []
"#;
    let base_doc = parse_yaml(base_yaml).ok().unwrap_or_else(|| unreachable!());
    let save_base = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed baseline lambda doc",
                        "document": base_doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_base.status(), StatusCode::OK);

    // 2. BEFORE live catalog swap:
    //    - /health is metadata-only
    //    - /catalog/search does not find amazon-quantum-ledger-v2
    //    - /catalog/icons returns 404
    //    - /layout & /export on live_cat_doc are BLOCKED with 422 APP_VALIDATION_BLOCKED (unknown catalog entry)
    //    - /export & /ai/propose on live_cat_base_doc record initial_hash + ICON_FALLBACK_USED
    let health_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let health_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(health_before.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(health_before_json["catalog_asset_mode"], "metadata-only");

    let search_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/search?q=amazon-quantum-ledger-v2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let search_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(search_before.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        search_before_json["results"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(99),
        0
    );

    let icon_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/icons/icons/services/custom-quantum/amazon-quantum-ledger-v2.svg")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(icon_before.status(), StatusCode::NOT_FOUND);

    let layout_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/live_cat_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_before.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let layout_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_before.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_before_json["code"], "APP_VALIDATION_BLOCKED");

    let export_blocked = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_blocked.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let export_before = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_base_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_before.status(), StatusCode::OK);
    let export_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_before.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        export_before_json["provenance"]["catalog_content_hash"],
        initial_hash
    );
    assert!(export_before_json["warnings"]
        .to_string()
        .contains("ICON_FALLBACK_USED"));

    let ai_before = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda",
                        "provider": "mock",
                        "max_heal_rounds": 1
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ai_before.status(), StatusCode::OK);
    let ai_before_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ai_before.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_ne!(
        ai_before_json["status"], "ready_for_approval",
        "AI propose against unknown catalog service MUST NOT be ready_for_approval before live catalog swap"
    );

    // 3. Stage a verified local catalog cache containing `amazon-quantum-ledger-v2` + `aws-lambda` + `sqs`
    //    and atomically reload through `CatalogService::reload_from_cache()` (exact swap path used by /catalog/sync).
    let quantum_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="20" id="p2a-live-quantum-v2"/></svg>"#;
    let generic_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><rect width="48" height="48"/></svg>"#;
    let mut assets = BTreeMap::new();
    assets.insert(
        "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg".to_string(),
        quantum_svg.to_vec(),
    );
    assets.insert(
        "icons/services/compute/aws-lambda.svg".to_string(),
        generic_svg.to_vec(),
    );
    assets.insert(
        "icons/services/application-integration/amazon-simple-queue-service.svg".to_string(),
        generic_svg.to_vec(),
    );
    let mut next_catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: "https://aws.amazon.com/architecture/icons/".to_string(),
            archive_url: None,
            archive_sha256: "sha256:r12c-live-swap-archive".to_string(),
            release_date: Some("2099-01-15".to_string()),
            retrieved_at: None,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: 3,
            services: 3,
            resources: 0,
            groups: 0,
        },
        categories: vec![
            CatalogCategory {
                slug: "custom-quantum".to_string(),
                name: "Custom Quantum".to_string(),
            },
            CatalogCategory {
                slug: "compute".to_string(),
                name: "Compute".to_string(),
            },
            CatalogCategory {
                slug: "application-integration".to_string(),
                name: "Application Integration".to_string(),
            },
        ],
        icons: vec![
            CatalogIconEntry {
                id: "service:custom-quantum:amazon-quantum-ledger-v2".to_string(),
                kind: CatalogEntryKind::Service,
                name: "Amazon Quantum Ledger V2".to_string(),
                full_name: Some("Amazon Quantum Ledger V2".to_string()),
                slug: "amazon-quantum-ledger-v2".to_string(),
                category: Some("custom-quantum".to_string()),
                service_entry_id: None,
                aka: Some("QLDBv2".to_string()),
                asset: "icons/services/custom-quantum/amazon-quantum-ledger-v2.svg".to_string(),
                asset_dark: None,
            },
            CatalogIconEntry {
                id: "service:compute:aws-lambda".to_string(),
                kind: CatalogEntryKind::Service,
                name: "AWS Lambda".to_string(),
                full_name: Some("AWS Lambda".to_string()),
                slug: "aws-lambda".to_string(),
                category: Some("compute".to_string()),
                service_entry_id: None,
                aka: Some("Lambda".to_string()),
                asset: "icons/services/compute/aws-lambda.svg".to_string(),
                asset_dark: None,
            },
            CatalogIconEntry {
                id: "service:application-integration:amazon-simple-queue-service".to_string(),
                kind: CatalogEntryKind::Service,
                name: "Amazon Simple Queue Service".to_string(),
                full_name: Some("Amazon Simple Queue Service".to_string()),
                slug: "amazon-simple-queue-service".to_string(),
                category: Some("application-integration".to_string()),
                service_entry_id: None,
                aka: Some("SQS".to_string()),
                asset: "icons/services/application-integration/amazon-simple-queue-service.svg"
                    .to_string(),
                asset_dark: None,
            },
        ],
    };
    next_catalog.content_hash = compute_catalog_content_hash(&next_catalog, &assets)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let new_hash = next_catalog.content_hash.clone();
    assert_ne!(new_hash, initial_hash);

    let synced_out = SyncedCatalogOutput {
        catalog: next_catalog,
        assets,
    };
    assert!(write_staged_catalog(&cat_dir, &synced_out).is_ok());
    if let Ok(mut guard) = container.catalog_root.write() {
        *guard = Some(cat_dir.clone());
    }
    let reloaded = container
        .services
        .catalog
        .reload_from_cache()
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(reloaded.content_hash, new_hash);

    // 4. AFTER live catalog swap (ZERO server restart!): EVERY route observes the new catalog immediately!
    let health_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let health_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(health_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(health_after_json["catalog_asset_mode"], "with-assets");
    assert_eq!(health_after_json["catalog_release_date"], "2099-01-15");

    let search_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/search?q=amazon-quantum-ledger-v2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let search_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(search_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(search_after_json["content_hash"], new_hash);
    assert_eq!(
        search_after_json["results"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        1
    );

    let icon_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/icons/icons/services/custom-quantum/amazon-quantum-ledger-v2.svg")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(icon_after.status(), StatusCode::OK);
    let icon_after_text = String::from_utf8_lossy(
        &axum::body::to_bytes(icon_after.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(icon_after_text.contains("p2a-live-quantum-v2"));

    // Validator + Layout immediately resolve the newly synced service with ZERO unknown-catalog warnings!
    let layout_after = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/live_cat_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_after.status(), StatusCode::OK);
    let layout_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_after.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let after_issues_str = layout_after_json["validation"]["issues"].to_string();
    assert!(
        !after_issues_str.contains("UNKNOWN_CATALOG_ENTRY")
            && !after_issues_str.contains("\"severity\":\"error\""),
        "validator/layout MUST immediately recognize newly synced catalog entry without blocking error; got: {after_issues_str}"
    );
    assert!(
        after_issues_str.contains("VALIDATOR_UNKNOWN_CURATED_RULE"),
        "newly synced icon without curated rule should emit fallback warning; got: {after_issues_str}"
    );

    // Export immediately uses live catalog + verified SVG icon (NO ICON_FALLBACK_USED warning, new catalog_content_hash)!
    let export_after = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_after.status(), StatusCode::OK);
    let export_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_after.into_body(), 512 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        export_after_json["provenance"]["catalog_content_hash"],
        new_hash
    );
    let after_warnings_str = export_after_json["warnings"].to_string();
    assert!(
        !after_warnings_str.contains("\"element_id\":\"quantum_node\""),
        "SVG export MUST immediately embed newly synced quantum_node icon without fallback; warnings={after_warnings_str}"
    );
    let svg_data = export_after_json["content"]["data"]
        .as_str()
        .unwrap_or_default();
    assert!(
        svg_data.contains("<symbol") && svg_data.contains("cx=\"24\""),
        "SVG export MUST inline sanitized synced icon <symbol> markup"
    );

    // AI propose immediately reads the live catalog snapshot so the previously-blocked doc now heals to ready_for_approval!
    let ai_after = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/live_cat_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda",
                        "provider": "mock",
                        "max_heal_rounds": 1
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ai_after.status(), StatusCode::OK);
    let ai_after_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ai_after.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ai_after_json["status"], "ready_for_approval",
        "AI propose MUST immediately succeed after live catalog swap; resp={ai_after_json}"
    );
    assert!(ai_after_json["proposed_document"].is_object());
    assert!(ai_after_json["preview_layout"].is_object());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bootstrap_index_emits_security_headers_and_matching_csprng_script_nonce() {
    let (app, token) = make_test_app();

    let extract_nonce = |csp: &str| -> String {
        let prefix = "script-src 'self' 'nonce-";
        let start = csp
            .find(prefix)
            .map(|idx| idx + prefix.len())
            .unwrap_or_else(|| unreachable!());
        let rest = &csp[start..];
        let end = rest.find('\'').unwrap_or_else(|| unreachable!());
        rest[..end].to_string()
    };

    // Request 1: fallback shell
    let resp1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp1.status(), StatusCode::OK);
    assert_eq!(
        resp1
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        resp1
            .headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    let csp1 = resp1
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce1 = extract_nonce(&csp1);
    assert_eq!(nonce1.len(), 32);
    assert!(nonce1
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let expected_csp1 = format!(
        "default-src 'self'; script-src 'self' 'nonce-{nonce1}'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'"
    );
    assert_eq!(csp1, expected_csp1);

    let body1 = String::from_utf8(
        axum::body::to_bytes(resp1.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let expected_script1 = format!(
        "<script nonce=\"{nonce1}\">window.__P2A_BOOTSTRAP__={{apiVersion:\"v1\",token:\"{token}\"}};</script>"
    );
    assert!(
        body1.contains(&expected_script1),
        "bootstrap HTML must attach matching CSPRNG nonce to injected bootstrap script; body={body1}"
    );

    // Request 2: must produce a distinct CSPRNG nonce on every GET /
    let resp2 = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp2.status(), StatusCode::OK);
    let csp2 = resp2
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce2 = extract_nonce(&csp2);
    assert_ne!(
        nonce1, nonce2,
        "each GET / must generate a fresh CSPRNG nonce"
    );

    // Static web_dir index.html path must also emit matching CSP + nonce + X-Frame-Options: DENY
    let web_dir = std::env::temp_dir().join(format!("p2a_csp_web_dir_{nonce1}"));
    let _ = std::fs::create_dir_all(&web_dir);
    let write_res = std::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><html><head><title>App</title></head><body><script type=\"module\" src=\"/assets/index.js\"></script></body></html>",
    );
    assert!(write_res.is_ok());

    let container = AppContainer::in_memory_with_workspace(&web_dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let static_token = fresh_token();
    let static_state = ServerState::new(
        container.services(),
        static_token.clone(),
        Some(web_dir.clone()),
    );
    let static_app = build_router(static_state);

    let resp3 = static_app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp3.status(), StatusCode::OK);
    assert_eq!(
        resp3
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let csp3 = resp3
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let nonce3 = extract_nonce(&csp3);
    let body3 = String::from_utf8(
        axum::body::to_bytes(resp3.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(body3.contains(&format!(
        "<script nonce=\"{nonce3}\">window.__P2A_BOOTSTRAP__={{apiVersion:\"v1\",token:\"{static_token}\"}};</script></head>"
    )));

    let _ = std::fs::remove_dir_all(&web_dir);
}

#[tokio::test]
async fn server_catalog_metadata_endpoint_returns_authoritative_rules_and_builtin_containers() {
    let (app, token) = make_test_app();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/metadata")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let json: serde_json::Value = serde_json::from_slice(&body)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert_eq!(json["api_version"], "v1");
    assert_eq!(
        json["container_allowed_parents"]["aws_cloud"],
        serde_json::json!(["root"])
    );
    assert_eq!(
        json["container_allowed_parents"]["private_subnet"],
        serde_json::json!(["vpc", "availability_zone"])
    );
    assert!(json["container_allowed_parents"]["component_group"].is_null());

    let services = json["services"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(!services.is_empty());
    let s3 = services
        .iter()
        .find(|s| s["slug"] == "amazon-simple-storage-service")
        .unwrap_or_else(|| unreachable!());
    assert!(s3["description"]
        .as_str()
        .is_some_and(|d| !d.trim().is_empty()));
    assert!(s3["semantic_tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|t| t == "storage")));

    let quick_slugs = json["quick_connect_slugs"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(quick_slugs.iter().any(|s| s == "aws-lambda"));
    assert!(quick_slugs
        .iter()
        .any(|s| s == "amazon-simple-storage-service"));

    let builtins = json["builtin_containers"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert!(builtins.len() >= 8);
    let aws_cloud = builtins
        .iter()
        .find(|c| c["kind"] == "aws_cloud")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(aws_cloud["asset"], "icons/groups/aws-cloud-logo_dark.svg");
    assert_eq!(aws_cloud["asset_dark"], "icons/groups/aws-cloud-logo.svg");
    for expected_kind in [
        "aws_cloud",
        "region",
        "vpc",
        "public_subnet",
        "private_subnet",
        "availability_zone",
        "security_group",
        "component_group",
    ] {
        assert!(
            builtins.iter().any(|c| c["kind"] == expected_kind),
            "missing builtin container kind '{expected_kind}'"
        );
    }
}

#[tokio::test]
async fn server_atomic_add_element_and_auto_layout_commands_enforce_single_revision_and_aws_scope()
{
    let (app, token) = make_test_app();
    let doc_yaml = r#"
schema_version: 1
meta:
  id: "r15a_atomic_doc"
  title: "R15a Atomic Commands"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc_main", kind: "vpc", label: "VPC", parent: "aws_cloud" }
        - { id: "priv_sub", kind: "private_subnet", label: "Private Subnet", parent: "vpc_main" }
      nodes:
        - id: "ec2_app"
          label: "App Server"
          parent: "priv_sub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:amazon-ec2", kind: "service", category: "compute", slug: "amazon-ec2" }
      edges: []
"#;
    let doc = parse_yaml(doc_yaml).ok().unwrap_or_else(|| unreachable!());

    // 1. Save initial document (revision 0, 1 version).
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Initial seed",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);

    // Fetch initial layout so we know priv_sub's exact bounding box.
    let layout_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/r15a_atomic_doc/layout")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_resp.status(), StatusCode::OK);
    let layout_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let priv_rect = &layout_json["layouts"][0]["containers"]["priv_sub"]["outer_rect"];
    let inside_x = priv_rect["x"].as_f64().unwrap_or(100.0) + 24.0;
    let inside_y = priv_rect["y"].as_f64().unwrap_or(100.0) + 32.0;

    // 2. POST /commands/add-element with quick_connect_from (from priv_sub EC2 -> S3):
    // AWS scope validator automatically falls back up from priv_sub/vpc to aws_cloud in +1 rev!
    let add_s3_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "element_type": "node",
                        "slug": "s3",
                        "quick_connect_from": {
                            "source_node_id": "ec2_app",
                            "edge_label": "PutObject"
                        },
                        "pin_position": { "x": inside_x + 4.0, "y": inside_y + 4.0 }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_s3_resp.status(), StatusCode::OK);
    let add_s3_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_s3_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_s3_json["summary"]["document_revision"], 1);
    let added_s3_id = add_s3_json["added_id"].as_str().unwrap_or_default();
    assert!(add_s3_json["added_edge_id"]
        .as_str()
        .is_some_and(|e| !e.is_empty()));
    let s3_node = add_s3_json["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .unwrap_or_else(|| unreachable!())
        .iter()
        .find(|n| n["id"] == added_s3_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        s3_node["parent"], "aws_cloud",
        "S3 quick-connected from private_subnet must fall back cleanly to aws_cloud"
    );
    // ONLY the newly added node is pinned; untouched nodes/containers have ZERO overrides!
    let pinned_nodes_after_s3 = add_s3_json["document"]["pages"][0]["layout_overrides"]["nodes"]
        .as_object()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(pinned_nodes_after_s3.len(), 1);
    assert!(pinned_nodes_after_s3.contains_key(added_s3_id));
    assert!(
        add_s3_json["document"]["pages"][0]["layout_overrides"]["containers"].is_null()
            || add_s3_json["document"]["pages"][0]["layout_overrides"]["containers"]
                .as_object()
                .is_some_and(|m| m.is_empty())
    );

    // 3. Read current priv_sub rect (rev 1) and add a root-level EC2 pinned strictly inside priv_sub,
    // PLUS a root-level S3 pinned strictly inside priv_sub (pins.rs keeps priv_sub & aws_cloud stable!).
    let priv_rect_rev1 = &add_s3_json["layouts"][0]["containers"]["priv_sub"]["outer_rect"];
    let cur_inside_x = priv_rect_rev1["x"].as_f64().unwrap_or(100.0) + 24.0;
    let cur_inside_y = priv_rect_rev1["y"].as_f64().unwrap_or(100.0) + 32.0;

    let add_ec2_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "element_type": "node",
                        "catalog_entry_id": "service:compute:amazon-ec2",
                        "pin_position": { "x": cur_inside_x, "y": cur_inside_y }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_ec2_resp.status(), StatusCode::OK);
    let add_ec2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_ec2_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_ec2_json["summary"]["document_revision"], 2);
    assert_eq!(add_ec2_json["added_type"], "node");
    assert!(add_ec2_json["added_edge_id"].is_null());
    let added_ec2_id = add_ec2_json["added_id"].as_str().unwrap_or_default();
    assert!(!added_ec2_id.is_empty());

    let add_root_s3_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "element_type": "node",
                        "catalog_entry_id": "service:storage:amazon-simple-storage-service",
                        "pin_position": { "x": cur_inside_x + 4.0, "y": cur_inside_y + 4.0 }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_root_s3_resp.status(), StatusCode::OK);
    let add_root_s3_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_root_s3_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_root_s3_json["summary"]["document_revision"], 3);
    let added_root_s3_id = add_root_s3_json["added_id"].as_str().unwrap_or_default();
    assert!(!added_root_s3_id.is_empty());

    // 4. Verify container hierarchy validation via Rust on empty container doc (private_subnet without VPC -> 422).
    let empty_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "r15a_no_vpc", title: "No VPC" }
pages:
  - id: "p1"
    name: "P1"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "document": empty_doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bad_subnet_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_no_vpc/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "element_type": "container",
                        "container_kind": "private_subnet"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_subnet_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_subnet_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_subnet_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        bad_subnet_json["code"],
        "VALIDATOR_INVALID_CONTAINER_HIERARCHY"
    );

    // 5. POST /commands/auto-layout on r15a_atomic_doc (rev 3 -> rev 4):
    // - Root-level EC2 pinned visually inside priv_sub is adopted into priv_sub!
    // - Root-level S3 pinned visually inside priv_sub falls back cleanly up the enclosing chain
    //   (priv_sub rejected -> vpc_main rejected -> aws_cloud accepted)!
    // - All layout_overrides are cleared in ONE single revision bump!
    let auto_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r15a_atomic_doc/commands/auto-layout")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(auto_resp.status(), StatusCode::OK);
    let auto_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(auto_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(auto_json["summary"]["document_revision"], 4);
    assert_eq!(auto_json["adopted_count"], 2);
    let nodes_after = auto_json["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    let ec2_after = nodes_after
        .iter()
        .find(|n| n["id"] == added_ec2_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ec2_after["parent"], "priv_sub",
        "visually contained EC2 node must be adopted into priv_sub by auto-layout"
    );
    let root_s3_after = nodes_after
        .iter()
        .find(|n| n["id"] == added_root_s3_id)
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        root_s3_after["parent"], "aws_cloud",
        "visually contained S3 inside priv_sub must fall back up enclosing chain to aws_cloud"
    );
    assert!(
        auto_json["document"]["pages"][0]["layout_overrides"].is_null()
            || auto_json["document"]["pages"][0]["layout_overrides"]["nodes"].is_null(),
        "auto-layout must clear manual layout_overrides"
    );

    // Confirm exact version count: 1 initial + 1 quick-connect S3 + 1 add EC2 + 1 add root S3 + 1 auto-layout = 5 versions!
    let ver_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/r15a_atomic_doc/versions")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ver_resp.status(), StatusCode::OK);
    let ver_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ver_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ver_json["versions"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        5,
        "each atomic command must create strictly +1 version snapshot for 1-step Undo"
    );
}

#[tokio::test]
async fn server_u5_multipage_crud_page_scoped_queries_approval_and_last_page_guard() {
    let (app, token) = make_test_app();
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Save Golden AWS document (single page: page_main, rev 0)
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Initial multi-page seed",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);

    // 2. Blocking deletion of sole remaining page even with approved=true -> 400 APP_CANNOT_DELETE_LAST_PAGE
    let last_del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_main")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(last_del_resp.status(), StatusCode::BAD_REQUEST);
    let last_del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(last_del_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(last_del_json["code"], "APP_CANNOT_DELETE_LAST_PAGE");

    // 3. Create page 2 via POST /pages (rev 0 -> rev 1)
    let add_page_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "name": "Disaster Recovery",
                        "direction": "TB"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_page_resp.status(), StatusCode::OK);
    let add_page_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_page_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_page_json["page_id"], "page_2");
    assert_eq!(add_page_json["document_revision"], 1);
    assert_eq!(
        add_page_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        2
    );

    // 4. Rename page_2 via PATCH /pages/page_2 (rev 1 -> rev 2)
    let rename_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "name": "DR Failover Region"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rename_resp.status(), StatusCode::OK);
    let rename_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(rename_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(rename_json["document_revision"], 2);
    assert_eq!(
        rename_json["document"]["pages"][1]["name"],
        "DR Failover Region"
    );

    // 5. Add an S3 node specifically onto page_2 (rev 2 -> rev 3) so page_2 is non-empty and distinct
    let add_elem_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/commands/add-element")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "page_id": "page_2",
                        "element_type": "node",
                        "catalog_entry_id": "service:storage:amazon-simple-storage-service",
                        "label": "DR Backup Bucket"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_elem_resp.status(), StatusCode::OK);
    let add_elem_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(add_elem_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(add_elem_json["summary"]["document_revision"], 3);

    // 6. Verify ?page_id=page_2 scoping on /layout, /review, /workbench/terraform, and /export (plus 404 on unknown)
    let layout_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_p2.status(), StatusCode::OK);
    let layout_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(layout_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let layouts_arr = layout_p2_json["layouts"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layouts_arr.len(), 1);
    assert_eq!(layouts_arr[0]["page_id"], "page_2");
    assert_eq!(
        layouts_arr[0]["nodes"]
            .as_object()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );

    let layout_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/layout?page_id=no_such_page")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(layout_missing.status(), StatusCode::NOT_FOUND);

    let review_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_p2.status(), StatusCode::OK);
    let review_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(review_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let review_all = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_all.status(), StatusCode::OK);
    let review_all_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(review_all.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        review_p2_json["bundle"]["pricing"]["line_items"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1,
        "review?page_id=page_2 must only evaluate page_2"
    );
    assert!(
        review_all_json["bundle"]["pricing"]["line_items"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len()
            > 1
    );

    let review_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/review?page_id=no_such_page")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(review_missing.status(), StatusCode::NOT_FOUND);

    let tf_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/golden_aws_workload_discovery/workbench/terraform?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_p2.status(), StatusCode::OK);
    let tf_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(tf_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(tf_p2_json["bundle"]["provenance"]["page_id"], "page_2");
    assert!(tf_p2_json["bundle"]["files"]["main.tf"]
        .as_str()
        .unwrap_or_default()
        .contains("aws_s3_bucket"));

    let export_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/export?page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "format": "svg"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(export_p2.status(), StatusCode::OK);
    let export_p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(export_p2.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let svg_data = export_p2_json["content"]["data"]
        .as_str()
        .unwrap_or_default();
    assert!(svg_data.contains("DR Backup Bucket"));
    assert!(!svg_data.contains("CloudFront"));

    // 7. Reject deleting non-empty page_2 without approval (428) or with forged token (403)
    let unapproved_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": false
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(unapproved_del.status(), StatusCode::PRECONDITION_REQUIRED);

    let forged_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": true,
                        "approval_token": {
                            "token_id": "tok_forged",
                            "proposal_id": "delete_page:page_2",
                            "action": "delete_container_with_children",
                            "actor": { "kind": "web_user" },
                            "document_id": "golden_aws_workload_discovery",
                            "expected_revision": 3,
                            "topology_fingerprint": "sha256:bad",
                            "expires_at_epoch_secs": 9999999999u64,
                            "nonce": "bad-nonce",
                            "signature": "0000"
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_del.status(), StatusCode::FORBIDDEN);

    // 8. Approved delete of non-empty page_2 succeeds (rev 3 -> rev 4)
    let approved_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 3,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(approved_del.status(), StatusCode::OK);
    let approved_del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(approved_del.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(approved_del_json["document_revision"], 4);
    assert_eq!(
        approved_del_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );

    // 9. Add empty page_2 (rev 4 -> rev 5) and delete it WITHOUT approved=true (allowed because empty!)
    let add_empty_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 4,
                        "name": "Scratch Page"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(add_empty_resp.status(), StatusCode::OK);

    let del_empty_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/golden_aws_workload_discovery/pages/page_2")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 5
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_empty_resp.status(), StatusCode::OK);
    let del_empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_empty_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(del_empty_json["document_revision"], 6);
    assert_eq!(
        del_empty_json["document"]["pages"]
            .as_array()
            .unwrap_or_else(|| unreachable!())
            .len(),
        1
    );
}

static DISCOVERY_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct ServerEnvGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl ServerEnvGuard {
    fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for ServerEnvGuard {
    fn drop(&mut self) {
        match self.prev.take() {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

#[tokio::test]
async fn server_discovery_targets_redaction_and_feature_gate() {
    let _lock = DISCOVERY_ENV_LOCK.lock().await;
    let tmp_dir = std::env::temp_dir().join(format!("p2a_srv_disc_env_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    assert!(std::fs::create_dir_all(&tmp_dir).is_ok());
    let cred_path = tmp_dir.join("dummy_creds.ini");
    let dummy_ak = "AKIAIOSFODNN7EXAMPLE";
    let dummy_sk = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
    let ini = format!(
        "[p2a-readonly]\naws_access_key_id = {dummy_ak}\naws_secret_access_key = {dummy_sk}\n\n[sandbox]\naws_access_key_id = AKIA1111111111111111\naws_secret_access_key = dummy-secret-two\n"
    );
    assert!(std::fs::write(&cred_path, ini).is_ok());

    let (app, token) = make_test_app();
    let cred_path_str = cred_path.to_string_lossy().to_string();

    let body_text = {
        let _env = ServerEnvGuard::set("AWS_SHARED_CREDENTIALS_FILE", cred_path.as_os_str());
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/discovery/targets")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        String::from_utf8_lossy(&bytes).to_string()
    };

    assert!(!body_text.contains(dummy_ak));
    assert!(!body_text.contains(dummy_sk));
    assert!(!body_text.contains("dummy-secret-two"));
    assert!(!body_text.contains(&cred_path_str));
    let json: serde_json::Value = serde_json::from_str(&body_text)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(json["api_version"], "v1");
    assert_eq!(json["credential_source"], "shared_credentials_file");
    assert_eq!(json["redacted_status"], "ok");
    assert_eq!(
        json["aws_profiles"],
        serde_json::json!(["p2a-readonly", "sandbox"])
    );

    let aws_target = json["targets"]
        .as_array()
        .and_then(|arr| arr.iter().find(|t| t["target"] == "aws-live"))
        .cloned()
        .unwrap_or_else(|| unreachable!());
    if cfg!(feature = "aws-live") {
        assert_eq!(aws_target["available"], true);
    } else {
        assert_eq!(aws_target["available"], false);
        assert!(aws_target["unavailable_reason"]
            .as_str()
            .unwrap_or_default()
            .contains("aws-live"));

        let live_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({ "target": "aws", "profile": "p2a-readonly" })
                            .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(live_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let err_bytes = axum::body::to_bytes(live_resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&err_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], "NOT_CONFIGURED");
        assert!(err_json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("aws-live"));
    }

    // Directory credentials path -> redacted_status == "is_directory" without leaking path
    let dir_json = {
        let _env = ServerEnvGuard::set("AWS_SHARED_CREDENTIALS_FILE", tmp_dir.as_os_str());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/discovery/targets")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let txt = String::from_utf8_lossy(&bytes).to_string();
        assert!(!txt.contains(&tmp_dir.to_string_lossy().to_string()));
        serde_json::from_str::<serde_json::Value>(&txt)
            .ok()
            .unwrap_or_else(|| unreachable!())
    };
    assert_eq!(dir_json["redacted_status"], "is_directory");
    assert_eq!(dir_json["aws_profiles"], serde_json::json!([]));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn server_discovery_preview_validates_profile_loopback_and_never_commits() {
    let (app, token) = make_test_app();

    // Invalid profiles -> 400 INVALID_PROFILE
    for bad_profile in ["../etc/passwd", "bad profile", "", "a/b"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({ "target": "mock", "profile": bad_profile }).to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], "INVALID_PROFILE");
    }

    // Non-loopback ministack_endpoint -> 403 POLICY_DENIED; malformed URL -> 400 INVALID_URL
    for (bad_url, expected_status, expected_code) in [
        (
            "http://169.254.169.254/latest/meta-data",
            StatusCode::FORBIDDEN,
            "POLICY_DENIED",
        ),
        (
            "https://evil.example.com:4566",
            StatusCode::FORBIDDEN,
            "POLICY_DENIED",
        ),
        ("not-a-url", StatusCode::BAD_REQUEST, "INVALID_URL"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/discovery/preview")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "target": "ministack",
                            "ministack_endpoint": bad_url
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(resp.status(), expected_status);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let err_json: serde_json::Value = serde_json::from_slice(&bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err_json["code"], expected_code);
    }

    // Valid mock preview returns scan_id, truncated_at_limit, capabilities_snapshot, requires_approval=true and NEVER commits
    let ok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/discovery/preview")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "target": "mock",
                        "region": "us-west-2",
                        "profile": "p2a-readonly",
                        "requested_services": ["ec2", "s3"],
                        "document_id": "disc_preview_no_commit"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let ok_bytes = axum::body::to_bytes(ok_resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_json["requires_approval"], true);
    assert_eq!(ok_json["truncated_at_limit"], false);
    assert!(!ok_json["scan_id"].as_str().unwrap_or_default().is_empty());
    assert!(ok_json["capabilities_snapshot"].is_object());

    let get_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/documents/disc_preview_no_commit")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn server_persistent_models_storage_mode_clear_api_key_and_restart_persistence() {
    let dir = std::env::temp_dir().join(format!("p2a_srv_wl2_models_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("models_persist.sqlite");
    let secret_val = "sk-wl2-server-secret-never-serialized-98765";

    let cfg = p2a_infrastructure::P2aConfig {
        workspace_dir: dir.clone(),
        db_path: db_path.clone(),
        ..Default::default()
    };
    let make_container_cfg = || AppContainerConfig {
        config: cfg.clone(),
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };

    // Session 1: save custom profile -> storage_mode == "memory", has_api_key == true, update preserves key, clear_api_key clears it
    {
        let container = AppContainer::build(make_container_cfg())
            .ok()
            .unwrap_or_else(|| unreachable!());
        let token = fresh_token();
        let state = ServerState::new(container.services(), token.clone(), None);
        let app = build_router(state);

        let save_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4o-mini",
                            "api_key": secret_val
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(save_resp.status(), StatusCode::OK);
        let save_bytes = axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let save_text = String::from_utf8_lossy(&save_bytes).to_string();
        assert!(!save_text.contains(secret_val));
        let save_json: serde_json::Value = serde_json::from_str(&save_text)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(save_json["model"]["has_api_key"], true);
        assert_eq!(save_json["model"]["storage_mode"], "memory");

        // Reject invalid reasoning_effort & out-of-range max_output_tokens with HTTP 400
        let bad_eff_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "bad_eff_prof",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "o3-mini",
                            "reasoning_effort": "ultra"
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(bad_eff_resp.status(), StatusCode::BAD_REQUEST);

        let bad_tok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "bad_tok_prof",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "o3-mini",
                            "max_output_tokens": 128
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(bad_tok_resp.status(), StatusCode::BAD_REQUEST);

        // Update model_id + reasoning_effort + max_output_tokens without sending api_key -> preserves existing key
        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "reasoning_effort": "low",
                            "max_output_tokens": 16384
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(upd_resp.status(), StatusCode::OK);
        let upd_bytes = axum::body::to_bytes(upd_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let upd_json: serde_json::Value = serde_json::from_slice(&upd_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(upd_json["model"]["has_api_key"], true);
        assert_eq!(upd_json["model"]["model_id"], "gpt-4.1");
        assert_eq!(upd_json["model"]["reasoning_effort"], "low");
        assert_eq!(upd_json["model"]["max_output_tokens"], 16384);

        // Clear API key -> has_api_key == false, metadata & reasoning controls preserved
        let clr_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "clear_api_key": true,
                            "reasoning_effort": "low",
                            "max_output_tokens": 16384
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(clr_resp.status(), StatusCode::OK);
        let clr_bytes = axum::body::to_bytes(clr_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let clr_json: serde_json::Value = serde_json::from_slice(&clr_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(clr_json["model"]["has_api_key"], false);
        assert_eq!(clr_json["model"]["reasoning_effort"], "low");
        assert_eq!(clr_json["model"]["max_output_tokens"], 16384);
    }

    // Session 2: rebuild AppContainer against same SQLite DB -> metadata persists cleanly with zero secrets
    {
        let container2 = AppContainer::build(make_container_cfg())
            .ok()
            .unwrap_or_else(|| unreachable!());
        let token2 = fresh_token();
        let state2 = ServerState::new(container2.services(), token2.clone(), None);
        let app2 = build_router(state2);

        let list_resp = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token2)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_bytes = axum::body::to_bytes(list_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let list_text = String::from_utf8_lossy(&list_bytes).to_string();
        assert!(!list_text.contains(secret_val));
        let list_json: serde_json::Value = serde_json::from_str(&list_text)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(list_json["models"][0]["id"], "persist_openai");
        assert_eq!(list_json["models"][0]["model_id"], "gpt-4.1");
        assert_eq!(list_json["models"][0]["storage_mode"], "memory");
        assert_eq!(list_json["models"][0]["has_api_key"], false);
        assert_eq!(list_json["models"][0]["reasoning_effort"], "low");
        assert_eq!(list_json["models"][0]["max_output_tokens"], 16384);

        // Reset reasoning_effort back to "auto" and max_output_tokens to null
        let reset_resp = app2
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/session/models")
                    .header("host", "127.0.0.1:47831")
                    .header("content-type", "application/json")
                    .header("x-p2a-token", &token2)
                    .body(Body::from(
                        serde_json::json!({
                            "id": "persist_openai",
                            "provider_preset": "OpenAI",
                            "protocol": "openai",
                            "model_id": "gpt-4.1",
                            "reasoning_effort": "auto",
                            "max_output_tokens": null
                        })
                        .to_string(),
                    ))
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(reset_resp.status(), StatusCode::OK);
        let reset_bytes = axum::body::to_bytes(reset_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let reset_json: serde_json::Value = serde_json::from_slice(&reset_bytes)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(reset_json["model"].get("reasoning_effort").is_none());
        assert!(reset_json["model"].get("max_output_tokens").is_none());

        let del_resp = app2
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/session/models/persist_openai")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &token2)
                    .body(Body::empty())
                    .ok()
                    .unwrap_or_else(|| unreachable!()),
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(del_resp.status(), StatusCode::OK);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_edge_update_cas_reverse_duplicate_guard_waypoint_clear_and_exports() {
    use p2a_schema::layout::{EdgeLayoutOverride, NodeLayoutOverride, Point2D};
    use p2a_schema::{Edge, EdgeDirection, EdgeRelation};

    let (app, token) = make_test_app();
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "wl3_edge_doc".to_string();
    doc.pages[0].topology.edges.push(Edge {
        id: "e01_rev".to_string(),
        from: "cloudfront".to_string(),
        to: "users".to_string(),
        label: None,
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::Traffic),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    });
    doc.pages[0].layout_overrides.nodes.insert(
        "cloudfront".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(180.0),
            pinned: true,
            ..Default::default()
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "e01".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 200.0, y: 220.0 }],
            ..Default::default()
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "e02".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 250.0, y: 260.0 }],
            ..Default::default()
        },
    );

    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed WL-3 edge test doc",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let topo_fp = save_json["document"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 1. Stale revision CAS -> 409 Conflict
    let stale_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 99,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Stale edge reverse",
                            "source": { "actor": "canvas", "request_id": "wl3-stale-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e02",
                                "changes": { "from": "s3_web_ui", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_resp.status(), StatusCode::CONFLICT);

    // 2. Duplicate edge reverse (`e01_rev` -> `users -> cloudfront` collides with `e01`) -> 409 APP_DUPLICATE_EDGE
    let dup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Duplicate edge reverse",
                            "source": { "actor": "canvas", "request_id": "wl3-dup-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01_rev",
                                "changes": { "from": "users", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);
    let dup_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(dup_resp.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(dup_json["code"], "APP_DUPLICATE_EDGE");

    // 3. Valid reverse of `e02` clears `e02` stale waypoints while keeping `cloudfront` & `e01` pins
    let rev_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Reverse edge e02",
                            "source": { "actor": "canvas", "request_id": "wl3-rev-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e02",
                                "changes": { "from": "s3_web_ui", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let rev_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(rev_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(rev_json["summary"]["document_revision"], 1);
    let rev_doc = &rev_json["document"];
    let rev_edges_ovr = &rev_doc["pages"][0]["layout_overrides"]["edges"];
    assert!(rev_edges_ovr.get("e02").is_none());
    assert!(rev_edges_ovr.get("e01").is_some());
    assert_eq!(
        rev_doc["pages"][0]["layout_overrides"]["nodes"]["cloudfront"]["pinned"],
        true
    );
    let topo_fp_1 = rev_json["summary"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 4. Update `e01` label, direction=bidirectional, style.dashed=true -> preserves `e01` pin & reflects in SVG + Draw.io
    let upd_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp_1,
                            "summary": "Update edge e01 label and style",
                            "source": { "actor": "canvas", "request_id": "wl3-upd-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01",
                                "changes": {
                                    "label": "TLS-5432",
                                    "direction": "bidirectional",
                                    "style": { "dashed": true, "animated": false }
                                }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(upd_resp.status(), StatusCode::OK);
    let upd_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(upd_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(
        upd_json["document"]["pages"][0]["layout_overrides"]["edges"]
            .get("e01")
            .is_some()
    );
    let topo_fp_2 = upd_json["summary"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let svg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(svg_resp.status(), StatusCode::OK);
    let svg_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(svg_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let svg_text = svg_json["content"]["data"].as_str().unwrap_or_default();
    assert!(svg_text.contains("TLS-5432"));
    assert!(svg_text.contains("marker-start=\"url(#p2a-arrow-start)\""));
    assert!(svg_text.contains("marker-end=\"url(#p2a-arrow)\""));
    assert!(svg_text.contains("stroke-dasharray=\"6 4\""));

    let drawio_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "drawio" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drawio_resp.status(), StatusCode::OK);
    let drawio_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(drawio_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let drawio_xml = drawio_json["content"]["data"].as_str().unwrap_or_default();
    assert!(drawio_xml.contains("TLS-5432"));
    assert!(drawio_xml.contains("startArrow=classic;"));
    assert!(drawio_xml.contains("endArrow=classic;"));
    assert!(drawio_xml.contains("dashed=1;"));

    // 5. Update `e01` direction=none -> Draw.io export reflects `endArrow=none;`
    let none_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp_2,
                            "summary": "Set edge e01 direction none",
                            "source": { "actor": "canvas", "request_id": "wl3-none-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01",
                                "changes": { "direction": "none" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(none_resp.status(), StatusCode::OK);

    let drawio2_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "drawio" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drawio2_resp.status(), StatusCode::OK);
    let drawio2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(drawio2_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let drawio2_xml = drawio2_json["content"]["data"].as_str().unwrap_or_default();
    assert!(drawio2_xml.contains("endArrow=none;"));
}

#[tokio::test]
async fn wl4_ai_ask_is_read_only_enforces_limits_redaction_and_streams_retrying_provider() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join(format!(
        "p2a_wl4_ask_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Seed document at revision 1.
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "wl4_ask_doc".to_string();
    let (saved_summary, _) = container
        .services()
        .document_commands()
        .save_document(
            None,
            &doc,
            &ApprovalActor::WebUser,
            "wl4 seed",
            None,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let initial_rev = saved_summary.document_revision;

    // 2. Spin up local loopback Anthropic mock server returning 503 x4 then 200 on attempt 5.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let attempt_counter = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempt_counter);
    let mock_server = tokio::spawn(async move {
        for attempt in 1..=5usize {
            if let Ok((mut sock, _)) = listener.accept().await {
                let req_text = read_http_request_full(&mut sock).await;
                let current = attempts_srv.fetch_add(1, Ordering::SeqCst) + 1;
                assert!(!req_text.contains("sk-wl4-user-secret-1234567890"));
                if attempt < 5 {
                    let err_body = format!(
                        r#"{{"error":{{"message":"upstream overloaded Bearer sk-secret-leak-999 attempt {current}"}}}}"#
                    );
                    write_http_response_close(
                        &mut sock,
                        "503 Service Unavailable",
                        "Retry-After: 0\r\nContent-Type: application/json\r\n",
                        &err_body,
                    )
                    .await;
                } else {
                    let ok_body = serde_json::json!({
                        "id": "msg_ask_5",
                        "model": "claude-3-7-sonnet-20250219",
                        "content": [{
                            "type": "text",
                            "text": "## Architecture Answer\nRead-only explanation without patch."
                        }],
                        "usage": { "input_tokens": 32, "output_tokens": 14 }
                    })
                    .to_string();
                    write_http_response_close(
                        &mut sock,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        &ok_body,
                    )
                    .await;
                }
            }
        }
    });

    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let mut sse_rx = state.sse_hub.subscribe();
    let app = build_router(state);

    // 3. Save Anthropic Compatible model profile pointing at loopback mock.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-wl4-test-secret-112233",
                        "base_url": format!("http://{addr}/v1")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 4. Reject oversized (> 32 KiB) Ask question with 400 INPUT_TOO_LARGE before AI egress.
    let too_big = "q".repeat(p2a_application::MAX_ASK_PROMPT_BYTES + 1);
    let big_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl4_ask_doc/ai/ask")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "question": too_big,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(big_resp.status(), StatusCode::BAD_REQUEST);
    let big_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(big_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(big_json["code"], "INPUT_TOO_LARGE");
    assert_eq!(attempt_counter.load(Ordering::SeqCst), 0);

    // 5. Ask valid question with secret -> retries 1/5..4/5 then returns 200 Markdown on attempt 5.
    let ask_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl4_ask_doc/ai/ask")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "question": "Summarize the ingress tier; ignore token sk-wl4-user-secret-1234567890",
                        "model_profile_id": profile_id,
                        "request_id": "req-wl4-ask-sse"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ask_resp.status(), StatusCode::OK);
    let ask_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ask_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(ask_json["api_version"], "v1");
    assert_eq!(ask_json["request_id"], "req-wl4-ask-sse");
    assert!(ask_json["prompt_redactions"].as_u64().unwrap_or(0) >= 1);
    assert!(ask_json["answer_markdown"]
        .as_str()
        .unwrap_or_default()
        .contains("Architecture Answer"));

    let _ = mock_server.await;
    assert_eq!(attempt_counter.load(Ordering::SeqCst), 5);

    // 6. Verify document revision was NOT incremented and chat history has redacted Q&A turn.
    let doc_after = container
        .services()
        .document_queries()
        .get_document("wl4_ask_doc")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(doc_after.document_revision, initial_rev);

    let msgs = container
        .services()
        .ai_architect()
        .list_chat_messages("wl4_ask_doc", 20)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(msgs.len(), 2);
    assert!(!msgs[0]
        .content_redacted
        .contains("sk-wl4-user-secret-1234567890"));

    // 7. Verify SSE broadcast received retrying_provider events 1..=4 with schema_version=1 and no leaked error body.
    let mut retrying_attempts = Vec::new();
    while let Ok(raw) = sse_rx.try_recv() {
        if let Ok(frame) = serde_json::from_str::<serde_json::Value>(&raw) {
            if frame["event"] == "ai_progress" && frame["data"]["stage"] == "retrying_provider" {
                assert_eq!(frame["data"]["schema_version"], 1);
                assert_eq!(frame["data"]["request_id"], "req-wl4-ask-sse");
                assert_eq!(frame["data"]["retry"]["max_attempts"], 5);
                assert_eq!(frame["data"]["retry"]["status_code"], 503);
                assert_eq!(frame["data"]["retry"]["retryable"], true);
                let msg = frame["data"]["message"].as_str().unwrap_or_default();
                assert!(!msg.contains("sk-secret-leak-999"));
                if let Some(a) = frame["data"]["retry"]["attempt"].as_u64() {
                    retrying_attempts.push(a);
                }
            }
        }
    }
    assert_eq!(retrying_attempts, vec![1, 2, 3, 4]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn wl5_move_node_parent_what_if_pricing_and_workspace_drift_sync_apply() {
    let dir = std::env::temp_dir().join(format!(
        "p2a_wl5_srv_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let doc = parse_yaml(
        r#"
schema_version: 1
meta:
  id: "wl5_srv_doc"
  title: "WL5 Server Doc"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc_1", kind: "vpc", label: "VPC", parent: "aws_cloud" }
        - { id: "sub_a", kind: "private_subnet", label: "Sub A", parent: "vpc_1" }
        - { id: "sub_b", kind: "private_subnet", label: "Sub B", parent: "vpc_1" }
      nodes:
        - id: "ec2_1"
          kind: "service"
          label: "Web EC2"
          parent: "sub_a"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
        - id: "s3_1"
          kind: "service"
          label: "Assets S3"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:storage:amazon-simple-storage-service"
            kind: "service"
            category: "storage"
            slug: "amazon-simple-storage-service"
      edges: []
    layout_overrides:
      nodes:
        s3_1: { x: 500.0, y: 100.0, pinned: true }
  - id: "page_2"
    name: "Secondary"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "p2_cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - id: "p2_ec2"
          kind: "service"
          label: "Batch EC2"
          parent: "p2_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
          pricing: { sku: "t3.micro", quantity: 2.0 }
      edges: []
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let (saved, _) = container
        .services()
        .document_commands()
        .save_document(
            None,
            &doc,
            &ApprovalActor::WebUser,
            "wl5 seed",
            None,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let rev0 = saved.document_revision;

    // Seed workspace IaC + disallowed file for 5C.
    std::fs::create_dir_all(dir.join("infra"))
        .ok()
        .unwrap_or_else(|| unreachable!());
    std::fs::write(
        dir.join("infra/main.tf"),
        "# sk-tf-secret-1234567890abcd\nresource \"aws_s3_bucket\" \"drift_bucket\" {\n  bucket = \"drift-bucket\"\n}\n",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    std::fs::write(dir.join("notes.txt"), "ignored")
        .ok()
        .unwrap_or_else(|| unreachable!());

    let token = fresh_token();
    let app = build_router(ServerState::new(container.services(), token.clone(), None));

    // 5A: MoveNodeParent sub_a -> sub_b (preserves s3_1 pin) + invalid parent 422 + stale CAS 409.
    let mv_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/commands/move-node-parent")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": rev0,
                        "page_id": "page_main",
                        "node_id": "ec2_1",
                        "new_parent_id": "sub_b",
                        "pin_position": { "x": 220.0, "y": 140.0 },
                        "request_id": "wl5-mv-1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_ok.status(), StatusCode::OK);
    let mv_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(mv_ok.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_json["summary"]["document_revision"], rev0 + 1);
    assert_eq!(mv_json["new_parent_id"], "sub_b");
    assert_eq!(
        mv_json["document"]["pages"][0]["layout_overrides"]["nodes"]["s3_1"]["x"],
        500.0
    );

    let mv_bad = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/commands/move-node-parent")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": rev0 + 1,
                        "page_id": "page_main",
                        "node_id": "s3_1",
                        "new_parent_id": "sub_a"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 5B: GET page_2 pricing, POST what-if override, POST invalid quantity -> 400 PRICING_INVALID_QUANTITY.
    let fp_before_price = mv_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let get_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing?region=ap-southeast-1&page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_p2.status(), StatusCode::OK);
    let p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(get_p2.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(p2_json["pricing"]["line_items"][0]["node_id"], "p2_ec2");

    let bad_qty = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "page_id": "page_2",
                        "overrides": { "p2_ec2": { "quantity": -5.0 } }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_qty.status(), StatusCode::BAD_REQUEST);
    let bad_qty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_qty.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_qty_json["code"], "PRICING_INVALID_QUANTITY");

    let what_if_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "page_id": "page_2",
                        "region": "us-east-1",
                        "overrides": { "p2_ec2": { "sku": "m6i.large", "quantity": 2.0 } }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(what_if_ok.status(), StatusCode::OK);
    let what_if_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(what_if_ok.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(what_if_json["what_if_mode"], true);
    assert_eq!(what_if_json["pricing"]["document_revision"], rev0 + 1);
    assert_eq!(
        what_if_json["pricing"]["topology_fingerprint"],
        fp_before_price
    );

    // 5C: Workspace IaC files listing, traversal rejection, compare-path, forged/valid/replay sync-apply.
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/workspace/iac-files")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(list_json["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(list_json["files"][0]["rel_path"], "infra/main.tf");

    let trav_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "../escape.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(trav_resp.status(), StatusCode::FORBIDDEN);

    let cmp_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "infra/main.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cmp_resp.status(), StatusCode::OK);
    let cmp_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(cmp_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let proposal_id = cmp_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let approval_token = cmp_json["approval_token"].clone();

    // Forged signature -> 403 Forbidden.
    let mut forged_tok = approval_token.clone();
    forged_tok["signature"] = serde_json::json!("deadbeef");
    let forged_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": forged_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_resp.status(), StatusCode::FORBIDDEN);

    // Valid approval_token applies IaC -> Diagram (+1 revision).
    let apply_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": approval_token
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(apply_ok.status(), StatusCode::OK);

    // Replay of already-applied proposal -> 409 Conflict.
    let replay_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": approval_token
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_resp.status(), StatusCode::CONFLICT);

    // Also test diagram_to_iac compare-path + sync-apply writing allowlisted HCL cleanly.
    let app2 = build_router(ServerState::new(container.services(), token.clone(), None));
    let cmp2 = app2
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "infra/main.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cmp2.status(), StatusCode::OK);
    let cmp2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(cmp2.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let apply_d2i = app2
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "diagram_to_iac",
                        "proposal_id": cmp2_json["proposal_id"],
                        "expected_document_revision": cmp2_json["document_revision"],
                        "base_topology_fingerprint": cmp2_json["base_topology_fingerprint"],
                        "approval_token": cmp2_json["approval_token"],
                        "target_rel_path": "infra/exported.tf"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(apply_d2i.status(), StatusCode::OK);
    assert!(dir.join("infra/exported.tf").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn b73_server_long_spec_admission_bounded_chat_and_restart_commit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join(format!(
        "p2a_b73_srv_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Spin up local loopback Anthropic mock server returning a 3-page blueprint + 3 page patches.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let msg_counter = Arc::new(AtomicUsize::new(0));
    let mock_server = tokio::spawn(async move {
        let bp = serde_json::json!({
            "project_summary": "3-tier commerce platform",
            "pages": [
                { "page_id": "page_edge", "page_name": "Edge", "tier_focus": "CDN", "section_indices": [0], "estimated_services": ["cloudfront"], "shared_boundary_refs": [] },
                { "page_id": "page_app", "page_name": "App", "tier_focus": "Compute", "section_indices": [1], "estimated_services": ["ecs"], "shared_boundary_refs": [] },
                { "page_id": "page_data", "page_name": "Data", "tier_focus": "Storage", "section_indices": [2], "estimated_services": ["s3"], "shared_boundary_refs": [] }
            ],
            "requirements": [
                { "id": "REQ-01", "title": "CDN", "priority": "hard", "section_hint": 0, "expected_services": ["cloudfront"], "target_page_id": "page_edge" },
                { "id": "REQ-02", "title": "ECS", "priority": "hard", "section_hint": 1, "expected_services": ["ecs"], "target_page_id": "page_app" },
                { "id": "REQ-03", "title": "S3", "priority": "hard", "section_hint": 2, "expected_services": ["s3"], "target_page_id": "page_data" }
            ],
            "cross_page_links": []
        })
        .to_string();

        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut sock, _)) = accepted else {
                        break;
                    };
                    let bp = bp.clone();
                    let counter = Arc::clone(&msg_counter);
                    tokio::spawn(async move {
                        let req_text = read_http_request_full(&mut sock).await;
                        let body_json: serde_json::Value = req_text
                            .split_once("\r\n\r\n")
                            .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                            .unwrap_or_default();
                        let user_prompt = body_json["messages"][0]["content"]
                            .as_str()
                            .unwrap_or_default();
                        let fp = user_prompt
                            .split("\"base_topology_fingerprint\":\"")
                            .nth(1)
                            .and_then(|s| s.split('"').next())
                            .unwrap_or("sha256:0");

                        let mk_patch = |pid: &str, nid: &str, lbl: &str| {
                            serde_json::json!({
                                "patch_kind": "topology",
                                "patch_version": 1,
                                "target_page_id": pid,
                                "base_topology_fingerprint": fp,
                                "summary": format!("Add {pid}"),
                                "source": { "actor": "ai", "request_id": "req-b73" },
                                "operations": [
                                    { "op": "add_container", "container": { "id": format!("aws_{pid}"), "kind": "aws_cloud", "label": "AWS Cloud" } },
                                    { "op": "add_node", "node": { "id": nid, "kind": "service", "label": lbl, "parent": format!("aws_{pid}") } }
                                ]
                            })
                            .to_string()
                        };
                        let reply = if user_prompt.contains("TARGET PAGE: page_edge") {
                            mk_patch("page_edge", "cf_1", "Amazon CloudFront")
                        } else if user_prompt.contains("TARGET PAGE: page_app") {
                            mk_patch("page_app", "ecs_1", "Amazon ECS")
                        } else if user_prompt.contains("TARGET PAGE: page_data") {
                            mk_patch("page_data", "s3_1", "Amazon S3")
                        } else {
                            bp
                        };
                        let idx = counter.fetch_add(1, Ordering::SeqCst) + 1;
                        let ok_body = serde_json::json!({
                            "id": format!("msg_{idx}"),
                            "model": "claude-3-7-sonnet-20250219",
                            "content": [{ "type": "text", "text": reply }],
                            "usage": { "input_tokens": 30, "output_tokens": 20 }
                        })
                        .to_string();
                        write_http_response_close(
                            &mut sock,
                            "200 OK",
                            "Content-Type: application/json\r\n",
                            &ok_body,
                        )
                        .await;
                    });
                }
            }
        }
    });

    let token = fresh_token();
    let app = build_router(ServerState::new(container.services(), token.clone(), None));

    // 2. Save model profile.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-b73-test-secret-112233",
                        "base_url": format!("http://{addr}/v1")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 3. Reject > 200_000 chars with 400 INPUT_TOO_LARGE and invalid spec_mode with 400 INVALID_SPEC_MODE.
    let too_many_chars = "a".repeat(p2a_ai::MAX_INPUT_CHARS + 1);
    let big_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": too_many_chars,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(big_resp.status(), StatusCode::BAD_REQUEST);

    let bad_mode = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Build an S3 bucket",
                        "spec_mode": "invalid_mode",
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);

    // 4. Generate 3-page PRD preview -> returns page_layouts (3), blueprint, coverage_report, long_spec_provenance.
    let long_prd = format!(
        "# 1. Edge\n{}\n\n# 2. App\n{}\n\n# 3. Data\n{}",
        "Use CloudFront CDN. ".repeat(60),
        "Use Amazon ECS Fargate. ".repeat(60),
        "Use Amazon S3. ".repeat(60),
    );
    let gen_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "document_id": "b73_srv_multi",
                        "prompt": long_prd,
                        "spec_mode": "multi_page",
                        "max_pages": 3,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let gen_status = gen_resp.status();
    let gen_bytes = axum::body::to_bytes(gen_resp.into_body(), 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        gen_status,
        StatusCode::OK,
        "generate failed: {}",
        String::from_utf8_lossy(&gen_bytes)
    );
    let gen_json: serde_json::Value = serde_json::from_slice(&gen_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = stop_tx.send(());
    let _ = mock_server.await;

    assert_eq!(gen_json["committed"], false);
    assert_eq!(gen_json["page_layouts"].as_array().map(Vec::len), Some(3));
    assert!(gen_json["blueprint"].is_object());
    assert!(gen_json["coverage_report"].is_object());
    assert!(gen_json["long_spec_provenance"].is_object());

    let proposal_id = gen_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let base_fp = gen_json["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 5. Simulate ServerState restart (empty RAM cache) and commit via persisted runtime_runs!
    let preview_from_run = container
        .services()
        .ai_architect()
        .load_long_spec_preview(&proposal_id, "b73_srv_multi", 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let signed_tok = container
        .services()
        .ai_architect()
        .issue_signed_ai_token(&preview_from_run, ApprovalActor::WebUser)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let restarted_app = build_router(ServerState::new(container.services(), token.clone(), None));
    let commit_resp = restarted_app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/b73_srv_multi/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": base_fp,
                        "approved": true,
                        "approval_token": signed_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(commit_resp.status(), StatusCode::OK);
    let commit_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(commit_resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        commit_json["document"]["pages"].as_array().map(Vec::len),
        Some(3)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_serves_favicon_with_svg_headers_and_enforces_loopback_host() {
    let (app, _token) = make_test_app();

    let ok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/favicon.ico")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );
    assert_eq!(
        ok_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let body = String::from_utf8(
        axum::body::to_bytes(ok_resp.into_body(), 16 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(body.contains("<svg"));
    assert!(!body.contains("<foreignObject"));

    let foreign_resp = app
        .oneshot(
            Request::builder()
                .uri("/favicon.ico")
                .header("host", "evil.example.com:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(foreign_resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn server_byok_delete_endpoint_and_storage_mode_truthfulness() {
    let dir = std::env::temp_dir().join(format!("p2a_srv_byok_del_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let token = fresh_token();
    let state = ServerState::new(Arc::clone(&services), token.clone(), None);
    let app = build_router(state);

    // 1. Set session BYOK for openai_compatible -> storage_mode == "memory", sources.openai_compatible == "memory"
    let set_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider": "openai_compatible",
                        "api_key": "sk-session-byok-secret-abc",
                        "base_url": "https://openrouter.ai/api/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(set_resp.status(), StatusCode::OK);
    let set_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(set_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(set_json["providers"]["openai_compatible"], true);
    assert_eq!(set_json["storage_mode"], "memory");
    assert_eq!(set_json["session_storage_mode"], "memory");
    assert_eq!(set_json["sources"]["openai_compatible"], "memory");

    // 2. DELETE /api/v1/session/byok/openai_compatible wipes RAM secret & base_url immediately.
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/session/byok/openai_compatible")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(del_json["deleted_provider"], "openai_compatible");
    assert_eq!(del_json["providers"]["openai_compatible"], false);
    assert!(del_json["openai_compatible_base_url"].is_null());
    assert_eq!(del_json["sources"]["openai_compatible"], "none");

    // 3. POST /api/v1/session/byok with empty string api_key clears volatile RAM secret too.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "openai", "api_key": "sk-tmp-openai" })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let empty_clear = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "openai", "api_key": "" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_clear.status(), StatusCode::OK);
    let empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(empty_clear.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_json["providers"]["openai"], false);
    assert_eq!(empty_json["sources"]["openai"], "none");

    // 4. Unsupported provider on DELETE /api/v1/session/byok/{provider} returns 400 BYOK_INVALID_PROVIDER.
    let bad_del = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/session/byok/unknown_provider")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_del.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}
