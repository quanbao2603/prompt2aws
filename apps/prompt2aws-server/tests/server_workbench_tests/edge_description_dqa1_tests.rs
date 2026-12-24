//! HTTP server integration tests for `DQA-1b` Q2:
//! - `GET /api/v1/health` advertises `capabilities.edge_description` and `max_edge_description_bytes`
//!   additively with `#[serde(default)]` backward-compatibility
//! - `/api/v1/documents`, `/topology-patch`, `/versions/{vid}/diff`, and `/versions/{vid}/restore`
//!   round-trip `Edge.description` (set / omitted / `null` clear) while preserving `layout_overrides`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::AppContainer;
use p2a_schema::{
    fingerprint_topology, parse_yaml, ArchitectureDocument, MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_security::OsEntropySource;
use prompt2aws_server::dto::{HealthCapabilitiesDto, HealthResponseDto};
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_server(
    tag: &str,
) -> Result<(axum::Router, String, std::path::PathBuf), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("p2a_srv_dqa1_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    Ok((build_router(state), token, dir))
}

async fn send_req(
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
        Some(v) => builder.body(Body::from(v.to_string()))?,
        None => builder.body(Body::empty())?,
    };
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024).await?;
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, val))
}

#[tokio::test]
async fn server_health_advertises_edge_description_capability_and_roundtrips_patches() -> TestResult
{
    let (app, token, dir) = setup_server("cap_rt")?;

    // 1. /api/v1/health advertises capabilities.edge_description = true & max_edge_description_bytes = 16384
    let (st_health, health_val) = send_req(&app, "GET", &token, "/api/v1/health", None).await?;
    assert_eq!(st_health, StatusCode::OK);
    let health: HealthResponseDto = serde_json::from_value(health_val)?;
    assert_eq!(health.api_version, "v1");
    assert_eq!(
        health.capabilities,
        HealthCapabilitiesDto {
            edge_description: true,
            max_edge_description_bytes: MAX_EDGE_DESCRIPTION_BYTES,
        }
    );

    // Backward-compatibility: an older health payload lacking `capabilities` deserializes cleanly.
    let legacy_health: HealthResponseDto = serde_json::from_value(json!({
        "api_version": "v1",
        "status": "ok",
        "network_state": "local-only",
        "catalog_asset_mode": "embedded",
        "catalog_total_icons": 100
    }))?;
    assert!(!legacy_health.capabilities.edge_description);
    assert_eq!(legacy_health.capabilities.max_edge_description_bytes, 0);

    // 2. Save document with a pinned edge waypoint
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "srv_edge_desc_doc".to_string();
    let edge_id = doc.pages[0].topology.edges[0].id.clone();
    doc.pages[0].layout_overrides.edges.insert(
        edge_id.clone(),
        p2a_schema::layout::EdgeLayoutOverride {
            waypoints: vec![p2a_schema::layout::Point2D { x: 210.0, y: 110.0 }],
            ..Default::default()
        },
    );
    let (st_save, save_val) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents",
        Some(json!({
            "expected_document_revision": null,
            "summary": "Seed doc",
            "document": doc
        })),
    )
    .await?;
    assert_eq!(st_save, StatusCode::OK);
    let ver0_id = save_val["version"]["version_id"]
        .as_str()
        .ok_or("missing ver0")?
        .to_string();

    // 3. Apply topology patch setting Edge.description -> preserves layout_overrides
    let fp0 = fingerprint_topology(&doc)?;
    let (st_p1, p1_val) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/srv_edge_desc_doc/topology-patch",
        Some(json!({
            "expected_document_revision": 0,
            "patch": {
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": fp0,
                "summary": "Set edge description",
                "source": { "actor": "canvas", "request_id": "srv-req-1" },
                "operations": [{
                    "op": "update_edge",
                    "id": edge_id,
                    "changes": { "description": "TLS 1.3 mutually authenticated channel" }
                }]
            }
        })),
    )
    .await?;
    assert_eq!(st_p1, StatusCode::OK);
    let doc1: ArchitectureDocument = serde_json::from_value(p1_val["document"].clone())?;
    assert_eq!(
        doc1.pages[0].topology.edges[0].description.as_deref(),
        Some("TLS 1.3 mutually authenticated channel")
    );
    assert!(doc1.pages[0].layout_overrides.edges.contains_key(&edge_id));
    let ver1_id = p1_val["version"]["version_id"]
        .as_str()
        .ok_or("missing ver1")?
        .to_string();

    // 4. Version diff against v0 reports semantic updated_edges = 1, layout_only_edges = 0
    let (st_diff, diff_val) = send_req(
        &app,
        "GET",
        &token,
        &format!("/api/v1/documents/srv_edge_desc_doc/versions/{ver0_id}/diff"),
        None,
    )
    .await?;
    assert_eq!(st_diff, StatusCode::OK);
    assert_eq!(diff_val["summary"]["updated_edges"], 1);
    assert_eq!(diff_val["summary"]["layout_only_edges"], 0);

    // 5. Omitted description preserves existing; null description clears it
    let fp1 = fingerprint_topology(&doc1)?;
    let (st_p2, p2_val) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/srv_edge_desc_doc/topology-patch",
        Some(json!({
            "expected_document_revision": 1,
            "patch": {
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": fp1,
                "summary": "Update label only",
                "source": { "actor": "canvas", "request_id": "srv-req-2" },
                "operations": [{
                    "op": "update_edge",
                    "id": edge_id,
                    "changes": { "label": "mTLS Channel" }
                }]
            }
        })),
    )
    .await?;
    assert_eq!(st_p2, StatusCode::OK);
    let doc2: ArchitectureDocument = serde_json::from_value(p2_val["document"].clone())?;
    assert_eq!(
        doc2.pages[0].topology.edges[0].description.as_deref(),
        Some("TLS 1.3 mutually authenticated channel")
    );

    let fp2 = fingerprint_topology(&doc2)?;
    let (st_p3, p3_val) = send_req(
        &app,
        "POST",
        &token,
        "/api/v1/documents/srv_edge_desc_doc/topology-patch",
        Some(json!({
            "expected_document_revision": 2,
            "patch": {
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": fp2,
                "summary": "Clear edge description",
                "source": { "actor": "canvas", "request_id": "srv-req-3" },
                "operations": [{
                    "op": "update_edge",
                    "id": edge_id,
                    "changes": { "description": null }
                }]
            }
        })),
    )
    .await?;
    assert_eq!(st_p3, StatusCode::OK);
    let doc3: ArchitectureDocument = serde_json::from_value(p3_val["document"].clone())?;
    assert_eq!(doc3.pages[0].topology.edges[0].description, None);
    assert!(doc3.pages[0].layout_overrides.edges.contains_key(&edge_id));

    // 6. Restore v1 via HTTP restores Edge.description and layout_overrides
    let (st_rest, rest_val) = send_req(
        &app,
        "POST",
        &token,
        &format!("/api/v1/documents/srv_edge_desc_doc/versions/{ver1_id}/restore"),
        Some(json!({
            "expected_document_revision": 3,
            "approved": true
        })),
    )
    .await?;
    assert_eq!(st_rest, StatusCode::OK);
    let restored: ArchitectureDocument = serde_json::from_value(rest_val["document"].clone())?;
    assert_eq!(
        restored.pages[0].topology.edges[0].description.as_deref(),
        Some("TLS 1.3 mutually authenticated channel")
    );
    assert!(restored.pages[0]
        .layout_overrides
        .edges
        .contains_key(&edge_id));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
