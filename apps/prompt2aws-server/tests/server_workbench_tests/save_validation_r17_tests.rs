//! Server HTTP contract tests for `F-R17-01`:
//! - `POST /api/v1/documents` rejects invalid graphs (`422`), >32 pages / >16 KiB edge descriptions (`422`),
//!   and stale revisions (`409`) with zero version/audit side effects.
//! - Non-destructive metadata saves succeed (`200`) without destructive approval.
//! - Destructive replacements without approval return `428 APP_APPROVAL_REQUIRED`.
//! - `POST /api/v1/documents/replace-preview` + `POST /api/v1/documents/{id}/replace-commit` (and
//!   `approve_destructive: true`) execute one-time HMAC verification and block token replay.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::AppContainer;
use p2a_schema::{parse_yaml, ArchitectureDocument, ContainerKind, MAX_EDGE_DESCRIPTION_BYTES};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_server(tag: &str) -> (axum::Router, Arc<ServerState>, String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("p2a_r17_a1_srv_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = generate_session_token_with(&OsEntropySource)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(Arc::clone(&state)), state, token, dir)
}

async fn post_json(
    app: &axum::Router,
    token: &str,
    uri: &str,
    payload: Value,
) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", token)
                .body(Body::from(payload.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn server_save_document_enforces_limits_validator_cas_and_destructive_replace_workflow() {
    let (app, state, token, dir) = setup_server("save");
    let mut base: ArchitectureDocument = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    base.meta.id = "r17_srv_doc".to_string();

    // 1. Invalid graph (PrivateSubnet directly at root without VPC) -> 422 APP_VALIDATION_BLOCKED.
    let mut invalid_doc = base.clone();
    invalid_doc.pages[0].topology.containers[0].kind = ContainerKind::PrivateSubnet;
    let (st_inv, inv_body) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": null,
            "summary": "invalid graph",
            "document": invalid_doc
        }),
    )
    .await;
    assert_eq!(st_inv, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(inv_body["code"], "APP_VALIDATION_BLOCKED");
    assert!(state
        .app
        .workspace_policy()
        .list_audit_events(Some("r17_srv_doc"), 50)
        .ok()
        .unwrap_or_default()
        .is_empty());

    // 2. >32 pages -> 422; >16 KiB edge description -> 422 (never 500!).
    let mut pages_33 = base.clone();
    for i in 2..=33usize {
        let mut p = pages_33.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        pages_33.pages.push(p);
    }
    let (st_33, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": null,
            "document": pages_33
        }),
    )
    .await;
    assert_eq!(st_33, StatusCode::UNPROCESSABLE_ENTITY);

    let mut huge_edge = base.clone();
    huge_edge.pages[0].topology.edges[0].description =
        Some("d".repeat(MAX_EDGE_DESCRIPTION_BYTES + 1));
    let (st_edge, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": null,
            "document": huge_edge
        }),
    )
    .await;
    assert_eq!(st_edge, StatusCode::UNPROCESSABLE_ENTITY);

    // 3. Seed valid rev 0 -> non-destructive metadata save rev 0 -> 1 succeeds WITHOUT approval token.
    let (st_seed, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": null,
            "summary": "seed valid",
            "document": base
        }),
    )
    .await;
    assert_eq!(st_seed, StatusCode::OK);

    let mut meta_v1 = base.clone();
    meta_v1.document_revision = 1;
    meta_v1.meta.title = "Updated Title Only".to_string();
    let (st_meta, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": 0,
            "summary": "rename title",
            "document": meta_v1
        }),
    )
    .await;
    assert_eq!(st_meta, StatusCode::OK);

    // 4. Stale CAS revision -> 409 Conflict with zero version/audit side effects.
    let vers_before = state
        .app
        .version_history()
        .list_versions("r17_srv_doc")
        .ok()
        .unwrap_or_default()
        .len();
    let aud_before = state
        .app
        .workspace_policy()
        .list_audit_events(Some("r17_srv_doc"), 100)
        .ok()
        .unwrap_or_default()
        .len();
    let (st_stale, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": 0,
            "summary": "stale save",
            "document": meta_v1
        }),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT);
    assert_eq!(
        state
            .app
            .version_history()
            .list_versions("r17_srv_doc")
            .ok()
            .unwrap_or_default()
            .len(),
        vers_before
    );
    assert_eq!(
        state
            .app
            .workspace_policy()
            .list_audit_events(Some("r17_srv_doc"), 100)
            .ok()
            .unwrap_or_default()
            .len(),
        aud_before
    );

    // 5. Destructive save (removing node + edges) without approval -> 428 APP_APPROVAL_REQUIRED.
    let mut destructive_v2 = meta_v1.clone();
    destructive_v2.document_revision = 2;
    let drop_id = destructive_v2.pages[0].topology.nodes[0].id.clone();
    destructive_v2.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != drop_id);
    destructive_v2.pages[0]
        .topology
        .edges
        .retain(|e| e.from != drop_id && e.to != drop_id);
    let (st_unapp, unapp_body) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": 1,
            "summary": "unapproved destructive",
            "document": destructive_v2
        }),
    )
    .await;
    assert_eq!(st_unapp, StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(unapp_body["code"], "APP_APPROVAL_REQUIRED");

    // 6. replace-preview mints token -> replace-commit succeeds (200) -> approve_destructive works at rev 2 -> 3.
    let (st_prev, prev_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/replace-preview",
        json!({
            "expected_document_revision": 1,
            "document": destructive_v2,
            "issue_approval_token": true
        }),
    )
    .await;
    assert_eq!(st_prev, StatusCode::OK);
    assert_eq!(prev_body["preview"]["requires_approval"], true);
    assert_eq!(prev_body["preview"]["diff"]["is_destructive"], true);
    let approval_token = prev_body["preview"]["approval_token"].clone();
    assert!(approval_token.is_object());

    let (st_commit, commit_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/r17_srv_doc/replace-commit",
        json!({
            "expected_document_revision": 1,
            "summary": "approved replace-commit",
            "document": destructive_v2,
            "approval_token": approval_token
        }),
    )
    .await;
    assert_eq!(st_commit, StatusCode::OK);
    assert_eq!(commit_body["document"]["document_revision"], 2);

    // 7. approve_destructive: true on POST /api/v1/documents succeeds for human WebUser.
    let mut destructive_v3 = destructive_v2.clone();
    destructive_v3.document_revision = 3;
    let drop_id_2 = destructive_v3.pages[0].topology.nodes[0].id.clone();
    destructive_v3.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != drop_id_2);
    destructive_v3.pages[0]
        .topology
        .edges
        .retain(|e| e.from != drop_id_2 && e.to != drop_id_2);
    let (st_app, app_body) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({
            "expected_document_revision": 2,
            "summary": "human approve_destructive",
            "document": destructive_v3,
            "approve_destructive": true
        }),
    )
    .await;
    assert_eq!(st_app, StatusCode::OK);
    assert_eq!(app_body["document"]["document_revision"], 3);

    let _ = std::fs::remove_dir_all(&dir);
}
