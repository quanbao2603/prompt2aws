//! Integration tests for M1-WEB-P0 (`W-P0-2`, `W-P0-5`, `W-P0-6`, `W-P0-7`, `W-P0-8`, `M-P0-3`).

use std::sync::atomic::Ordering;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header::CACHE_CONTROL, Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use p2a_security::OsEntropySource;
use prompt2aws_server::state::{unix_now_secs, McpTokenSource};
use prompt2aws_server::token_state::{
    load_mcp_http_token_from_env, load_mcp_http_token_from_file, validate_canonical_mcp_token,
};
use prompt2aws_server::workbench::wal_watcher::{poll_wal_once, WalWatcherState};
use prompt2aws_server::{
    build_router, generate_mcp_http_token_with, generate_session_token_with, ServerState,
};
use serde_json::{json, Value};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!("p2a_wp0_{label}_{}_{}", std::process::id(), nanos))
}

fn setup_disk_server(
    dir: &std::path::Path,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
        outbound_net_policy_override: None,
        iac_cli_binary: None,
    })?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(Arc::clone(&state));
    Ok((state, app, token))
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
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await?;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

async fn seed_doc(
    app: &axum::Router,
    token: &str,
    doc_id: &str,
    title: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let mut doc: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    doc["meta"]["id"] = json!(doc_id);
    doc["meta"]["title"] = json!(title);
    doc["document_revision"] = json!(0);
    let (st, res) = send_json(
        app,
        "POST",
        token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": null, "summary": "init", "document": doc })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK);
    Ok(res)
}

#[test]
fn m_p0_3_token_env_and_file_validation_enforces_strict_hex_and_bounds(
) -> Result<(), Box<dyn std::error::Error>> {
    let valid = "0123456789abcdef".repeat(4);
    assert_eq!(validate_canonical_mcp_token(&valid)?, valid);
    assert!(validate_canonical_mcp_token(&valid.to_uppercase()).is_err());
    assert!(validate_canonical_mcp_token(&format!("{valid} ")).is_err());
    assert!(validate_canonical_mcp_token("short").is_err());

    let var_name = format!("P2A_TEST_MCP_TOKEN_{}", std::process::id());
    std::env::set_var(&var_name, &valid);
    assert_eq!(load_mcp_http_token_from_env(&var_name)?, valid);
    std::env::set_var(&var_name, format!("{valid}\n"));
    assert!(load_mcp_http_token_from_env(&var_name).is_err());
    std::env::remove_var(&var_name);

    let dir = unique_temp_dir("tok_file");
    std::fs::create_dir_all(&dir)?;
    let tok_path = dir.join("mcp.token");
    std::fs::write(&tok_path, format!("{valid}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tok_path, std::fs::Permissions::from_mode(0o644))?;
        assert!(load_mcp_http_token_from_file(&tok_path).is_err());
        std::fs::set_permissions(&tok_path, std::fs::Permissions::from_mode(0o600))?;
    }
    assert_eq!(load_mcp_http_token_from_file(&tok_path)?, valid);

    let multiline = dir.join("multi.token");
    std::fs::write(&multiline, format!("{valid}\nextra"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&multiline, std::fs::Permissions::from_mode(0o600))?;
    }
    assert!(load_mcp_http_token_from_file(&multiline).is_err());

    let huge = dir.join("huge.token");
    std::fs::write(&huge, "a".repeat(200))?;
    assert!(load_mcp_http_token_from_file(&huge).is_err());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p0_8_mcp_token_endpoints_enforce_webuser_auth_and_no_store(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("mcp_tok_api");
    let _ = std::fs::remove_dir_all(&dir);
    let (state, app, web_tok) = setup_disk_server(&dir)?;

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/mcp/token")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &web_tok)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await?;
    let disabled_json: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(disabled_json["enabled"], json!(false));
    assert!(disabled_json["token"].is_null());

    let (st_rot_disabled, _) = send_json(
        &app,
        "POST",
        &web_tok,
        "/api/v1/mcp/token/rotate",
        Some(json!({})),
    )
    .await?;
    assert_eq!(st_rot_disabled, StatusCode::CONFLICT);

    // Also test state rotation helper + McpTokenSource metadata.
    let initial = generate_mcp_http_token_with(&OsEntropySource)?;
    state
        .mcp_bridge
        .set_mcp_http_token_with_source(initial.clone(), McpTokenSource::Env);
    let rotated = generate_mcp_http_token_with(&OsEntropySource)?;
    let now = unix_now_secs();
    state
        .mcp_bridge
        .rotate_mcp_http_token_at(rotated.clone(), 600, now);
    assert!(state.mcp_bridge.verify_mcp_http_token(&initial, now + 10));
    assert!(state.mcp_bridge.verify_mcp_http_token(&rotated, now + 10));
    assert!(!state.mcp_bridge.verify_mcp_http_token(&initial, now + 400));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p0_5_paste_drift_compare_mints_approval_token_and_applies_iac_to_diagram(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("drift_paste");
    let _ = std::fs::remove_dir_all(&dir);
    let (_state, app, token) = setup_disk_server(&dir)?;
    seed_doc(&app, &token, "doc_drift_paste", "Drift Paste Doc").await?;

    let hcl = r#"
resource "aws_s3_bucket" "uploaded_bucket" {
  bucket = "uploaded-bucket-w-p0-5"
}
"#;
    let (st, cmp) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_drift_paste/drift/compare",
        Some(json!({
            "source_kind": "terraform",
            "source_id": "web-terraform",
            "content": hcl,
            "policy": "manual_approval_merge"
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::OK, "compare failed: {cmp}");
    assert_eq!(cmp["requires_approval"], json!(true));
    let proposal_id = cmp["proposal_id"].as_str().unwrap_or_default().to_string();
    assert!(proposal_id.starts_with("prop_drift_"));
    assert!(cmp["approval_token"].is_object());

    let (st_apply, applied) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_drift_paste/drift/sync-apply",
        Some(json!({
            "direction": "iac_to_diagram",
            "proposal_id": proposal_id,
            "expected_document_revision": cmp["document_revision"],
            "base_topology_fingerprint": cmp["base_topology_fingerprint"],
            "approval_token": cmp["approval_token"],
            "request_id": "web-sync-paste-test"
        })),
    )
    .await?;
    assert_eq!(st_apply, StatusCode::OK, "sync-apply failed: {applied}");
    assert_eq!(applied["outcome"]["document_revision"], json!(1));
    assert!(applied["outcome"]["committed_document"].is_object());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p0_6_undo_redo_restore_return_layouts_and_fingerprints(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("undo_layouts");
    let _ = std::fs::remove_dir_all(&dir);
    let (_state, app, token) = setup_disk_server(&dir)?;
    let r1 = seed_doc(&app, &token, "doc_undo_layouts", "Undo v1").await?;
    let v1_id = r1["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let (_, mut doc_v2) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/doc_undo_layouts",
        None,
    )
    .await?;
    let mut d2 = doc_v2["document"].take();
    d2["meta"]["title"] = json!("Undo v2");
    d2["document_revision"] = json!(1);
    let (st2, _) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({ "expected_document_revision": 0, "summary": "v2", "document": d2 })),
    )
    .await?;
    assert_eq!(st2, StatusCode::OK);

    let (st_u, undo_res) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_undo_layouts/undo",
        Some(json!({ "expected_document_revision": 1, "active_page_id": "page_main" })),
    )
    .await?;
    assert_eq!(st_u, StatusCode::OK, "undo failed: {undo_res}");
    assert!(!undo_res["layouts"]
        .as_array()
        .map(|a| a.is_empty())
        .unwrap_or(true));
    assert!(!undo_res["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    assert!(!undo_res["full_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .is_empty());

    let (st_r, redo_res) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_undo_layouts/redo",
        Some(json!({ "expected_document_revision": 2 })),
    )
    .await?;
    assert_eq!(st_r, StatusCode::OK);
    assert!(!redo_res["layouts"]
        .as_array()
        .map(|a| a.is_empty())
        .unwrap_or(true));

    let (st_rest, rest_res) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/doc_undo_layouts/versions/{v1_id}/restore"),
        Some(json!({ "expected_document_revision": 3, "approved": true, "active_page_id": "page_main" })),
    )
    .await?;
    assert_eq!(st_rest, StatusCode::OK, "restore failed: {rest_res}");
    assert!(!rest_res["layouts"]
        .as_array()
        .map(|a| a.is_empty())
        .unwrap_or(true));
    assert!(rest_res["summary"]["id"].as_str() == Some("doc_undo_layouts"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p0_7_get_review_dedupes_identical_runtime_runs() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = unique_temp_dir("review_dedupe");
    let _ = std::fs::remove_dir_all(&dir);
    let (state, app, token) = setup_disk_server(&dir)?;
    seed_doc(&app, &token, "doc_review_dedupe", "Review Dedupe").await?;

    // (a) GET /review is strictly read-only and writes ZERO runtime_runs rows.
    for _ in 0..3 {
        let (st, _) = send_json(
            &app,
            "GET",
            &token,
            "/api/v1/documents/doc_review_dedupe/review?budget=500",
            None,
        )
        .await?;
        assert_eq!(st, StatusCode::OK);
    }
    let runs_after_get = state.app.proposal_workflow().list_runs(
        "doc_review_dedupe",
        Some("architecture_findings"),
        20,
    )?;
    assert_eq!(runs_after_get.len(), 0);

    // (b) POST /review/runs persists & deduplicates identical review runs; changing ?budget=750 writes a 2nd run.
    let mut first_run_id = String::new();
    for idx in 0..3 {
        let (st, body) = send_json(
            &app,
            "POST",
            &token,
            "/api/v1/documents/doc_review_dedupe/review/runs?budget=500",
            None,
        )
        .await?;
        assert_eq!(st, StatusCode::OK);
        if idx == 0 {
            assert_eq!(body["deduplicated"], json!(false));
            first_run_id = body["run_id"].as_str().unwrap_or_default().to_string();
            assert!(first_run_id.starts_with("waf_doc_review_dedupe_"));
        } else {
            assert_eq!(body["deduplicated"], json!(true));
            assert_eq!(body["run_id"], json!(first_run_id));
        }
    }
    let runs_same = state.app.proposal_workflow().list_runs(
        "doc_review_dedupe",
        Some("architecture_findings"),
        20,
    )?;
    assert_eq!(runs_same.len(), 1);

    let (st2, body2) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/doc_review_dedupe/review/runs?budget=750",
        None,
    )
    .await?;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(body2["deduplicated"], json!(false));
    let runs_changed = state.app.proposal_workflow().list_runs(
        "doc_review_dedupe",
        Some("architecture_findings"),
        20,
    )?;
    assert_eq!(runs_changed.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p0_2_wal_watcher_preserves_baseline_and_tracks_digest(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("wal_reconnect");
    let _ = std::fs::remove_dir_all(&dir);
    let (state, app, token) = setup_disk_server(&dir)?;
    seed_doc(&app, &token, "doc_wal_base", "WAL Baseline").await?;

    let mut watcher = WalWatcherState::default();
    let mut rx = state.sse_hub.subscribe();
    let initial = poll_wal_once(&state.app, &state.sse_hub, &mut watcher).await?;
    assert_eq!(initial, 0);
    let digest_before = state.sse_hub.workspace_revision_digest();
    assert!(digest_before.is_some());

    // Simulate zero active SSE streams while an external write occurs.
    state
        .sse_hub
        .active_sse_streams()
        .store(0, Ordering::SeqCst);
    let mut doc = state
        .app
        .document_queries()
        .get_document("doc_wal_base")?
        .ok_or("missing seeded doc")?;
    doc.meta.title = "Mutated Externally".to_string();
    doc.document_revision = 1;
    state.app.document_commands().save_document(
        Some(0),
        &doc,
        &ApprovalActor::CliUser,
        "external edit",
        None,
        unix_now_secs(),
    )?;

    // Reconnect and poll with the preserved WalWatcherState baseline.
    state
        .sse_hub
        .active_sse_streams()
        .store(1, Ordering::SeqCst);
    let emitted = poll_wal_once(&state.app, &state.sse_hub, &mut watcher).await?;
    assert_eq!(emitted, 1);
    let raw_event = rx.try_recv()?;
    let ev: Value = serde_json::from_str(&raw_event)?;
    assert_eq!(ev["event"], json!("external_doc_updated"));
    assert_ne!(state.sse_hub.workspace_revision_digest(), digest_before);

    // W-P0-2: GET /api/v1/events "connected" event includes workspace_revision_digest.
    let expected_digest = state.sse_hub.workspace_revision_digest();
    let sse_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/events")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let mut stream = std::pin::pin!(sse_resp.into_body().into_data_stream());
    let first_chunk = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        std::future::poll_fn(|cx| futures_core::Stream::poll_next(stream.as_mut(), cx)),
    )
    .await?
    .ok_or("SSE stream ended before connected frame")??;
    let first_text = String::from_utf8_lossy(&first_chunk);
    let data_line = first_text
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .ok_or_else(|| format!("missing SSE data line in connected frame: {first_text}"))?;
    let connected_ev: Value = serde_json::from_str(data_line)?;
    assert_eq!(connected_ev["event"], json!("connected"));
    assert_eq!(
        connected_ev["data"]["workspace_revision_digest"],
        json!(expected_digest)
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn s0_7_save_document_assigns_next_revision_on_backend_without_client_increment(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("s0_7_rev_assign");
    let _ = std::fs::remove_dir_all(&dir);
    let (_state, app, token) = setup_disk_server(&dir)?;
    seed_doc(&app, &token, "doc_s0_7_rev", "Initial Title").await?;

    let (_, mut fetched) =
        send_json(&app, "GET", &token, "/api/v1/documents/doc_s0_7_rev", None).await?;
    let mut doc = fetched["document"].take();
    assert_eq!(doc["document_revision"], json!(0));
    doc["meta"]["title"] = json!("Renamed Without Client Bump");
    // Client sends stale/un-bumped document_revision=0 alongside expected_document_revision=0;
    // backend assigns document_revision=1 atomically after CAS passes.
    let (st_ok, ok_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": 0,
            "summary": "Rename via CAS",
            "document": doc
        })),
    )
    .await?;
    assert_eq!(st_ok, StatusCode::OK, "save failed: {ok_body}");
    assert_eq!(ok_body["document"]["document_revision"], json!(1));
    assert_eq!(
        ok_body["document"]["title"],
        json!("Renamed Without Client Bump")
    );

    // Stale expected_document_revision=0 against live revision 1 MUST still reject with 409 Conflict.
    let (st_conflict, conflict_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": 0,
            "summary": "Stale rename",
            "document": doc
        })),
    )
    .await?;
    assert_eq!(st_conflict, StatusCode::CONFLICT);
    assert_eq!(conflict_body["code"], json!("APP_EDIT_GATE_CONFLICT"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(feature = "mcp-http")]
mod mcp_http_w_p0_tests {
    use super::*;
    use prompt2aws_mcp::{
        ExportWriteFn, McpHttpBridge, McpHttpConfig, MCP_MODERN_PROTOCOL_VERSION,
        META_PROTOCOL_VERSION_KEY,
    };

    fn setup_mcp_server(
        dir: &std::path::Path,
        mcp_tok: String,
    ) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
        let cfg = P2aConfig {
            workspace_dir: dir.to_path_buf(),
            db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
            ..Default::default()
        };
        let container = AppContainer::build(AppContainerConfig {
            config: cfg,
            use_in_memory_db: false,
            use_embedded_catalog_only: true,
            disable_os_keyring: true,
            outbound_net_policy_override: None,
            iac_cli_binary: None,
        })?;
        let web_tok = generate_session_token_with(&OsEntropySource)?;
        let state = ServerState::new(container.services(), web_tok.clone(), None);
        let writer: ExportWriteFn = container.workspace_bytes_writer();
        let cfg = McpHttpConfig::new(container.workspace_root());
        let bridge = Arc::new(McpHttpBridge::new(container.services(), writer, cfg)?);
        state
            .mcp_bridge
            .enable_mcp_http_with_source(bridge, mcp_tok, McpTokenSource::File, true);
        state.mcp_bridge.set_bound_port(47831);
        let app = build_router(Arc::clone(&state));
        Ok((state, app, web_tok))
    }

    #[tokio::test]
    async fn m_p0_3_and_w_p0_8_http_mcp_token_rotation_and_headers(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = unique_temp_dir("mcp_http_wp0");
        let _ = std::fs::remove_dir_all(&dir);
        let mcp_tok = generate_mcp_http_token_with(&OsEntropySource)?;
        let (_state, app, web_tok) = setup_mcp_server(&dir, mcp_tok.clone())?;

        // GET /api/v1/mcp/token rejects mcp_http_token & accepts web_tok
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/mcp/token")
                    .header("host", "127.0.0.1:47831")
                    .header("x-p2a-token", &mcp_tok)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let (st_get, tok_dto) = send_json(&app, "GET", &web_tok, "/api/v1/mcp/token", None).await?;
        assert_eq!(st_get, StatusCode::OK);
        assert_eq!(tok_dto["enabled"], json!(true));
        assert_eq!(tok_dto["token"], json!(mcp_tok));
        assert_eq!(tok_dto["token_source"], json!("file"));
        assert_eq!(tok_dto["mcp_apps_enabled"], json!(true));

        let (st_rot, rot_dto) = send_json(
            &app,
            "POST",
            &web_tok,
            "/api/v1/mcp/token/rotate",
            Some(json!({})),
        )
        .await?;
        assert_eq!(st_rot, StatusCode::OK);
        let new_tok = rot_dto["token"].as_str().unwrap_or_default().to_string();
        assert_ne!(new_tok, mcp_tok);
        assert_eq!(rot_dto["token_source"], json!("generated"));

        // M-P0-3 HeaderMismatch -> 400 + JSON-RPC -32020
        let mismatch_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {new_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", "2026-07-28")
                    .header("mcp-method", "tools/list")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 99,
                            "method": "server/discover",
                            "params": { "_meta": { META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION } }
                        })
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(mismatch_resp.status(), StatusCode::BAD_REQUEST);
        let err_bytes = axum::body::to_bytes(mismatch_resp.into_body(), 1024 * 1024).await?;
        let err_json: Value = serde_json::from_slice(&err_bytes)?;
        assert_eq!(err_json["error"]["code"], json!(-32020));
        assert_eq!(err_json["error"]["data"]["type"], json!("HeaderMismatch"));

        // M-P0-3 SSE stream includes X-Accel-Buffering: no
        let sse_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {new_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", "2026-07-28")
                    .header("mcp-method", "subscriptions/listen")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 100,
                            "method": "subscriptions/listen",
                            "params": {
                                "_meta": { META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION },
                                "notifications": { "toolsListChanged": true }
                            }
                        })
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(sse_resp.status(), StatusCode::OK);
        assert_eq!(
            sse_resp
                .headers()
                .get("x-accel-buffering")
                .and_then(|v| v.to_str().ok()),
            Some("no")
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
