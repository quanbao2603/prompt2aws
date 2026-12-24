//! Server integration tests for Drift v2 endpoints:
//! - `GET /api/v1/workspace/iac-files/content`
//! - `POST /api/v1/documents/{id}/drift/compare-path` (`source_content` + `diagram_to_iac_target_files`)
//! - `POST /api/v1/documents/{id}/drift/compare-cloud` (read-only Mock/MiniStack/AWS + `iac_to_diagram` lock)

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_schema::parse_yaml;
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
        "p2a_drift_v2_{label}_{}_{}",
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
    let parsed: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, parsed))
}

#[tokio::test]
async fn drift_v2_workspace_content_and_compare_path_return_synced_source_and_target_files(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("ws_content");
    let (state, app, token) = setup_server(&dir)?;

    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "dv2_ws_doc".to_string();
    state.app.document_commands().save_document(
        None,
        &doc,
        &p2a_ports::ApprovalActor::WebUser,
        "seed",
        None,
        1_700_000_000,
    )?;

    let tf_dir = dir.join("infra");
    std::fs::create_dir_all(&tf_dir)?;
    std::fs::write(
        tf_dir.join("main.tf"),
        "resource \"aws_s3_bucket\" \"extra\" {\n  bucket = \"extra-bucket\"\n}\n",
    )?;

    // 1. Read-only workspace file content endpoint
    let (st_read, body_read) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/workspace/iac-files/content?rel_path=infra/main.tf",
        None,
    )
    .await?;
    assert_eq!(st_read, StatusCode::OK, "body={body_read}");
    assert_eq!(body_read["rel_path"], "infra/main.tf");
    assert_eq!(body_read["source_kind"], "terraform");
    assert!(body_read["content"]
        .as_str()
        .is_some_and(|c| c.contains("aws_s3_bucket")));

    // 2. Path traversal must be rejected
    let (st_bad, _) = send_json(
        &app,
        "GET",
        &token,
        "/api/v1/workspace/iac-files/content?rel_path=../outside.tf",
        None,
    )
    .await?;
    assert!(
        st_bad == StatusCode::BAD_REQUEST || st_bad == StatusCode::FORBIDDEN,
        "expected traversal rejection, got {st_bad}"
    );

    // 3. compare-path returns source_content + diagram_to_iac_target_files
    let (st_cmp, cmp) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/dv2_ws_doc/drift/compare-path",
        Some(json!({
            "rel_path": "infra/main.tf",
            "source_kind": "terraform",
            "policy": "manual_approval_merge"
        })),
    )
    .await?;
    assert_eq!(st_cmp, StatusCode::OK, "cmp={cmp}");
    assert!(cmp["source_content"]
        .as_str()
        .is_some_and(|c| c.contains("extra-bucket")));
    let target_files = cmp["diagram_to_iac_target_files"]
        .as_array()
        .ok_or("missing diagram_to_iac_target_files")?;
    assert!(!target_files.is_empty());
    assert!(target_files
        .iter()
        .any(|p| p.as_str().is_some_and(|s| s.starts_with("infra/"))));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn drift_v2_compare_cloud_mock_locks_to_iac_to_diagram_and_blocks_diagram_to_iac(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("compare_cloud");
    let (state, app, token) = setup_server(&dir)?;

    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "dv2_cloud_doc".to_string();
    state.app.document_commands().save_document(
        None,
        &doc,
        &p2a_ports::ApprovalActor::WebUser,
        "seed",
        None,
        1_700_000_000,
    )?;

    let (st_cloud, cloud) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/dv2_cloud_doc/drift/compare-cloud",
        Some(json!({
            "target": "mock",
            "region": "us-east-1",
            "policy": "cloud_account_first"
        })),
    )
    .await?;
    assert_eq!(st_cloud, StatusCode::OK, "cloud={cloud}");
    assert_eq!(cloud["source_kind"], "ministack");
    assert!(cloud["requires_approval"] == true);
    assert!(cloud["diagram_to_iac_target_files"]
        .as_array()
        .is_some_and(|a| a.is_empty()));
    assert!(cloud["comparison"]["diagram_to_iac_proposal"]["requires_approval"] == false);

    let proposal_id = cloud["proposal_id"].as_str().ok_or("missing proposal_id")?;
    let base_fp = cloud["base_topology_fingerprint"]
        .as_str()
        .ok_or("missing base_topology_fingerprint")?;
    let approval_token = cloud["approval_token"].clone();
    let doc_rev = cloud["document_revision"]
        .as_u64()
        .ok_or("missing document_revision")?;

    // Diagram -> IaC on a live-cloud proposal MUST be rejected with APPROVAL_REJECTED.
    let (st_d2i, d2i_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/dv2_cloud_doc/drift/sync-apply",
        Some(json!({
            "direction": "diagram_to_iac",
            "proposal_id": proposal_id,
            "expected_document_revision": doc_rev,
            "base_topology_fingerprint": base_fp,
            "approval_token": approval_token,
            "target_rel_path": "main.tf"
        })),
    )
    .await?;
    assert!(
        st_d2i == StatusCode::PRECONDITION_REQUIRED
            || st_d2i == StatusCode::FORBIDDEN
            || st_d2i == StatusCode::BAD_REQUEST,
        "expected rejection for diagram_to_iac on cloud proposal, got {st_d2i}: {d2i_body}"
    );
    assert_eq!(d2i_body["code"], "APP_APPROVAL_REQUIRED");

    // IacToDiagram on the same untouched proposal succeeds (token not consumed by rejected d2i).
    let (st_i2d, i2d_body) = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/dv2_cloud_doc/drift/sync-apply",
        Some(json!({
            "direction": "iac_to_diagram",
            "proposal_id": proposal_id,
            "expected_document_revision": doc_rev,
            "base_topology_fingerprint": base_fp,
            "approval_token": approval_token
        })),
    )
    .await?;
    assert_eq!(st_i2d, StatusCode::OK, "i2d_body={i2d_body}");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
