//! Integration tests for Wave CM-3 Server deliverables (`M3-3`, `ADR-020`):
//! - Default-disabled `/mcp` -> `404`
//! - `.prompt2aws/server-runtime.json` atomic persistence + compare-before-delete ownership (zero tokens)
//! - Strict `WebUser` (`session_token`) vs `McpAgent` (`mcp_http_token`) isolation
//! - `POST /mcp` (`2026-07-28`) `server/discover`, tool calls, Zero Self-Approval, `202` notifications
//! - `Host`, `Origin`, `Sec-Fetch-Site`, `405`, `413`, `415`, `406`, and header/body mismatch guards
//! - Request-scoped SSE `subscriptions/listen` first-message ACK + `CancelOnDrop` disconnect cleanup

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::AppContainer;
use p2a_ports::FixedClock;
use p2a_security::OsEntropySource;
use prompt2aws_server::runtime_descriptor::{build_runtime_descriptor, generate_instance_id};
use prompt2aws_server::{
    build_router, generate_mcp_http_token_with, generate_session_token_with, ServerState,
};
use serde_json::Value;
use tower::ServiceExt as _;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_cm3_srv_{label}_{}_{}",
        std::process::id(),
        nanos
    ))
}

fn now_secs() -> u64 {
    1_750_000_000
}

