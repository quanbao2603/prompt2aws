//! Integration tests for approval-gated document delete (`WLP-2`) and `save-copy` title support.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use p2a_infrastructure::AppContainer;
use p2a_ports::RuntimeRunRecord;
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

fn setup_server() -> (axum::Router, Arc<ServerState>, String) {
    let dir = std::env::temp_dir().join(format!("p2a_wlp2_srv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = generate_session_token()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(Arc::clone(&state)), state, token)
}

async fn read_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    serde_json::from_slice(&bytes).ok().unwrap_or(Value::Null)
}

async fn create_sample_doc(app: &axum::Router, token: &str, doc_id: &str, title: &str) -> Value {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", token)
                .body(Body::from(
                    json!({
                        "sample_id": "blank",
                        "document_id": doc_id,
                        "title": title
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.status(), StatusCode::OK);
    read_json(resp).await
}

#[tokio::test]
async fn server_delete_document_enforces_2step_approval_cas_replay_cross_doc_and_sse() {
    let (app, state, token) = setup_server();
    let mut sse_rx = state.events_tx.subscribe();

    create_sample_doc(&app, &token, "doc_del_body", "Delete Via Body").await;
    create_sample_doc(&app, &token, "doc_del_hdr", "Delete Via Header").await;

    // Drain document_created events.
    while sse_rx.try_recv().is_ok() {}

    // Attach a runtime_run to doc_del_body to verify cleanup on delete.
    assert!(state
        .services
        .runtime_runs
        .save_run(&RuntimeRunRecord {
            run_id: "run_del_1".to_string(),
            document_id: "doc_del_body".to_string(),
            kind: "mcp_proposal".to_string(),
            document_revision: 0,
            fingerprint: "fp".to_string(),
            engine_version: "1".to_string(),
            status: "pending_approval".to_string(),
            artifact: json!({}),
            created_at_epoch_secs: 1000,
            expires_at_epoch_secs: None,
        })
        .is_ok());

    // 1. Missing revision -> 400 INVALID_INPUT.
    let missing_rev = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_rev.status(), StatusCode::BAD_REQUEST);

    // 2. Malformed X-P2A-Approval-Token -> 400 INVALID_APPROVAL_TOKEN.
    let bad_hdr = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header("x-p2a-approval-token", "not-valid-base64!")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_hdr.status(), StatusCode::BAD_REQUEST);
    let bad_hdr_json = read_json(bad_hdr).await;
    assert_eq!(bad_hdr_json["code"], "INVALID_APPROVAL_TOKEN");

    // 3. Missing approval token -> 428 APP_APPROVAL_REQUIRED (never self-approves).
    let no_tok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_tok.status(), StatusCode::PRECONDITION_REQUIRED);
    let no_tok_json = read_json(no_tok).await;
    assert_eq!(no_tok_json["code"], "APP_APPROVAL_REQUIRED");

    // 4. Stale revision on delete-approval -> 409 Conflict.
    let stale_chal = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_del_body/delete-approval")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "expected_document_revision": 99 }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_chal.status(), StatusCode::CONFLICT);

    // 5. Missing doc on delete-approval -> 404 Not Found.
    let nf_chal = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/does_not_exist/delete-approval")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "expected_document_revision": 0 }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(nf_chal.status(), StatusCode::NOT_FOUND);

    // 6. Issue valid approval token for `doc_del_body` at revision 0.
    let chal_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_del_body/delete-approval")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "expected_document_revision": 0 }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(chal_resp.status(), StatusCode::OK);
    let chal_json = read_json(chal_resp).await;
    assert_eq!(chal_json["api_version"], "v1");
    assert_eq!(chal_json["proposal_id"], "delete_doc:doc_del_body:r0");
    let tok_body = chal_json["approval_token"].clone();

    // 7. Cross-doc token rejection (token for doc_del_body used on doc_del_hdr) -> 403 Forbidden.
    let cross_doc = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_hdr")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 0,
                        "approval_token": tok_body
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cross_doc.status(), StatusCode::FORBIDDEN);

    // 8. Stale revision on DELETE -> 409 Conflict (token remains unconsumed).
    let stale_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 42,
                        "approval_token": tok_body
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_del.status(), StatusCode::CONFLICT);

    // 9. Missing doc on DELETE with token -> 404 Not Found.
    let nf_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/nonexistent_doc")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 0,
                        "approval_token": tok_body
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(nf_del.status(), StatusCode::NOT_FOUND);

    // 10. Valid DELETE via JSON body -> 200 OK, SSE `document_deleted`, runtime_runs cleaned up.
    let ok_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 0,
                        "approval_token": tok_body
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_del.status(), StatusCode::OK);
    let ok_del_json = read_json(ok_del).await;
    assert_eq!(ok_del_json["api_version"], "v1");
    assert_eq!(ok_del_json["deleted"]["id"], "doc_del_body");
    assert_eq!(ok_del_json["deleted"]["document_revision"], 0);
    assert!(state
        .services
        .runtime_runs
        .get_run("run_del_1")
        .ok()
        .flatten()
        .is_none());

    let sse_msg = sse_rx.try_recv().ok().unwrap_or_default();
    let sse_val: Value = serde_json::from_str(&sse_msg).ok().unwrap_or(Value::Null);
    assert_eq!(sse_val["event"], "document_deleted");
    assert_eq!(sse_val["data"]["document_id"], "doc_del_body");
    assert_eq!(sse_val["data"]["revision"], 0);

    // 11. Re-create doc_del_body and replay same token -> 409 Conflict (replay rejected).
    create_sample_doc(&app, &token, "doc_del_body", "Recreated").await;
    let replay_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_body")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 0,
                        "approval_token": tok_body
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_del.status(), StatusCode::CONFLICT);

    // 12. Valid DELETE via Query (?expected_document_revision=0) + Header (base64url X-P2A-Approval-Token) + empty body.
    let chal_hdr = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_del_hdr/delete-approval")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "expected_document_revision": 0 }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(chal_hdr.status(), StatusCode::OK);
    let chal_hdr_json = read_json(chal_hdr).await;
    let tok_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(chal_hdr_json["approval_token"].to_string().as_bytes());
    let ok_hdr_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_del_hdr?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header("x-p2a-approval-token", tok_b64)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_hdr_del.status(), StatusCode::OK);
    let ok_hdr_json = read_json(ok_hdr_del).await;
    assert_eq!(ok_hdr_json["deleted"]["id"], "doc_del_hdr");
}

