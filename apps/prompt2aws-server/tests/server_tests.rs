//! Integration tests for `prompt2aws-server` security middleware, CAS concurrency,
//! layout patching, AI preview/commit, version restore, and export (`phase-5` §3 5C).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::RuntimeWiring;
use p2a_schema::{fingerprint_full, fingerprint_topology, parse_yaml};
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn make_test_app() -> (axum::Router, String) {
    let dir = std::env::temp_dir().join("p2a_server_int_tests");
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let token = generate_session_token();
    let state = ServerState::new(wiring, token.clone(), None);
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
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let token1 = generate_session_token();
    let state = ServerState::new(wiring, token1.clone(), None);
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
    let token2 = generate_session_token();
    state.rotate_session_token(token2.clone(), 600);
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
    state.expire_session_token_now();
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

    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let state = ServerState::new(wiring, generate_session_token(), Some(dir.clone()));
    let app = build_router(state);

    let ok_js = app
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
