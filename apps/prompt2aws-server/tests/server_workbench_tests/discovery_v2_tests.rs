//! Integration tests for Discovery v2: multi-page merge (`merge_page_id`), custom title
//! (`document_title`), and loopback MiniStack health probe (`POST /api/v1/discovery/test-ministack`).

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt as _;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_discv2_{label}_{}_{}",
        std::process::id(),
        nanos
    ))
}

fn setup_server(
    dir: &std::path::Path,
    loopback_port: Option<u16>,
) -> Result<(Arc<ServerState>, axum::Router, String), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let cfg = P2aConfig {
        workspace_dir: dir.to_path_buf(),
        db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        catalog_dir: None,
        ..Default::default()
    };
    let policy_override = loopback_port.map(p2a_security::OutboundNetPolicy::for_loopback_test);
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
        outbound_net_policy_override: policy_override,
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
        .header("x-p2a-token", token)
        .header("host", "127.0.0.1:47831");
    let req = if let Some(payload) = body {
        builder = builder.header("content-type", "application/json");
        builder.body(Body::from(payload.to_string()))?
    } else {
        builder.body(Body::empty())?
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await?;
    let val: Value = serde_json::from_slice(&bytes)?;
    Ok((status, val))
}

#[tokio::test]
async fn discovery_v2_supports_multi_page_merge_new_page_and_custom_title(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("merge");
    let (_state, app, token) = setup_server(&dir, None)?;

    // Create a 2-page user document to merge into.
    let created = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/documents/from-sample",
        Some(json!({ "sample_id": "blank", "title": "Multi Page Base" })),
    )
    .await?;
    assert_eq!(created.0, StatusCode::OK);
    let doc = created.1["document"].clone();
    let base_id = doc["meta"]["id"]
        .as_str()
        .ok_or("missing created doc id")?
        .to_string();
    let rev1 = doc["document_revision"].as_u64().ok_or("missing rev")?;

    // Add a second page `page_2`.
    let added = send_json(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/{base_id}/pages"),
        Some(json!({ "expected_document_revision": rev1, "name": "Secondary Tier" })),
    )
    .await?;
    assert_eq!(added.0, StatusCode::OK);
    let page2_id = added.1["page_id"]
        .as_str()
        .ok_or("missing page2_id")?
        .to_string();

    // 1. Merge mock discovery into explicit `merge_page_id = page2_id`.
    let merged = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/preview",
        Some(json!({
            "target": "mock",
            "region": "us-east-1",
            "merge_into_document_id": base_id,
            "merge_page_id": page2_id
        })),
    )
    .await?;
    assert_eq!(merged.0, StatusCode::OK);
    let proposed = merged.1["proposed_document"].clone();
    let pages = proposed["pages"].as_array().ok_or("missing pages")?;
    assert_eq!(pages.len(), 2);
    assert!(
        pages[0]["topology"]
            .get("nodes")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len)
            == 0
    );
    let page2_nodes = pages[1]["topology"]["nodes"]
        .as_array()
        .ok_or("missing page2 nodes")?;
    assert!(
        !page2_nodes.is_empty(),
        "expected discovered nodes merged into page_2"
    );
    assert_eq!(
        merged.1["layout_preview"]["page_id"].as_str(),
        Some(page2_id.as_str())
    );

    // 2. Merge with sentinel `__new_page__` appends a dedicated page.
    let new_page = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/preview",
        Some(json!({
            "target": "mock",
            "region": "us-east-1",
            "merge_into_document_id": base_id,
            "merge_page_id": "__new_page__"
        })),
    )
    .await?;
    assert_eq!(new_page.0, StatusCode::OK);
    let pages_after = new_page.1["proposed_document"]["pages"]
        .as_array()
        .ok_or("missing pages after new page")?;
    assert_eq!(pages_after.len(), 3);
    assert!(new_page.1["layout_preview"]["page_id"]
        .as_str()
        .is_some_and(|pid| pid.starts_with("page_discovered_")));

    // 3. Custom `document_title` sets proposed_document.meta.title cleanly.
    let titled = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/preview",
        Some(json!({
            "target": "mock",
            "region": "us-west-2",
            "document_title": "Production West Scan"
        })),
    )
    .await?;
    assert_eq!(titled.0, StatusCode::OK);
    assert_eq!(
        titled.1["proposed_document"]["meta"]["title"].as_str(),
        Some("Production West Scan")
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn test_ministack_route_blocks_ssrf_and_probes_loopback_health(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir("health");

    // Spin up a loopback mock MiniStack returning 200 on /_ministack/health.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                    .await;
            });
        }
    });
    let (_state, app, token) = setup_server(&dir, Some(addr.port()))?;

    let ssrf = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/test-ministack",
        Some(json!({ "endpoint": "http://169.254.169.254/latest/meta-data/" })),
    )
    .await?;
    assert_eq!(ssrf.0, StatusCode::FORBIDDEN);

    let ok = send_json(
        &app,
        "POST",
        &token,
        "/api/v1/discovery/test-ministack",
        Some(json!({ "endpoint": format!("http://{addr}") })),
    )
    .await?;
    assert_eq!(ok.0, StatusCode::OK);
    assert_eq!(ok.1["reachable"].as_bool(), Some(true));
    assert_eq!(ok.1["status_code"].as_u64(), Some(200));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
