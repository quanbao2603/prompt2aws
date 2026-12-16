//! Integration tests for M3B-WEB-P2 server deliverables (`W-P2-1`, `W-P2-3`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{header::ACCEPT, Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use p2a_schema::parse_yaml;
use p2a_security::{OsEntropySource, OutboundNetPolicy};
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tower::ServiceExt as _;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    std::env::temp_dir().join(format!("p2a_wp2_{label}_{}_{}", std::process::id(), nanos))
}

fn setup_server(
    dir: &std::path::Path,
    outbound_net_policy_override: Option<OutboundNetPolicy>,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        catalog_dir: None,
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
        outbound_net_policy_override,
        iac_cli_binary: None,
    })?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    state.app.set_workspace_root(dir.to_path_buf());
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
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", token);
    let req = match body {
        Some(val) => {
            builder = builder.header("content-type", "application/json");
            builder.body(Body::from(serde_json::to_vec(&val)?))?
        }
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await?;
    let parsed: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, parsed))
}

#[tokio::test]
async fn w_p2_1_waivers_crud_enforces_web_user_confirmation_lease_and_feeds_review(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("waivers");
    let (state, app, token) = setup_server(&dir, None)?;

    let (st_sample, _) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/from-sample",
        Some(json!({
            "sample_id": "ha_three_tier",
            "document_id": "wp2_waiver_doc"
        })),
    )
    .await?;
    assert_eq!(st_sample, StatusCode::OK);

    // 1. Without default_waivers_file configured -> configured=false & mutation rejected.
    let (st_unconf, unconf) =
        send_json(&app, "GET", &token, "/api/v1/workspace/waivers", None).await?;
    assert_eq!(st_unconf, StatusCode::OK);
    assert_eq!(unconf["configured"], false);

    let (st_unconf_post, unconf_post) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/workspace/waivers",
        Some(json!({
            "finding_id": "any",
            "reason": "temp",
            "owner": "secops",
            "expires_at_epoch_secs": 4_102_444_800u64,
            "confirmed": true
        })),
    )
    .await?;
    assert_eq!(st_unconf_post, StatusCode::BAD_REQUEST);
    assert_eq!(unconf_post["code"], "WAIVERS_NOT_CONFIGURED");

    // 2. Configure governance.default_waivers_file in .prompt2aws/mcp-policy.yaml.
    std::fs::create_dir_all(dir.join(".prompt2aws"))?;
    std::fs::write(
        dir.join(".prompt2aws").join("mcp-policy.yaml"),
        "schema_version: 1\ngovernance:\n  default_waivers_file: .prompt2aws/waivers.yaml\n",
    )?;

    let (st_rev0, rev0) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/wp2_waiver_doc/review",
        None,
    )
    .await?;
    assert_eq!(st_rev0, StatusCode::OK);
    let findings = rev0["bundle"]["review"]["findings"]
        .as_array()
        .ok_or("findings array missing")?;
    let target_finding_id = findings
        .iter()
        .find(|f| f["status"] == "open" || f["status"] == "unknown")
        .and_then(|f| f["finding_id"].as_str())
        .ok_or("no waivable finding found")?
        .to_string();

    // 3. Reject unconfirmed create and non-WebUser MCP token attempts.
    let (st_noconf, noconf) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/workspace/waivers",
        Some(json!({
            "finding_id": target_finding_id,
            "reason": "missing confirmation",
            "owner": "secops",
            "expires_at_epoch_secs": 4_102_444_800u64,
            "confirmed": false
        })),
    )
    .await?;
    assert_eq!(st_noconf, StatusCode::BAD_REQUEST);
    assert_eq!(noconf["code"], "CONFIRMATION_REQUIRED");

    let mcp_req = Request::builder()
        .method("POST")
        .uri("/api/v1/workspace/waivers")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-mcp-token", "00".repeat(32))
        .header("content-type", "application/json")
        .body(Body::from("{}"))?;
    assert_eq!(
        app.clone().oneshot(mcp_req).await?.status(),
        StatusCode::UNAUTHORIZED
    );

    // 4. Reject mutation while workspace write lease is held (409 PORT_CONFLICT).
    {
        let now_live = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_700_000_010);
        let _held = state
            .app
            .document_commands()
            .acquire_workspace_write_lease("other-writer", now_live, 60)?;
        let (st_busy, busy_body) = send_json(
            &app,
            "POST",
            &token,
            "/api/v1/workspace/waivers",
            Some(json!({
                "finding_id": target_finding_id,
                "reason": "blocked by lease",
                "owner": "secops",
                "expires_at_epoch_secs": 4_102_444_800u64,
                "confirmed": true
            })),
        )
        .await?;
        assert_eq!(st_busy, StatusCode::CONFLICT);
        assert_eq!(busy_body["code"], "PORT_LOCK_BUSY");
    }

    // 5. Confirmed create writes atomic YAML file, redacts secrets, audits, and waives finding in review.
    let (st_create, created) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/workspace/waivers",
        Some(json!({
            "waiver_id": "wvr_wp2_1",
            "finding_id": target_finding_id,
            "reason": "Accepted temporarily; secret AKIAIOSFODNN7EXAMPLE scrubbed",
            "owner": "platform-sec",
            "approved_by": "staff-architect",
            "source_revision": 1,
            "document_id": "wp2_waiver_doc",
            "expires_at_epoch_secs": 4_102_444_800u64,
            "confirmed": true
        })),
    )
    .await?;
    assert_eq!(st_create, StatusCode::OK);
    assert_eq!(created["waiver"]["waiver_id"], "wvr_wp2_1");
    let waivers_disk = std::fs::read_to_string(dir.join(".prompt2aws").join("waivers.yaml"))?;
    assert!(waivers_disk.contains("wvr_wp2_1"));
    assert!(!waivers_disk.contains("AKIAIOSFODNN7EXAMPLE"));

    let (st_rev1, rev1) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/wp2_waiver_doc/review",
        None,
    )
    .await?;
    assert_eq!(st_rev1, StatusCode::OK);
    assert_eq!(rev1["bundle"]["review"]["summary"]["waived_count"], 1);
    let waived_entry = rev1["bundle"]["review"]["findings"]
        .as_array()
        .and_then(|arr| arr.iter().find(|f| f["finding_id"] == target_finding_id))
        .ok_or("finding missing after waiver")?;
    assert_eq!(waived_entry["status"], "waived");
    assert_eq!(waived_entry["active_waiver_id"], "wvr_wp2_1");

    // 6. Update waiver and verify audit trail marks approved_by_is_signature = false.
    let (st_upd, updated) = send_json(
        &app,
        "PUT",
        &token,
        "/api/v1/workspace/waivers/wvr_wp2_1",
        Some(json!({
            "finding_id": target_finding_id,
            "reason": "Extended compensating control",
            "owner": "platform-sec",
            "approved_by": "principal-eng",
            "source_revision": 1,
            "document_id": "wp2_waiver_doc",
            "expires_at_epoch_secs": 4_133_980_800u64,
            "confirmed": true
        })),
    )
    .await?;
    assert_eq!(st_upd, StatusCode::OK);
    assert_eq!(updated["waiver"]["reason"], "Extended compensating control");

    let audits = state
        .app
        .workspace_policy()
        .list_audit_events(Some("wp2_waiver_doc"), 10)?;
    assert!(audits
        .iter()
        .any(|a| a.action == "waiver_create"
            && a.details_redacted["approved_by_is_signature"] == false));
    assert!(audits.iter().any(|a| a.action == "waiver_update"));

    // 7. Delete requires confirm=true, reverts finding back to open.
    let (st_del_no, _) = send_json(
        &app,
        "DELETE",
        &token,
        "/api/v1/workspace/waivers/wvr_wp2_1",
        None,
    )
    .await?;
    assert_eq!(st_del_no, StatusCode::BAD_REQUEST);

    let (st_del_ok, _) = send_json(
        &app,
        "DELETE",
        &token,
        "/api/v1/workspace/waivers/wvr_wp2_1?confirm=true&document_id=wp2_waiver_doc",
        None,
    )
    .await?;
    assert_eq!(st_del_ok, StatusCode::OK);

    let (st_rev2, rev2) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/documents/wp2_waiver_doc/review",
        None,
    )
    .await?;
    assert_eq!(st_rev2, StatusCode::OK);
    assert_eq!(rev2["bundle"]["review"]["summary"]["waived_count"], 0);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p2_3_ai_ask_streams_incremental_deltas_via_sse_and_hub(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("ask_stream");
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (state, app, token) = setup_server(
        &dir,
        Some(
            OutboundNetPolicy::for_openai_compatible()
                .with_allowed_loopback_ports(vec![addr.port()]),
        ),
    )?;

    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "wp2_ask_doc".to_string();
    state.app.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::WebUser,
        "seed",
        None,
        1_700_000_000,
    )?;

    let mock_server = tokio::spawn(async move {
        for _ in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut req_buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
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
                        if req_buf.len() >= he + content_len {
                            break;
                        }
                    }
                }
                let sse_body = concat!(
                    "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4o-mini\",\"choices\":[{\"delta\":{\"content\":\"## Overview\\n\"}}]}\n\n",
                    "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4o-mini\",\"choices\":[{\"delta\":{\"content\":\"1. Ingress via CloudFront\\n\"}}]}\n\n",
                    "data: [DONE]\n\n"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.flush().await;
                let _ = sock.shutdown().await;
            }
        }
    });

    let (st_save, save_json) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/session/models",
        Some(json!({
            "provider_preset": "OpenAI Compatible",
            "protocol": "openai_compatible",
            "model_id": "gpt-4o-mini",
            "api_key": "sk-wp2-stream-test-key-1234",
            "base_url": format!("http://{addr}/v1")
        })),
    )
    .await?;
    assert_eq!(st_save, StatusCode::OK, "save_json={save_json}");
    let profile_id = save_json["model"]["id"]
        .as_str()
        .ok_or("profile id missing")?
        .to_string();

    // 1. stream: true with JSON response emits incremental `ai_delta` events on `/api/v1/events` hub.
    let mut hub_rx = state.sse_hub.subscribe();
    let (st_ask, ask_json) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/wp2_ask_doc/ai/ask",
        Some(json!({
            "question": "List ingress services",
            "model_profile_id": profile_id,
            "request_id": "req-wp2-hub",
            "stream": true
        })),
    )
    .await?;
    assert_eq!(st_ask, StatusCode::OK, "ask_json={ask_json}");
    assert_eq!(
        ask_json["answer_markdown"],
        "## Overview\n1. Ingress via CloudFront"
    );

    let mut hub_deltas = Vec::new();
    let mut saw_done = false;
    while let Ok(raw) = hub_rx.try_recv() {
        let env: Value = serde_json::from_str(&raw)?;
        if env["event"] == "ai_delta" && env["data"]["request_id"] == "req-wp2-hub" {
            if let Some(d) = env["data"]["delta"].as_str() {
                if !d.is_empty() {
                    hub_deltas.push(d.to_string());
                }
            }
            if env["data"]["done"] == true {
                saw_done = true;
            }
        }
    }
    assert_eq!(
        hub_deltas,
        vec![
            "## Overview\n".to_string(),
            "1. Ingress via CloudFront\n".to_string()
        ]
    );
    assert!(saw_done);

    // 2. Accept: text/event-stream returns SSE response directly with X-Accel-Buffering: no.
    let sse_req = Request::builder()
        .method("POST")
        .uri("/api/v1/documents/wp2_ask_doc/ai/ask")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .header("content-type", "application/json")
        .header(ACCEPT, "text/event-stream")
        .body(Body::from(serde_json::to_vec(&json!({
            "question": "List ingress services",
            "model_profile_id": profile_id,
            "request_id": "req-wp2-direct-sse",
            "stream": true
        }))?))?;
    let sse_resp = app.clone().oneshot(sse_req).await?;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert_eq!(
        sse_resp
            .headers()
            .get("x-accel-buffering")
            .and_then(|v| v.to_str().ok()),
        Some("no")
    );
    let sse_text = String::from_utf8(
        axum::body::to_bytes(sse_resp.into_body(), 1024 * 1024)
            .await?
            .to_vec(),
    )?;
    assert!(sse_text.contains("event: ai_delta"));
    assert!(sse_text.contains("event: ai_ask_done"));
    assert!(sse_text.contains("Ingress via CloudFront"));

    let _ = mock_server.await;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn w_p2_3_drift_preview_diagram_returns_non_mutating_layout_and_diff(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("drift_preview");
    let (state, app, token) = setup_server(&dir, None)?;

    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "wp2_drift_doc".to_string();
    let (saved, _) = state.app.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::WebUser,
        "seed",
        None,
        1_700_000_000,
    )?;

    let (st_cmp, cmp) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/wp2_drift_doc/drift/compare",
        Some(json!({
            "source_kind": "terraform",
            "content": "resource \"aws_sqs_queue\" \"orders_dlq\" {\n  name = \"orders-dlq\"\n}\n",
            "policy": "manual_approval_merge"
        })),
    )
    .await?;
    assert_eq!(st_cmp, StatusCode::OK);
    let patch = cmp["comparison"]["source_to_diagram_proposal"]["topology_patch"].clone();

    let (st_prev, prev) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/wp2_drift_doc/drift/preview-diagram",
        Some(json!({ "topology_patch": patch })),
    )
    .await?;
    assert_eq!(st_prev, StatusCode::OK);
    assert!(!prev["page_layouts"]
        .as_array()
        .ok_or("missing page_layouts")?
        .is_empty());
    assert!(prev["proposed_document"]["pages"][0]["topology"]["nodes"].is_array());
    assert!(!prev["diff"]["added_nodes"]
        .as_array()
        .ok_or("missing diff.added_nodes")?
        .is_empty());

    // Live document revision must remain unchanged.
    let live = state
        .app
        .document_queries()
        .get_document("wp2_drift_doc")?
        .ok_or("doc missing")?;
    assert_eq!(live.document_revision, saved.document_revision);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
