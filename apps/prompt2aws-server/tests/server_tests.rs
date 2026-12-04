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

    let wiring_web = Arc::new(
        RuntimeWiring::initialize(cfg_web)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let wiring_mcp = Arc::new(
        RuntimeWiring::initialize(cfg_mcp)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );

    let token = generate_session_token();
    let app = build_router(ServerState::new(wiring_web, token.clone(), None));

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
    let mut external_doc =
        p2a_ports::DocumentRepository::get_document(wiring_mcp.repo.as_ref(), "shared_cas_doc")
            .ok()
            .flatten()
            .unwrap_or_else(|| unreachable!());
    external_doc.meta.title = "Updated by MCP Writer".to_string();
    external_doc.document_revision = 1;
    let ext_saved = p2a_ports::DocumentRepository::save_document(
        wiring_mcp.repo.as_ref(),
        Some(0),
        &external_doc,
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
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let token = generate_session_token();
    let state = ServerState::new(wiring, token.clone(), None);
    let mut sse_rx = state.events_tx.subscribe();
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join("p2a_server_session_models_tests");
    let wiring = Arc::new(
        RuntimeWiring::initialize_in_memory(&dir)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let token = generate_session_token();
    let state = ServerState::new(wiring, token.clone(), None);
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

    // 3. Spin up local loopback Anthropic mock server for /test, /documents/generate, and /ai/propose
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let mock_server = tokio::spawn(async move {
        // Call 1: POST /api/v1/session/models/test (probe)
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(req_text.starts_with("post /v1/messages "));
            assert!(req_text.contains("x-api-key: sk-ant-session-secret-11223344"));
            assert!(req_text.contains("anthropic-version: 2023-06-01"));
            let body = r#"{"id":"msg_probe","model":"claude-3-7-sonnet-20250219","content":[{"type":"text","text":"OK"}],"usage":{"input_tokens":4,"output_tokens":2}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Call 2: POST /api/v1/documents/generate using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 32768];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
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
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Call 3: POST /api/v1/documents/{id}/ai/propose using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 32768];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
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
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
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
    assert!(state.get_session_model_secret(&profile_id).is_some());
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
    assert!(state.get_session_model_secret(&profile_id).is_none());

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
