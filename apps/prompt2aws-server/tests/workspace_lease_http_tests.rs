//! HTTP & cross-entrypoint `WorkspaceLeasePort` contention tests (`R17-A5`, `ADR-017`).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::port_error_codes;
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

#[tokio::test]
async fn server_returns_409_conflict_lock_busy_when_workspace_lease_is_held(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_r17a5_srv_lease_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: dir.clone(),
            db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
            catalog_dir: None,
            ..P2aConfig::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };
    let container = AppContainer::build(cfg)?;
    let services = container.services();
    let token = generate_session_token_with(&OsEntropySource)?;
    let app = build_router(ServerState::new(Arc::clone(&services), token.clone(), None));

    // Acquire lease as another writer (simulating CLI/MCP/concurrent request).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_003_000);
    let lease = services
        .document_commands()
        .acquire_workspace_write_lease("cli-user", now, 60)?;

    // Attempting a mutating HTTP POST while lease is held MUST fail immediately with 409 Conflict (`PORT_LOCK_BUSY`).
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/documents/from-sample")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "sample_id": "blank",
                "document_id": "srv_lease_blocked",
                "title": "Blocked"
            })
            .to_string(),
        ))?;
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await?;
    let body: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(status, StatusCode::CONFLICT, "body={body}");
    assert_eq!(body["code"], port_error_codes::LOCK_BUSY);
    assert_eq!(body["retryable"], true);

    // Releasing the lease allows the HTTP create to succeed cleanly.
    drop(lease);
    let req_ok = Request::builder()
        .method("POST")
        .uri("/api/v1/documents/from-sample")
        .header("host", "127.0.0.1:47831")
        .header("origin", "http://127.0.0.1:47831")
        .header("x-p2a-token", &token)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "sample_id": "blank",
                "document_id": "srv_lease_ok",
                "title": "Allowed After Release"
            })
            .to_string(),
        ))?;
    let resp_ok = app.oneshot(req_ok).await?;
    assert_eq!(resp_ok.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
