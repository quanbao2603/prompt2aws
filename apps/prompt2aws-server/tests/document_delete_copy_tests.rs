//! Integration tests for approval-gated document delete (`WLP-2`) and `save-copy` title support.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use p2a_infrastructure::AppContainer;
use p2a_ports::RuntimeRunRecord;
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

fn setup_server() -> (axum::Router, Arc<ServerState>, String) {
    let dir = std::env::temp_dir().join(format!("p2a_wlp2_srv_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = generate_session_token_with(&OsEntropySource)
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
    let mut sse_rx = state.sse_hub.subscribe();

    create_sample_doc(&app, &token, "doc_del_body", "Delete Via Body").await;
    create_sample_doc(&app, &token, "doc_del_hdr", "Delete Via Header").await;

    // Drain document_created events.
    while sse_rx.try_recv().is_ok() {}

    // Attach a runtime_run to doc_del_body to verify cleanup on delete.
    assert!(state
        .app
        .proposal_workflow()
        .records()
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
        .app
        .proposal_workflow()
        .records()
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

#[tokio::test]
async fn server_delete_document_rejects_forged_expired_handles_concurrency_and_retains_audit() {
    let (app, state, token) = setup_server();
    create_sample_doc(&app, &token, "doc_sec_del", "Security Delete Target").await;
    create_sample_doc(&app, &token, "doc_race_del", "Concurrent Race Target").await;

    // 1. Issue valid token, then tamper with signature (forged) -> 403 Forbidden.
    let chal = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/doc_sec_del/delete-approval")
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
    assert_eq!(chal.status(), StatusCode::OK);
    let chal_json = read_json(chal).await;
    let mut forged_tok: p2a_ports::ApprovalToken =
        serde_json::from_value(chal_json["approval_token"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    forged_tok.signature = Some("0000000000000000deadbeef".to_string());

    let forged_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_sec_del?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({ "approval_token": forged_tok }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_resp.status(), StatusCode::FORBIDDEN);
    let forged_json = read_json(forged_resp).await;
    assert_eq!(forged_json["code"], "APP_APPROVAL_REJECTED");

    // 2. Signed but expired token (minted at epoch t=1 -> expires at t=301) -> 403 Forbidden.
    let expired_chal = state
        .app
        .document_commands()
        .request_delete_document_approval("doc_sec_del", 0, p2a_ports::ApprovalActor::WebUser, 1)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let expired_tok = expired_chal.approval_token;

    let expired_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_sec_del?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header(
                    "x-p2a-approval-token",
                    serde_json::to_string(&expired_tok)
                        .ok()
                        .unwrap_or_else(|| unreachable!()),
                )
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(expired_resp.status(), StatusCode::FORBIDDEN);
    let expired_json = read_json(expired_resp).await;
    assert_eq!(expired_json["code"], "APP_APPROVAL_REJECTED");

    // 3. Query + body expected_document_revision mismatch -> 400 INVALID_INPUT.
    let mismatch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_sec_del?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    json!({
                        "expected_document_revision": 1,
                        "approval_token": chal_json["approval_token"]
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mismatch_resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(read_json(mismatch_resp).await["code"], "INVALID_INPUT");

    // 4. Valid body-stripped DELETE with raw JSON `X-P2A-Approval-Token` succeeds, and `audit_events` are retained post-delete.
    let raw_hdr_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/documents/doc_sec_del?expected_document_revision=0")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .header(
                    "x-p2a-approval-token",
                    chal_json["approval_token"].to_string(),
                )
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(raw_hdr_del.status(), StatusCode::OK);

    let audit_rows = state
        .app
        .workspace_policy()
        .list_audit_events(Some("doc_sec_del"), 50)
        .ok()
        .unwrap_or_default();
    assert!(
        audit_rows
            .iter()
            .any(|e| e.action == "delete_document" && e.status == "succeeded"),
        "succeeded delete_document audit event must be retained post-delete"
    );
    assert!(
        audit_rows
            .iter()
            .any(|e| e.action == "delete_document" && e.status == "approval_rejected"),
        "rejected delete_document audit events must be retained post-delete"
    );

    // 5. Concurrent DELETE race with two valid tokens: exactly one succeeds (200) and one fails (404/409).
    let mut race_tokens = Vec::new();
    for _ in 0..2 {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/doc_race_del/delete-approval")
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
        assert_eq!(r.status(), StatusCode::OK);
        race_tokens.push(read_json(r).await["approval_token"].clone());
    }

    let req_a = Request::builder()
        .method("DELETE")
        .uri("/api/v1/documents/doc_race_del?expected_document_revision=0")
        .header("host", "127.0.0.1:47831")
        .header("content-type", "application/json")
        .header("x-p2a-token", &token)
        .body(Body::from(
            json!({ "approval_token": race_tokens[0] }).to_string(),
        ))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let req_b = Request::builder()
        .method("DELETE")
        .uri("/api/v1/documents/doc_race_del?expected_document_revision=0")
        .header("host", "127.0.0.1:47831")
        .header("content-type", "application/json")
        .header("x-p2a-token", &token)
        .body(Body::from(
            json!({ "approval_token": race_tokens[1] }).to_string(),
        ))
        .ok()
        .unwrap_or_else(|| unreachable!());

    let (res_a, res_b) = tokio::join!(app.clone().oneshot(req_a), app.clone().oneshot(req_b));
    let st_a = res_a.ok().map(|r| r.status());
    let st_b = res_b.ok().map(|r| r.status());
    let ok_count = [st_a, st_b]
        .into_iter()
        .filter(|s| *s == Some(StatusCode::OK))
        .count();
    let reject_count = [st_a, st_b]
        .into_iter()
        .filter(|s| matches!(s, Some(StatusCode::NOT_FOUND | StatusCode::CONFLICT)))
        .count();
    assert_eq!(ok_count, 1, "st_a={st_a:?}, st_b={st_b:?}");
    assert_eq!(reject_count, 1, "st_a={st_a:?}, st_b={st_b:?}");
}
