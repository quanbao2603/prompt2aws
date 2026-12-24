//! Integration tests for Simulation Workbench v2 route (`POST /api/v1/documents/{id}/workbench/simulate`
//! with `target_rps`, `burst_multiplier`, `include_control_flow`, `routing_mode`, and `node_overrides`).

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_simv2_{label}_{}_{}",
        std::process::id(),
        nanos
    ))
}

fn setup_server(
    dir: &std::path::Path,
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
        outbound_net_policy_override: None,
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
    let parsed: Value = serde_json::from_slice(&bytes)?;
    Ok((status, parsed))
}

#[tokio::test]
async fn simulate_route_forwards_v2_config_and_returns_node_stats_without_mutating_doc(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("sim_v2");
    let (_state, app, token) = setup_server(&dir)?;
    let doc_id = "doc_sim_v2";
    let mut parsed: Value = serde_json::to_value(p2a_schema::parse_yaml(GOLDEN_AWS)?)?;
    parsed["meta"]["id"] = json!(doc_id);
    parsed["document_revision"] = json!(0);
    let (status, _) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": null,
            "approve_destructive": false,
            "summary": "init",
            "document": parsed
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{doc_id}/workbench/simulate"),
        Some(json!({
            "page_id": "page_main",
            "seed": 42,
            "initial_requests": 40,
            "max_events": 5000,
            "target_rps": 500.0,
            "burst_multiplier": 2.0,
            "include_control_flow": true,
            "routing_mode": "single_path",
            "node_overrides": {
                "lambda_settings": {
                    "enabled": true,
                    "latency_ms": 150.0,
                    "failure_rate_pct": 20.0
                }
            }
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let sim = &body["simulation"];
    let metrics = &sim["metrics"];
    assert_eq!(metrics["initial_requests"], json!(40));
    assert_eq!(metrics["routing_mode"], json!("single_path"));
    assert_eq!(metrics["effective_rps"].as_f64(), Some(500.0));
    assert_eq!(metrics["burst_multiplier"].as_f64(), Some(2.0));
    assert!(metrics["control_edges_skipped"].as_u64().is_some());
    assert!(metrics["node_stats"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert_eq!(
        metrics["resolved_node_profiles"]["lambda_settings"]["latency_ms"].as_f64(),
        Some(150.0)
    );
    assert_eq!(
        metrics["resolved_node_profiles"]["lambda_settings"]["failure_rate_pct"].as_f64(),
        Some(20.0)
    );
    assert!(metrics["fan_out_factor"].as_f64().is_some());
    assert!(metrics["unique_requests_completed"].as_u64().is_some());
    assert!(metrics["bottleneck_node_ids"].as_array().is_some());

    // Invalid routing_mode returns 400.
    let (bad_status, _) = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{doc_id}/workbench/simulate"),
        Some(json!({ "routing_mode": "bogus" })),
    )
    .await?;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // Stored document remains untouched at revision 0.
    let (status, doc_body) = send_json(
        &app,
        "GET",
        &token,
        &format!("/api/v1/documents/{doc_id}"),
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(doc_body["document"]["document_revision"], json!(0));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