#[tokio::test]
async fn disabled_mcp_returns_404_and_web_routes_reject_mcp_tokens() -> TestResult {
    let dir = unique_temp_dir("disabled_isolation");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let web_tok = generate_session_token_with(&OsEntropySource)?;
    let mcp_tok = generate_mcp_http_token_with(&OsEntropySource)?;
    let state = ServerState::with_clock(
        container.services(),
        web_tok.clone(),
        None,
        Arc::new(FixedClock::new(0, now_secs())),
    );
    state.mcp_bridge.set_mcp_http_token(mcp_tok.clone());
    let app = build_router(Arc::clone(&state));

    for method in ["POST", "GET", "DELETE"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    // Web `/api/v1/*` rejects `mcp_http_token` in X-P2A-Token, X-P2A-Mcp-Token, or Authorization: Bearer.
    let api_as_x_p2a = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &mcp_tok)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(api_as_x_p2a.status(), StatusCode::UNAUTHORIZED);

    let api_with_bearer = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &web_tok)
                .header("authorization", format!("Bearer {mcp_tok}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(api_with_bearer.status(), StatusCode::UNAUTHORIZED);

    let api_with_mcp_hdr = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-mcp-token", &mcp_tok)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(api_with_mcp_hdr.status(), StatusCode::UNAUTHORIZED);

    // Web root `/` rejects `mcp_http_token` and never injects it into HTML bootstrap.
    for (hdr, val) in [
        ("x-p2a-mcp-token", mcp_tok.clone()),
        ("authorization", format!("Bearer {mcp_tok}")),
        ("x-p2a-token", mcp_tok.clone()),
    ] {
        let root_rej = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("host", "127.0.0.1:47831")
                    .header(hdr, val)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(root_rej.status(), StatusCode::UNAUTHORIZED);
    }

    let root_ok = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(root_ok.status(), StatusCode::OK);
    let html =
        String::from_utf8_lossy(&axum::body::to_bytes(root_ok.into_body(), 256 * 1024).await?)
            .to_string();
    assert!(html.contains(&web_tok));
    assert!(!html.contains(&mcp_tok));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn runtime_descriptor_atomic_write_and_compare_before_delete_without_tokens() -> TestResult {
    let dir = unique_temp_dir("descriptor");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let bound = listener.local_addr()?;
    drop(listener);

    // Reject non-loopback descriptor construction.
    let bad_addr: SocketAddr = "0.0.0.0:47831".parse()?;
    assert!(build_runtime_descriptor(
        container.workspace_root(),
        bad_addr,
        true,
        "srv_bad",
        now_secs(),
    )
    .is_err());

    let services = container.services();
    let handoff = services.proposal_workflow().handoff();
    let inst1 = generate_instance_id(std::process::id(), &services.auth_model())?;
    let desc1 =
        build_runtime_descriptor(container.workspace_root(), bound, true, &inst1, now_secs())?;
    handoff.write_descriptor(&desc1)?;
    let written_path = container
        .workspace_root()
        .join(".prompt2aws")
        .join("server-runtime.json");
    assert!(written_path.is_file());

    let raw_json = std::fs::read_to_string(&written_path)?;
    assert!(!raw_json.to_ascii_lowercase().contains("token"));
    assert!(!raw_json.contains("session_token"));
    assert!(!raw_json.contains("mcp_http_token"));
    let parsed_val: Value = serde_json::from_str(&raw_json)?;
    assert_eq!(parsed_val["schema_version"], 1);
    assert_eq!(parsed_val["port"], bound.port());
    assert_eq!(parsed_val["mcp_http_enabled"], true);
    assert_eq!(parsed_val["instance_id"], inst1);
    assert_eq!(
        parsed_val["web_url"],
        format!("http://127.0.0.1:{}", bound.port())
    );

    let read_back = handoff
        .read_verified_descriptor()?
        .ok_or("expected runtime descriptor on disk")?;
    assert_eq!(read_back, desc1);

    // Simulate a newer restarting server overwriting `.prompt2aws/server-runtime.json`.
    let inst2 = generate_instance_id(std::process::id(), &services.auth_model())?;
    let desc2 = build_runtime_descriptor(
        container.workspace_root(),
        bound,
        false,
        &inst2,
        now_secs() + 1,
    )?;
    handoff.write_descriptor(&desc2)?;

    // Older server instance MUST NOT delete newer instance's descriptor.
    assert!(!handoff.remove_descriptor_if_owner(&desc1)?);
    let still_present = handoff
        .read_verified_descriptor()?
        .ok_or("newer descriptor should remain")?;
    assert_eq!(still_present.instance_id, inst2);

    // Matching owner deletes cleanly.
    assert!(handoff.remove_descriptor_if_owner(&desc2)?);
    assert!(handoff.read_verified_descriptor()?.is_none());

    // Non-regular descriptor path (directory) is rejected safely and never deleted.
    let bad_dir_path = container
        .workspace_root()
        .join(".prompt2aws")
        .join("server-runtime.json");
    std::fs::create_dir_all(&bad_dir_path)?;
    assert!(handoff.read_verified_descriptor().is_err());
    assert!(handoff.remove_descriptor_if_owner(&desc2).is_err());
    assert!(bad_dir_path.is_dir());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(feature = "mcp-http")]
mod mcp_http_enabled_tests {
    use super::*;
    use std::time::Duration;

    use p2a_application::LoopbackRuntimeDescriptor;
    use prompt2aws_mcp::{
        ExportWriteFn, McpHttpBridge, McpHttpConfig, MAX_MCP_HTTP_BODY_BYTES,
        MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE, MCP_MODERN_PROTOCOL_VERSION,
        META_PROTOCOL_VERSION_KEY,
    };
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    fn make_bridge(
        container: &AppContainer,
        enable_mcp_apps: bool,
        desc: Option<LoopbackRuntimeDescriptor>,
    ) -> Result<Arc<McpHttpBridge>, Box<dyn std::error::Error>> {
        let writer: ExportWriteFn = container.workspace_bytes_writer();
        let mut cfg = McpHttpConfig::new(container.workspace_root());
        cfg.enable_mcp_apps = enable_mcp_apps;
        cfg.runtime_descriptor = desc;
        Ok(Arc::new(McpHttpBridge::new(
            container.services(),
            writer,
            cfg,
        )?))
    }

    fn modern_rpc(id: i64, method: &str, mut params: Value) -> Value {
        if let Some(obj) = params.as_object_mut() {
            let mut meta = obj
                .remove("_meta")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            meta.insert(
                META_PROTOCOL_VERSION_KEY.to_string(),
                json!(MCP_MODERN_PROTOCOL_VERSION),
            );
            obj.insert("_meta".to_string(), Value::Object(meta));
        }
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    async fn read_json_resp(
        resp: axum::response::Response,
    ) -> Result<Value, Box<dyn std::error::Error>> {
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    #[tokio::test]
    async fn mcp_http_discover_tools_zero_self_approval_and_mcp_apps_gate() -> TestResult {
        let dir = unique_temp_dir("discover_tools");
        let _ = std::fs::remove_dir_all(&dir);
        let container = AppContainer::in_memory_with_workspace(&dir)?;
        let web_tok = generate_session_token_with(&OsEntropySource)?;
        let mcp_tok = generate_mcp_http_token_with(&OsEntropySource)?;

        // Even when compiled with `mcp-http`, un-enabled ServerState returns 404 for `/mcp`.
        let disabled_state = ServerState::with_clock(
            container.services(),
            web_tok.clone(),
            None,
            Arc::new(FixedClock::new(0, now_secs())),
        );
        let disabled_app = build_router(disabled_state);
        let not_mounted = disabled_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(not_mounted.status(), StatusCode::NOT_FOUND);

        // Enabled server with runtime descriptor & MCP Apps enabled.
        let services = container.services();
        let inst = generate_instance_id(std::process::id(), &services.auth_model())?;
        let bound: SocketAddr = "127.0.0.1:49123".parse()?;
        let desc =
            build_runtime_descriptor(container.workspace_root(), bound, true, &inst, now_secs())?;
        let bridge = make_bridge(&container, true, Some(desc))?;
        let state = ServerState::with_clock(
            container.services(),
            web_tok.clone(),
            None,
            Arc::new(FixedClock::new(0, now_secs())),
        );
        state
            .mcp_bridge
            .enable_mcp_http(Arc::clone(&bridge), mcp_tok.clone());
        // Push session_token near expiry to verify `/mcp` NEVER emits `X-P2A-Session-Rotated`.
        state.session_auth.rotate_session_token_at(
            web_tok.clone(),
            120,
            now_secs().saturating_sub(60),
        );
        let app = build_router(Arc::clone(&state));

        // 1. `server/discover` without extension -> no `extensions.io.modelcontextprotocol/ui`.
        let disc_plain = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "server/discover")
                    .body(Body::from(
                        modern_rpc(
                            1,
                            "server/discover",
                            json!({
                                "_meta": {
                                    "io.modelcontextprotocol/clientInfo": { "name": "cm3-client" }
                                }
                            }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(disc_plain.status(), StatusCode::OK);
        assert!(disc_plain.headers().get("x-p2a-session-rotated").is_none());
        assert!(disc_plain
            .headers()
            .get("access-control-allow-origin")
            .is_none());
        let disc_json = read_json_resp(disc_plain).await?;
        assert!(disc_json["result"]["supportedVersions"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| v == MCP_MODERN_PROTOCOL_VERSION)));
        assert!(disc_json["result"]["capabilities"]
            .get("extensions")
            .is_none());

        // 2. `server/discover` WITH extension -> double-gated MCP Apps active.
        let disc_ui = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("x-p2a-mcp-token", &mcp_tok)
                    .header("x-p2a-mcp-client", "cursor-ui")
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "server/discover")
                    .body(Body::from(
                        modern_rpc(
                            2,
                            "server/discover",
                            json!({
                                "_meta": {
                                    "io.modelcontextprotocol/clientCapabilities": {
                                        "extensions": {
                                            MCP_APPS_EXTENSION_ID: { "mimeTypes": [MCP_APP_MIME_TYPE] }
                                        }
                                    }
                                }
                            }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(disc_ui.status(), StatusCode::OK);
        let disc_ui_json = read_json_resp(disc_ui).await?;
        assert!(disc_ui_json["result"]["capabilities"]["extensions"]
            .get(MCP_APPS_EXTENSION_ID)
            .is_some());

        // 3. Tool calls: create document, propose delete (review_handoff), commit blocked (`APPROVAL_REQUIRED`).
        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "tools/call")
                    .header("mcp-name", "p2a_create_document")
                    .header("x-p2a-mcp-client", "antigravity-http")
                    .body(Body::from(
                        modern_rpc(
                            3,
                            "tools/call",
                            json!({
                                "name": "p2a_create_document",
                                "arguments": { "document_id": "http-doc-1", "title": "HTTP Architecture" }
                            }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(create_resp.status(), StatusCode::OK);
        assert!(create_resp.headers().get("x-p2a-session-rotated").is_none());
        let create_json = read_json_resp(create_resp).await?;
        assert_eq!(create_json["result"]["isError"], false);
        let doc_rev = create_json["result"]["structuredContent"]["document"]["document_revision"]
            .as_u64()
            .ok_or_else(|| format!("expected document_revision in {create_json}"))?;

        // Verify audit trail attributes the mutation to `mcp-agent:antigravity-http`, never `web-user`.
        let audit_events = state
            .app
            .workspace_policy()
            .list_audit_events(Some("http-doc-1"), 10)?;
        assert!(audit_events
            .iter()
            .any(|e| e.actor == "mcp-agent:antigravity-http"));
        assert!(!audit_events.iter().any(|e| e.actor == "web-user"));

        let page_prop = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("x-p2a-mcp-token", &mcp_tok)
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "tools/call")
                    .header("mcp-name", "p2a_propose_page_change")
                    .body(Body::from(
                        modern_rpc(
                            4,
                            "tools/call",
                            json!({
                                "name": "p2a_propose_page_change",
                                "arguments": {
                                    "document_id": "http-doc-1",
                                    "action": "add",
                                    "page_name": "Data Tier",
                                    "expected_document_revision": doc_rev
                                }
                            }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(page_prop.status(), StatusCode::OK);
        let prop_json = read_json_resp(page_prop).await?;
        let sc = &prop_json["result"]["structuredContent"];
        let pid = sc["proposal_id"]
            .as_str()
            .ok_or_else(|| format!("expected proposal_id, got {prop_json}"))?
            .to_string();
        let handoff_url = sc["review_handoff"]["web_canvas_url"]
            .as_str()
            .ok_or("expected web_canvas_url")?;
        assert!(handoff_url.starts_with("http://127.0.0.1:49123/#doc=http-doc-1&proposal="));
        assert!(!handoff_url.contains(&web_tok));
        assert!(!handoff_url.contains(&mcp_tok));

        // Attempt self-commit over `/mcp` MUST fail with `APPROVAL_REQUIRED`.
        let self_commit = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "tools/call")
                    .header("mcp-name", "p2a_commit_proposal")
                    .body(Body::from(
                        modern_rpc(
                            5,
                            "tools/call",
                            json!({
                                "name": "p2a_commit_proposal",
                                "arguments": {
                                    "document_id": "http-doc-1",
                                    "proposal_id": pid,
                                    "expected_document_revision": doc_rev
                                }
                            }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(self_commit.status(), StatusCode::OK);
        let commit_json = read_json_resp(self_commit).await?;
        assert_eq!(
            commit_json["result"]["isError"], true,
            "unexpected commit_json: {commit_json}"
        );
        assert_eq!(
            commit_json["result"]["structuredContent"]["error"]["code"],
            "APP_APPROVAL_REJECTED"
        );
        assert!(
            commit_json["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("self-approval is forbidden"),
            "unexpected commit error text: {commit_json}"
        );

        // 4. Notification returns `202 Accepted` with empty body.
        let notif = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:49123")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/cancelled",
                            "params": { "requestId": 999 }
                        })
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(notif.status(), StatusCode::ACCEPTED);
        assert!(notif.headers().get("x-p2a-session-rotated").is_none());

        bridge.shutdown_and_await().await;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[tokio::test]
    async fn mcp_http_rejects_session_token_bad_host_origin_405_413_415_406_and_mismatches(
    ) -> TestResult {
        let dir = unique_temp_dir("guards");
        let _ = std::fs::remove_dir_all(&dir);
        let container = AppContainer::in_memory_with_workspace(&dir)?;
        let web_tok = generate_session_token_with(&OsEntropySource)?;
        let mcp_tok = generate_mcp_http_token_with(&OsEntropySource)?;
        let bridge = make_bridge(&container, false, None)?;
        let state = ServerState::with_clock(
            container.services(),
            web_tok.clone(),
            None,
            Arc::new(FixedClock::new(0, now_secs())),
        );
        state
            .mcp_bridge
            .enable_mcp_http(Arc::clone(&bridge), mcp_tok.clone());
        let app = build_router(Arc::clone(&state));

        let discover_body = modern_rpc(1, "server/discover", json!({})).to_string();

        // Cross-scope token rejections -> 401.
        for (hdr, val) in [
            ("x-p2a-token", web_tok.clone()),
            ("authorization", format!("Bearer {web_tok}")),
            ("x-p2a-mcp-token", web_tok.clone()),
        ] {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header("host", "127.0.0.1:47831")
                        .header(hdr, val)
                        .header("content-type", "application/json")
                        .body(Body::from(discover_body.clone()))?,
                )
                .await?;
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }

        // Token in query string -> 401.
        let query_tok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/mcp?token={mcp_tok}"))
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(query_tok.status(), StatusCode::UNAUTHORIZED);

        // Non-loopback Host -> 403.
        let bad_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "evil.example.com")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

        // Non-loopback / null / wildcard Origin -> 403 and zero `*` CORS.
        for bad_origin in ["https://evil.com", "null", "*"] {
            let bad_orig = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header("host", "127.0.0.1:47831")
                        .header("origin", bad_origin)
                        .header("authorization", format!("Bearer {mcp_tok}"))
                        .header("content-type", "application/json")
                        .body(Body::from(discover_body.clone()))?,
                )
                .await?;
            assert_eq!(bad_orig.status(), StatusCode::FORBIDDEN);
            assert!(bad_orig
                .headers()
                .get("access-control-allow-origin")
                .is_none());
        }

        // `Sec-Fetch-Site: cross-site` -> 403.
        let cross_site = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("sec-fetch-site", "cross-site")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(cross_site.status(), StatusCode::FORBIDDEN);

        // Non-POST methods (`GET`, `DELETE`) -> 405 Method Not Allowed.
        for method in ["GET", "DELETE"] {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/mcp")
                        .header("host", "127.0.0.1:47831")
                        .header("authorization", format!("Bearer {mcp_tok}"))
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
        }

        // Unsupported Content-Type -> 415.
        let bad_ct = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "text/plain")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

        // Unsupported Accept -> 406.
        let bad_acc = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/xml")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(bad_acc.status(), StatusCode::NOT_ACCEPTABLE);

        // Body > MAX_MCP_HTTP_BODY_BYTES -> 413 Payload Too Large.
        let oversized = vec![b' '; MAX_MCP_HTTP_BODY_BYTES + 1];
        let too_big = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(oversized))?,
            )
            .await?;
        assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // `Mcp-Method` mismatch against JSON-RPC body -> 400.
        let mismatch = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "tools/list")
                    .body(Body::from(
                        modern_rpc(
                            2,
                            "tools/call",
                            json!({ "name": "p2a_list_documents", "arguments": {} }),
                        )
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(mismatch.status(), StatusCode::BAD_REQUEST);

        // Independent `mcp_http_token` rotation + 300s grace window + hard expiry.
        let mcp_tok2 = generate_mcp_http_token_with(&OsEntropySource)?;
        let now = now_secs();
        state
            .mcp_bridge
            .rotate_mcp_http_token_at(mcp_tok2.clone(), 3600, now);
        let grace_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "server/discover")
                    .body(Body::from(discover_body.clone()))?,
            )
            .await?;
        assert_eq!(grace_ok.status(), StatusCode::OK);
        assert!(grace_ok.headers().get("x-p2a-session-rotated").is_none());

        state.mcp_bridge.expire_mcp_http_token_now();
        let expired = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {mcp_tok2}"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                    .header("mcp-method", "server/discover")
                    .body(Body::from(discover_body))?,
            )
            .await?;
        assert_eq!(expired.status(), StatusCode::UNAUTHORIZED);

        bridge.shutdown_and_await().await;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[tokio::test]
    async fn mcp_http_sse_subscriptions_ack_first_disconnect_cancels_and_shutdown_cleans_up(
    ) -> TestResult {
        let dir = unique_temp_dir("sse_cancel");
        let _ = std::fs::remove_dir_all(&dir);
        let container = AppContainer::in_memory_with_workspace(&dir)?;
        let web_tok = generate_session_token_with(&OsEntropySource)?;
        let mcp_tok = generate_mcp_http_token_with(&OsEntropySource)?;
        let bridge = make_bridge(&container, false, None)?;
        let state = ServerState::with_clock(
            container.services(),
            web_tok,
            None,
            Arc::new(FixedClock::new(0, now_secs())),
        );
        state
            .mcp_bridge
            .enable_mcp_http(Arc::clone(&bridge), mcp_tok.clone());
        let app = build_router(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let bound = listener.local_addr()?;
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        let payload = modern_rpc(
            7,
            "subscriptions/listen",
            json!({
                "notifications": {
                    "resourcesListChanged": true,
                    "resourceSubscriptions": ["p2a://documents"]
                }
            }),
        )
        .to_string();

        let stream = tokio::net::TcpStream::connect(bound).await?;
        let (read_half, mut write_half) = stream.into_split();
        let raw_req = format!(
            "POST /mcp HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Origin: http://127.0.0.1:{}\r\n\
             Authorization: Bearer {mcp_tok}\r\n\
             Content-Type: application/json\r\n\
             Accept: text/event-stream\r\n\
             MCP-Protocol-Version: {MCP_MODERN_PROTOCOL_VERSION}\r\n\
             Mcp-Method: subscriptions/listen\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n\
             {payload}",
            bound.port(),
            bound.port(),
            payload.len()
        );
        write_half.write_all(raw_req.as_bytes()).await?;
        write_half.flush().await?;

        let mut reader = BufReader::new(read_half);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).await?;
        assert!(
            status_line.starts_with("HTTP/1.1 200"),
            "unexpected status line: {status_line}"
        );

        let mut saw_sse_ct = false;
        let mut saw_no_store = false;
        let mut saw_rotated = false;
        loop {
            let mut hdr_line = String::new();
            reader.read_line(&mut hdr_line).await?;
            let trimmed = hdr_line.trim();
            if trimmed.is_empty() {
                break;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("content-type:") && lower.contains("text/event-stream") {
                saw_sse_ct = true;
            }
            if lower.starts_with("cache-control:") && lower.contains("no-store") {
                saw_no_store = true;
            }
            if lower.starts_with("x-p2a-session-rotated:") {
                saw_rotated = true;
            }
        }
        assert!(saw_sse_ct, "expected Content-Type: text/event-stream");
        assert!(saw_no_store, "expected Cache-Control: no-store");
        assert!(
            !saw_rotated,
            "must never emit X-P2A-Session-Rotated on /mcp"
        );

        // Read first SSE `data:` frame (must be `notifications/subscriptions/acknowledged`).
        let mut ack_data = None;
        for _ in 0..12 {
            let mut line = String::new();
            let n =
                tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line)).await??;
            if n == 0 {
                break;
            }
            if let Some(rest) = line.trim().strip_prefix("data:") {
                ack_data = Some(rest.trim().to_string());
                break;
            }
        }
        let ack_raw = ack_data.ok_or("expected first SSE ACK event")?;
        let ack_json: Value = serde_json::from_str(&ack_raw)?;
        assert_eq!(
            ack_json["method"],
            "notifications/subscriptions/acknowledged"
        );
        assert_eq!(
            ack_json["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
            json!(7)
        );
        assert_eq!(bridge.subscriptions().active_subscriber_count(), 1);
        assert!(bridge.subscriptions().is_watcher_running());

        // Drop client TCP connection -> `CancelOnDrop` must cancel SSE subscription.
        drop(reader);
        drop(write_half);
        tokio::time::timeout(
            Duration::from_secs(2),
            bridge.subscriptions().wait_until_no_subscribers(),
        )
        .await
        .ok();
        assert!(
            bridge.subscriptions().active_subscriber_count() == 0,
            "client TCP disconnect must trigger CancelOnDrop and unregister SSE subscription"
        );

        let _ = shutdown_tx.send(());
        let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
        bridge.shutdown_and_await().await;
        assert!(!bridge.subscriptions().is_watcher_running());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