#[tokio::test]
async fn server_save_copy_supports_custom_title_empty_object_and_empty_body() {
    let (app, _state, token) = setup_server();
    create_sample_doc(&app, &token, "doc_src_copy", "Source Arch").await;

    // 1. Custom title
    let custom = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_src_copy/save-copy")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "title": "  My Custom Copy  " }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(custom.status(), StatusCode::OK);
    let custom_json = read_json(custom).await;
    assert_eq!(custom_json["document"]["meta"]["title"], "My Custom Copy");

    // 2. Empty JSON object `{}`
    let empty_obj = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_src_copy/save-copy")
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
    assert_eq!(empty_obj.status(), StatusCode::OK);
    let empty_obj_json = read_json(empty_obj).await;
    assert_eq!(
        empty_obj_json["document"]["meta"]["title"],
        "Source Arch (My Copy)"
    );

    // 3. Empty body with `content-type: application/json` (legacy/transport call)
    let empty_body = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_src_copy/save-copy")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_body.status(), StatusCode::OK);
    let empty_body_json = read_json(empty_body).await;
    assert_eq!(
        empty_body_json["document"]["meta"]["title"],
        "Source Arch (My Copy)"
    );

    // 4. Blank title is rejected with 400 INVALID_TITLE.
    let bad_title = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_src_copy/save-copy")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(json!({ "title": "   " }).to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_title.status(), StatusCode::BAD_REQUEST);
    let bad_title_json = read_json(bad_title).await;
    assert_eq!(bad_title_json["code"], "INVALID_TITLE");
}
