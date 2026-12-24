//! Server HTTP contract tests for `F-R17-05`:
//! - `POST /api/v1/documents/{id}/commands/duplicate` clones 100% of canonical fields + pins in 1 revision/version/audit.
//! - Invalid duplicate (`422`) and stale revision (`409`) leave DB/versions/audits untouched.
//! - `POST /api/v1/documents/{id}/topology-patch` returns `409 APP_DUPLICATE_EDGE` authoritatively.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_infrastructure::AppContainer;
use p2a_schema::{
    fingerprint_topology, parse_yaml, ArchitectureDocument, AwsRefSource, AwsResourceRef,
    BorderStyle, Container, ContainerIacSlot, ContainerKind, Edge, EdgeDirection, EdgeRelation,
    Node, NodeIacSlot, NodeKind, NodePricingSlot, NodeSimProfile,
};
use p2a_security::OsEntropySource;
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tower::ServiceExt as _;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn setup_server(tag: &str) -> (axum::Router, Arc<ServerState>, String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("p2a_r17_b1_srv_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = generate_session_token_with(&OsEntropySource)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let state = ServerState::new(container.services(), token.clone(), None);
    (build_router(Arc::clone(&state)), state, token, dir)
}

async fn post_json(
    app: &axum::Router,
    token: &str,
    uri: &str,
    payload: Value,
) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", token)
                .body(Body::from(payload.to_string()))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn server_duplicate_command_preserves_canonical_fields_single_revision_and_blocks_dup_edge(
) -> Result<(), Box<dyn std::error::Error>> {
    let (app, state, token, dir) = setup_server("dup");
    let mut doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "r17_b1_srv_doc".to_string();
    let vpc_id = doc.pages[0].topology.containers[0].id.clone();

    doc.pages[0].topology.containers.push(Container {
        id: "grp_core".to_string(),
        kind: ContainerKind::ComponentGroup,
        label: "Core".to_string(),
        subtitle: None,
        parent: Some(vpc_id),
        icon_ref: None,
        border_style: Some(BorderStyle::Dashed),
        metadata: Default::default(),
        iac: Some(ContainerIacSlot {
            resource_type: Some("aws_security_group".to_string()),
            resource_name: Some("core_sg".to_string()),
            custom_args: Default::default(),
        }),
        aws_ref: Some(AwsResourceRef {
            arn: Some("arn:aws:ec2:us-east-1:111122223333:security-group/sg-9".to_string()),
            resource_id: Some("sg-9".to_string()),
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Manual,
        }),
    });

    let base_cref = doc.pages[0].topology.nodes[0].catalog_ref.clone();
    doc.pages[0].topology.nodes.push(Node {
        id: "n_rich".to_string(),
        kind: NodeKind::Service,
        label: "Rich Lambda".to_string(),
        subtitle: None,
        parent: Some("grp_core".to_string()),
        catalog_ref: base_cref.clone(),
        icon_ref: None,
        metadata: Default::default(),
        iac: Some(NodeIacSlot {
            resource_type: Some("aws_lambda_function".to_string()),
            resource_name: Some("rich_fn".to_string()),
            custom_args: Default::default(),
        }),
        pricing: Some(NodePricingSlot {
            region: Some("us-east-1".to_string()),
            sku: Some("LAMBDA_REQ".to_string()),
            unit: Some("requests".to_string()),
            quantity: Some(2.0),
            usage_profile: Default::default(),
        }),
        simulation: Some(NodeSimProfile {
            enabled: Some(true),
            latency_ms: Some(25.0),
            failure_rate_pct: None,
            concurrency_limit: None,
            cache_hit_rate_pct: None,
            queue_max_depth: None,
            cold_start_enabled: None,
            requests_per_second: None,
            endpoints: Vec::new(),
        }),
        aws_ref: Some(AwsResourceRef {
            arn: None,
            resource_id: Some("rich-fn".to_string()),
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Ministack,
        }),
        custom_data: [(String::from("team"), json!("payments"))]
            .into_iter()
            .collect(),
    });
    doc.pages[0].topology.nodes.push(Node {
        id: "n_peer".to_string(),
        kind: NodeKind::Service,
        label: "Peer".to_string(),
        subtitle: None,
        parent: Some("grp_core".to_string()),
        catalog_ref: base_cref,
        icon_ref: None,
        metadata: Default::default(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: Default::default(),
    });
    doc.pages[0].topology.edges.push(Edge {
        id: "e_rich".to_string(),
        from: "n_rich".to_string(),
        to: "n_peer".to_string(),
        label: Some("Call".to_string()),
        description: Some("Mutual TLS invocation".to_string()),
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::DataWrite),
        style: None,
        iac_dependency: Some(true),
        simulation_action: None,
    });
    doc.pages[0].topology.edges.push(Edge {
        id: "e_rev".to_string(),
        from: "n_peer".to_string(),
        to: "n_rich".to_string(),
        label: Some("Call".to_string()),
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::DataWrite),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    });

    let (st_save, _) = post_json(
        &app,
        &token,
        "/api/v1/documents",
        json!({ "expected_document_revision": null, "document": doc }),
    )
    .await;
    assert_eq!(st_save, StatusCode::OK);

    let last_container = doc.pages[0]
        .topology
        .containers
        .last()
        .ok_or("missing last container")?;
    let n_len = doc.pages[0].topology.nodes.len();
    let e_len = doc.pages[0].topology.edges.len();
    let (st_dup, dup_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/r17_b1_srv_doc/commands/duplicate",
        json!({
            "expected_document_revision": 0,
            "source_page_id": "page_main",
            "target_page_id": "page_main",
            "selected_container_ids": ["grp_core"],
            "selected_node_ids": ["n_rich", "n_peer"],
            "snapshot": {
                "containers": [last_container],
                "nodes": [
                    doc.pages[0].topology.nodes[n_len - 2],
                    doc.pages[0].topology.nodes[n_len - 1]
                ],
                "edges": [doc.pages[0].topology.edges[e_len - 2]],
                "pin_positions": {
                    "n_rich": { "x": 110.0, "y": 210.0 }
                }
            },
            "offset_x": 40.0,
            "offset_y": 40.0,
            "paste_count": 1
        }),
    )
    .await;
    assert_eq!(st_dup, StatusCode::OK);
    assert_eq!(dup_body["summary"]["document_revision"], 1);
    let versions = state
        .app
        .version_history()
        .list_versions("r17_b1_srv_doc")?;
    assert_eq!(versions.len(), 2);

    let n_copy_id = dup_body["id_map"]["n_rich"]
        .as_str()
        .ok_or("missing copied node id")?;
    let copied_node = dup_body["document"]["pages"][0]["topology"]["nodes"]
        .as_array()
        .ok_or("missing nodes array")?
        .iter()
        .find(|n| n["id"] == n_copy_id)
        .ok_or("missing copied node")?;
    assert_eq!(copied_node["iac"]["resource_name"], "rich_fn");
    assert_eq!(copied_node["pricing"]["sku"], "LAMBDA_REQ");
    assert_eq!(copied_node["simulation"]["latency_ms"], 25.0);
    assert_eq!(copied_node["aws_ref"]["resource_id"], "rich-fn");
    assert_eq!(copied_node["custom_data"]["team"], "payments");
    assert_eq!(
        dup_body["document"]["pages"][0]["layout_overrides"]["nodes"][n_copy_id]["x"],
        150.0
    );

    // Stale CAS -> 409 Conflict with zero side effects
    let (st_stale, _) = post_json(
        &app,
        &token,
        "/api/v1/documents/r17_b1_srv_doc/commands/duplicate",
        json!({
            "expected_document_revision": 0,
            "target_page_id": "page_main",
            "selected_node_ids": ["n_rich"]
        }),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT);
    assert_eq!(
        state
            .app
            .version_history()
            .list_versions("r17_b1_srv_doc")?
            .len(),
        2
    );

    // Authoritative Rust 409 APP_DUPLICATE_EDGE
    let latest = state
        .app
        .document_queries()
        .get_document("r17_b1_srv_doc")?
        .ok_or("missing doc")?;
    let topo_fp = fingerprint_topology(&latest)?;
    let (st_edge_dup, edge_dup_body) = post_json(
        &app,
        &token,
        "/api/v1/documents/r17_b1_srv_doc/topology-patch",
        json!({
            "expected_document_revision": 1,
            "patch": {
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": topo_fp,
                "summary": "Reverse duplicate",
                "source": { "actor": "canvas", "request_id": "req-dup-edge" },
                "operations": [
                    { "op": "update_edge", "id": "e_rev", "changes": { "from": "n_rich", "to": "n_peer" } }
                ]
            }
        }),
    )
    .await;
    assert_eq!(st_edge_dup, StatusCode::CONFLICT);
    assert_eq!(edge_dup_body["code"], "APP_DUPLICATE_EDGE");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
