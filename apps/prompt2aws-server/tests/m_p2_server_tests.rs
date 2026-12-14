//! Integration tests for `M3B-MCP-P2`: `--enable-mcp-http-legacy` opt-in routing & `runner.rs`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{log_redacted_stderr, AppContainer};
use prompt2aws_mcp::{
    McpHttpBridge, McpHttpConfig, MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION,
    META_PROTOCOL_VERSION_KEY,
};
use prompt2aws_server::cli_args::ServerArgs;
use prompt2aws_server::runtime_descriptor::read_runtime_descriptor_bounded;
use prompt2aws_server::{
    build_router, generate_mcp_http_token, generate_session_token, preflight_server_startup,
    run_server_with_shutdown, ServerRuntimeDeps, ServerState,
};
use serde_json::{json, Value};
use tower::ServiceExt as _;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    std::env::temp_dir().join(format!(
        "p2a_mp2_srv_{label}_{}_{}",
        std::process::id(),
        nanos
    ))
}

async fn read_json(resp: axum::response::Response) -> Result<Value, Box<dyn std::error::Error>> {
    let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[tokio::test]
async fn p2_1_http_legacy_route_opt_in_vs_modern_405() -> TestResult {
    let dir_modern = unique_temp_dir("modern_only");
    let _ = std::fs::remove_dir_all(&dir_modern);
    let container_mod = AppContainer::in_memory_with_workspace(&dir_modern)?;
    let ws_mod = container_mod.workspace_fs.clone();
    let writer_mod: prompt2aws_mcp::ExportWriteFn = Arc::new(move |rel, bytes| {
        ws_mod
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    let bridge_mod = Arc::new(McpHttpBridge::new(
        container_mod.services(),
        writer_mod,
        McpHttpConfig::new(&dir_modern),
    )?);
    let tok_mod = generate_mcp_http_token()?;
    let state_mod = ServerState::new(container_mod.services(), generate_session_token()?, None);
    state_mod.enable_mcp_http(bridge_mod, tok_mod.clone());
    let app_mod = build_router(state_mod);

    // Modern-only (`enable_mcp_http_legacy = false`): GET/DELETE /mcp return 405 Method Not Allowed.
    for method in ["GET", "DELETE"] {
        let resp = app_mod
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/mcp")
                    .header("host", "127.0.0.1:47831")
                    .header("authorization", format!("Bearer {tok_mod}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    // Legacy opted in (`enable_mcp_http_legacy = true`)
    let dir_leg = unique_temp_dir("legacy_opt_in");
    let _ = std::fs::remove_dir_all(&dir_leg);
    let container_leg = AppContainer::in_memory_with_workspace(&dir_leg)?;
    let ws_leg = container_leg.workspace_fs.clone();
    let writer_leg: prompt2aws_mcp::ExportWriteFn = Arc::new(move |rel, bytes| {
        ws_leg
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    let mut cfg_leg = McpHttpConfig::new(&dir_leg);
    cfg_leg.enable_mcp_http_legacy = true;
    let bridge_leg = Arc::new(McpHttpBridge::new(
        container_leg.services(),
        writer_leg,
        cfg_leg,
    )?);
    let tok_leg = generate_mcp_http_token()?;
    let state_leg = ServerState::new(container_leg.services(), generate_session_token()?, None);
    state_leg.enable_mcp_http(bridge_leg, tok_leg.clone());
    let app_leg = build_router(state_leg);

    // 1. Legacy initialize returns Mcp-Session-Id response header.
    let init_resp = app_leg
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "initialize",
                        "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18 }
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(init_resp.status(), StatusCode::OK);
    let sid = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .ok_or("expected Mcp-Session-Id header")?
        .to_string();

    // 2. notifications/initialized -> 202 Accepted
    let ack_resp = app_leg
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("content-type", "application/json")
                .header("mcp-session-id", &sid)
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                        .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(ack_resp.status(), StatusCode::ACCEPTED);

    // 3. Legacy tools/list with Mcp-Session-Id -> 200
    let list_resp = app_leg
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("content-type", "application/json")
                .header("mcp-protocol-version", MCP_INITIALIZE_2025_06_18)
                .header("mcp-session-id", &sid)
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })
                        .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json = read_json(list_resp).await?;
    assert!(!list_json["result"]["tools"]
        .as_array()
        .ok_or("tools")?
        .is_empty());

    // 4. Modern stateless 2026-07-28 POST on the same router emits NO Mcp-Session-Id header.
    let mod_resp = app_leg
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .header("mcp-protocol-version", MCP_MODERN_PROTOCOL_VERSION)
                .header("mcp-method", "tools/list")
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "method": "tools/list",
                        "params": { "_meta": { META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION } }
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(mod_resp.status(), StatusCode::OK);
    assert!(mod_resp.headers().get("mcp-session-id").is_none());

    // 5. DELETE /mcp terminates legacy session -> 204, subsequent POST -> 404.
    let del_resp = app_leg
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("mcp-session-id", &sid)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

    let post_after_del = app_leg
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "127.0.0.1:47831")
                .header("authorization", format!("Bearer {tok_leg}"))
                .header("content-type", "application/json")
                .header("mcp-protocol-version", MCP_INITIALIZE_2025_06_18)
                .header("mcp-session-id", &sid)
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {} })
                        .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(post_after_del.status(), StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir_modern);
    let _ = std::fs::remove_dir_all(&dir_leg);
    Ok(())
}

#[tokio::test]
async fn p2_runner_validates_legacy_flag_and_cleans_up_runtime_descriptor() -> TestResult {
    let dir = unique_temp_dir("runner");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let ws = container.workspace_fs.clone();

    let invalid_args = ServerArgs {
        host: "127.0.0.1".to_string(),
        port: 0,
        auto_port: false,
        workspace: None,
        db: None,
        catalog: None,
        web_dir: None,
        doc: None,
        print_url: false,
        enable_mcp_http: false,
        enable_mcp_http_legacy: true,
        enable_mcp_apps: false,
        mcp_http_token_env: None,
        mcp_http_token_file: None,
        mcp_profile: "full".to_string(),
        mcp_toolsets: "all".to_string(),
        mcp_read_only: false,
        mcp_max_active: None,
        mcp_deadline_secs: None,
    };
    assert!(preflight_server_startup(&invalid_args, log_redacted_stderr).is_err());

    let mut valid_args = invalid_args;
    valid_args.enable_mcp_http_legacy = false;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let deps = ServerRuntimeDeps {
        services: container.services(),
        workspace_root: dir.clone(),
        write_workspace_bytes: Arc::new(move |rel, bytes| {
            ws.write_bytes_atomic(rel, bytes).map_err(|e| e.to_string())
        }),
        log_stderr: log_redacted_stderr,
    };
    let task = tokio::spawn(run_server_with_shutdown(valid_args, deps, async move {
        let _ = rx.await;
    }));

    // Wait briefly for descriptor write, then shut down cleanly and verify cleanup.
    let mut saw_desc = false;
    for _ in 0..40 {
        if read_runtime_descriptor_bounded(&dir)?.is_some() {
            saw_desc = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        saw_desc,
        "runner should persist loopback runtime descriptor"
    );
    let _ = tx.send(());
    let exit_code = task.await?;
    assert_eq!(exit_code, std::process::ExitCode::SUCCESS);
    assert!(read_runtime_descriptor_bounded(&dir)?.is_none());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
