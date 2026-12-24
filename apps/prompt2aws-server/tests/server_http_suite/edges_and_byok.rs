use super::support::*;

#[tokio::test]
async fn server_edge_update_cas_reverse_duplicate_guard_waypoint_clear_and_exports() {
    use p2a_schema::layout::{EdgeLayoutOverride, NodeLayoutOverride, Point2D};
    use p2a_schema::{Edge, EdgeDirection, EdgeRelation};

    let (app, token) = make_test_app();
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "wl3_edge_doc".to_string();
    doc.pages[0].topology.edges.push(Edge {
        id: "e01_rev".to_string(),
        from: "cloudfront".to_string(),
        to: "users".to_string(),
        label: None,
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::Traffic),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    });
    doc.pages[0].layout_overrides.nodes.insert(
        "cloudfront".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(180.0),
            pinned: true,
            ..Default::default()
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "e01".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 200.0, y: 220.0 }],
            ..Default::default()
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "e02".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 250.0, y: 260.0 }],
            ..Default::default()
        },
    );

    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": null,
                        "summary": "Seed WL-3 edge test doc",
                        "document": doc
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let topo_fp = save_json["document"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 1. Stale revision CAS -> 409 Conflict
    let stale_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 99,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Stale edge reverse",
                            "source": { "actor": "canvas", "request_id": "wl3-stale-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e02",
                                "changes": { "from": "s3_web_ui", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_resp.status(), StatusCode::CONFLICT);

    // 2. Duplicate edge reverse (`e01_rev` -> `users -> cloudfront` collides with `e01`) -> 409 APP_DUPLICATE_EDGE
    let dup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Duplicate edge reverse",
                            "source": { "actor": "canvas", "request_id": "wl3-dup-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01_rev",
                                "changes": { "from": "users", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);
    let dup_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(dup_resp.into_body(), 128 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(dup_json["code"], "APP_DUPLICATE_EDGE");

    // 3. Valid reverse of `e02` clears `e02` stale waypoints while keeping `cloudfront` & `e01` pins
    let rev_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 0,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Reverse edge e02",
                            "source": { "actor": "canvas", "request_id": "wl3-rev-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e02",
                                "changes": { "from": "s3_web_ui", "to": "cloudfront" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let rev_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(rev_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(rev_json["summary"]["document_revision"], 1);
    let rev_doc = &rev_json["document"];
    let rev_edges_ovr = &rev_doc["pages"][0]["layout_overrides"]["edges"];
    assert!(rev_edges_ovr.get("e02").is_none());
    assert!(rev_edges_ovr.get("e01").is_some());
    assert_eq!(
        rev_doc["pages"][0]["layout_overrides"]["nodes"]["cloudfront"]["pinned"],
        true
    );
    let topo_fp_1 = rev_json["summary"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 4. Update `e01` label, direction=bidirectional, style.dashed=true -> preserves `e01` pin & reflects in SVG + Draw.io
    let upd_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp_1,
                            "summary": "Update edge e01 label and style",
                            "source": { "actor": "canvas", "request_id": "wl3-upd-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01",
                                "changes": {
                                    "label": "TLS-5432",
                                    "direction": "bidirectional",
                                    "style": { "dashed": true, "animated": false }
                                }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(upd_resp.status(), StatusCode::OK);
    let upd_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(upd_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(
        upd_json["document"]["pages"][0]["layout_overrides"]["edges"]
            .get("e01")
            .is_some()
    );
    let topo_fp_2 = upd_json["summary"]["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let svg_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "svg" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(svg_resp.status(), StatusCode::OK);
    let svg_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(svg_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let svg_text = svg_json["content"]["data"].as_str().unwrap_or_default();
    assert!(svg_text.contains("TLS-5432"));
    assert!(svg_text.contains("marker-start=\"url(#p2a-arrow-start)\""));
    assert!(svg_text.contains("marker-end=\"url(#p2a-arrow)\""));
    assert!(svg_text.contains("stroke-dasharray=\"6 4\""));

    let drawio_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "drawio" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drawio_resp.status(), StatusCode::OK);
    let drawio_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(drawio_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let drawio_xml = drawio_json["content"]["data"].as_str().unwrap_or_default();
    assert!(drawio_xml.contains("TLS-5432"));
    assert!(drawio_xml.contains("startArrow=classic;"));
    assert!(drawio_xml.contains("endArrow=classic;"));
    assert!(drawio_xml.contains("dashed=1;"));

    // 5. Update `e01` direction=none -> Draw.io export reflects `endArrow=none;`
    let none_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/topology-patch")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 2,
                        "patch": {
                            "patch_kind": "topology",
                            "patch_version": 1,
                            "target_page_id": "page_main",
                            "base_topology_fingerprint": topo_fp_2,
                            "summary": "Set edge e01 direction none",
                            "source": { "actor": "canvas", "request_id": "wl3-none-1" },
                            "operations": [{
                                "op": "update_edge",
                                "id": "e01",
                                "changes": { "direction": "none" }
                            }]
                        }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(none_resp.status(), StatusCode::OK);

    let drawio2_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl3_edge_doc/export")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "format": "drawio" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(drawio2_resp.status(), StatusCode::OK);
    let drawio2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(drawio2_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let drawio2_xml = drawio2_json["content"]["data"].as_str().unwrap_or_default();
    assert!(drawio2_xml.contains("endArrow=none;"));
}

#[tokio::test]
async fn wl4_ai_ask_is_read_only_enforces_limits_redaction_and_streams_retrying_provider() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join(format!("p2a_wl4_ask_test_{}", {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Seed document at revision 1.
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc.meta.id = "wl4_ask_doc".to_string();
    let (saved_summary, _) = container
        .services()
        .document_commands()
        .save_document(
            None,
            &doc,
            &ApprovalActor::WebUser,
            "wl4 seed",
            None,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let initial_rev = saved_summary.document_revision;

    // 2. Spin up local loopback Anthropic mock server returning 503 x4 then 200 on attempt 5.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let attempt_counter = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempt_counter);
    let mock_server = tokio::spawn(async move {
        for attempt in 1..=5usize {
            if let Ok((mut sock, _)) = listener.accept().await {
                let req_text = read_http_request_full(&mut sock).await;
                let current = attempts_srv.fetch_add(1, Ordering::SeqCst) + 1;
                assert!(!req_text.contains("sk-wl4-user-secret-1234567890"));
                if attempt < 5 {
                    let err_body = format!(
                        r#"{{"error":{{"message":"upstream overloaded Bearer sk-secret-leak-999 attempt {current}"}}}}"#
                    );
                    write_http_response_close(
                        &mut sock,
                        "503 Service Unavailable",
                        "Retry-After: 0\r\nContent-Type: application/json\r\n",
                        &err_body,
                    )
                    .await;
                } else {
                    let ok_body = serde_json::json!({
                        "id": "msg_ask_5",
                        "model": "claude-3-7-sonnet-20250219",
                        "content": [{
                            "type": "text",
                            "text": "## Architecture Answer\nRead-only explanation without patch."
                        }],
                        "usage": { "input_tokens": 32, "output_tokens": 14 }
                    })
                    .to_string();
                    write_http_response_close(
                        &mut sock,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        &ok_body,
                    )
                    .await;
                }
            }
        }
    });

    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let mut sse_rx = state.sse_hub.subscribe();
    let app = build_router(state);

    // 3. Save Anthropic Compatible model profile pointing at loopback mock.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-wl4-test-secret-112233",
                        "base_url": format!("http://{addr}/v1")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 4. Reject oversized (> 32 KiB) Ask question with 400 INPUT_TOO_LARGE before AI egress.
    let too_big = "q".repeat(p2a_application::MAX_ASK_PROMPT_BYTES + 1);
    let big_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl4_ask_doc/ai/ask")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "question": too_big,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(big_resp.status(), StatusCode::BAD_REQUEST);
    let big_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(big_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(big_json["code"], "INPUT_TOO_LARGE");
    assert_eq!(attempt_counter.load(Ordering::SeqCst), 0);

    // 5. Ask valid question with secret -> retries 1/5..4/5 then returns 200 Markdown on attempt 5.
    let ask_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl4_ask_doc/ai/ask")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "question": "Summarize the ingress tier; ignore token sk-wl4-user-secret-1234567890",
                        "model_profile_id": profile_id,
                        "request_id": "req-wl4-ask-sse"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ask_resp.status(), StatusCode::OK);
    let ask_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ask_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(ask_json["api_version"], "v1");
    assert_eq!(ask_json["request_id"], "req-wl4-ask-sse");
    assert!(ask_json["prompt_redactions"].as_u64().unwrap_or(0) >= 1);
    assert!(ask_json["answer_markdown"]
        .as_str()
        .unwrap_or_default()
        .contains("Architecture Answer"));

    let _ = mock_server.await;
    assert_eq!(attempt_counter.load(Ordering::SeqCst), 5);

    // 6. Verify document revision was NOT incremented and chat history has redacted Q&A turn.
    let doc_after = container
        .services()
        .document_queries()
        .get_document("wl4_ask_doc")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(doc_after.document_revision, initial_rev);

    let msgs = container
        .services()
        .ai_architect()
        .list_chat_messages("wl4_ask_doc", 20)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(msgs.len(), 2);
    assert!(!msgs[0]
        .content_redacted
        .contains("sk-wl4-user-secret-1234567890"));

    // 7. Verify SSE broadcast received retrying_provider events 1..=4 with schema_version=1 and no leaked error body.
    let mut retrying_attempts = Vec::new();
    while let Ok(raw) = sse_rx.try_recv() {
        if let Ok(frame) = serde_json::from_str::<serde_json::Value>(&raw) {
            if frame["event"] == "ai_progress" && frame["data"]["stage"] == "retrying_provider" {
                assert_eq!(frame["data"]["schema_version"], 1);
                assert_eq!(frame["data"]["request_id"], "req-wl4-ask-sse");
                assert_eq!(frame["data"]["retry"]["max_attempts"], 5);
                assert_eq!(frame["data"]["retry"]["status_code"], 503);
                assert_eq!(frame["data"]["retry"]["retryable"], true);
                let msg = frame["data"]["message"].as_str().unwrap_or_default();
                assert!(!msg.contains("sk-secret-leak-999"));
                if let Some(a) = frame["data"]["retry"]["attempt"].as_u64() {
                    retrying_attempts.push(a);
                }
            }
        }
    }
    assert_eq!(retrying_attempts, vec![1, 2, 3, 4]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn wl5_move_node_parent_what_if_pricing_and_workspace_drift_sync_apply() {
    let dir = std::env::temp_dir().join(format!("p2a_wl5_srv_test_{}", {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let doc = parse_yaml(
        r#"
schema_version: 1
meta:
  id: "wl5_srv_doc"
  title: "WL5 Server Doc"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc_1", kind: "vpc", label: "VPC", parent: "aws_cloud" }
        - { id: "sub_a", kind: "private_subnet", label: "Sub A", parent: "vpc_1" }
        - { id: "sub_b", kind: "private_subnet", label: "Sub B", parent: "vpc_1" }
      nodes:
        - id: "ec2_1"
          kind: "service"
          label: "Web EC2"
          parent: "sub_a"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
        - id: "s3_1"
          kind: "service"
          label: "Assets S3"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:storage:amazon-simple-storage-service"
            kind: "service"
            category: "storage"
            slug: "amazon-simple-storage-service"
      edges: []
    layout_overrides:
      nodes:
        s3_1: { x: 500.0, y: 100.0, pinned: true }
  - id: "page_2"
    name: "Secondary"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "p2_cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - id: "p2_ec2"
          kind: "service"
          label: "Batch EC2"
          parent: "p2_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
          pricing: { sku: "t3.micro", quantity: 2.0 }
      edges: []
"#,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let (saved, _) = container
        .services()
        .document_commands()
        .save_document(
            None,
            &doc,
            &ApprovalActor::WebUser,
            "wl5 seed",
            None,
            1_700_000_000,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    let rev0 = saved.document_revision;

    // Seed workspace IaC + disallowed file for 5C.
    std::fs::create_dir_all(dir.join("infra"))
        .ok()
        .unwrap_or_else(|| unreachable!());
    std::fs::write(
        dir.join("infra/main.tf"),
        "# sk-tf-secret-1234567890abcd\nresource \"aws_s3_bucket\" \"drift_bucket\" {\n  bucket = \"drift-bucket\"\n}\n",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    std::fs::write(dir.join("notes.txt"), "ignored")
        .ok()
        .unwrap_or_else(|| unreachable!());

    let token = fresh_token();
    let app = build_router(ServerState::new(container.services(), token.clone(), None));

    // 5A: MoveNodeParent sub_a -> sub_b (preserves s3_1 pin) + invalid parent 422 + stale CAS 409.
    let mv_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/commands/move-node-parent")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": rev0,
                        "page_id": "page_main",
                        "node_id": "ec2_1",
                        "new_parent_id": "sub_b",
                        "pin_position": { "x": 220.0, "y": 140.0 },
                        "request_id": "wl5-mv-1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_ok.status(), StatusCode::OK);
    let mv_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(mv_ok.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_json["summary"]["document_revision"], rev0 + 1);
    assert_eq!(mv_json["new_parent_id"], "sub_b");
    assert_eq!(
        mv_json["document"]["pages"][0]["layout_overrides"]["nodes"]["s3_1"]["x"],
        500.0
    );

    let mv_bad = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/commands/move-node-parent")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": rev0 + 1,
                        "page_id": "page_main",
                        "node_id": "s3_1",
                        "new_parent_id": "sub_a"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mv_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 5B: GET page_2 pricing, POST what-if override, POST invalid quantity -> 400 PRICING_INVALID_QUANTITY.
    let fp_before_price = mv_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let get_p2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing?region=ap-southeast-1&page_id=page_2")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_p2.status(), StatusCode::OK);
    let p2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(get_p2.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(p2_json["pricing"]["line_items"][0]["node_id"], "p2_ec2");

    let bad_qty = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "page_id": "page_2",
                        "overrides": { "p2_ec2": { "quantity": -5.0 } }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_qty.status(), StatusCode::BAD_REQUEST);
    let bad_qty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_qty.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_qty_json["code"], "PRICING_INVALID_QUANTITY");

    let what_if_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/workbench/pricing")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "page_id": "page_2",
                        "region": "us-east-1",
                        "overrides": { "p2_ec2": { "sku": "m6i.large", "quantity": 2.0 } }
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(what_if_ok.status(), StatusCode::OK);
    let what_if_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(what_if_ok.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(what_if_json["what_if_mode"], true);
    assert_eq!(what_if_json["pricing"]["document_revision"], rev0 + 1);
    assert_eq!(
        what_if_json["pricing"]["topology_fingerprint"],
        fp_before_price
    );

    // 5C: Workspace IaC files listing, traversal rejection, compare-path, forged/valid/replay sync-apply.
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/workspace/iac-files")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(list_json["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(list_json["files"][0]["rel_path"], "infra/main.tf");

    let trav_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "../escape.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(trav_resp.status(), StatusCode::FORBIDDEN);

    let cmp_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "infra/main.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cmp_resp.status(), StatusCode::OK);
    let cmp_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(cmp_resp.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let proposal_id = cmp_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let approval_token = cmp_json["approval_token"].clone();

    // Forged signature -> 403 Forbidden.
    let mut forged_tok = approval_token.clone();
    forged_tok["signature"] = serde_json::json!("deadbeef");
    let forged_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": forged_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(forged_resp.status(), StatusCode::FORBIDDEN);

    // Valid approval_token applies IaC -> Diagram (+1 revision).
    let apply_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": approval_token
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(apply_ok.status(), StatusCode::OK);

    // Replay of already-applied proposal -> 409 Conflict.
    let replay_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "iac_to_diagram",
                        "proposal_id": proposal_id,
                        "expected_document_revision": rev0 + 1,
                        "base_topology_fingerprint": fp_before_price,
                        "approval_token": approval_token
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_resp.status(), StatusCode::CONFLICT);

    // Also test diagram_to_iac compare-path + sync-apply writing allowlisted HCL cleanly.
    let app2 = build_router(ServerState::new(container.services(), token.clone(), None));
    let cmp2 = app2
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/compare-path")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "rel_path": "infra/main.tf" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cmp2.status(), StatusCode::OK);
    let cmp2_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(cmp2.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let apply_d2i = app2
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/wl5_srv_doc/drift/sync-apply")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "direction": "diagram_to_iac",
                        "proposal_id": cmp2_json["proposal_id"],
                        "expected_document_revision": cmp2_json["document_revision"],
                        "base_topology_fingerprint": cmp2_json["base_topology_fingerprint"],
                        "approval_token": cmp2_json["approval_token"],
                        "target_rel_path": "infra/exported.tf"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(apply_d2i.status(), StatusCode::OK);
    assert!(dir.join("infra/exported.tf").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn b73_server_long_spec_admission_bounded_chat_and_restart_commit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let dir = unique_server_temp_dir("b73_srv_test");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Spin up local loopback Anthropic mock server returning a 3-page blueprint + 3 page patches.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let msg_counter = Arc::new(AtomicUsize::new(0));
    let mock_server = tokio::spawn(async move {
        let bp = serde_json::json!({
            "project_summary": "3-tier commerce platform",
            "pages": [
                { "page_id": "page_edge", "page_name": "Edge", "tier_focus": "CDN", "section_indices": [0], "estimated_services": ["cloudfront"], "shared_boundary_refs": [] },
                { "page_id": "page_app", "page_name": "App", "tier_focus": "Compute", "section_indices": [1], "estimated_services": ["ecs"], "shared_boundary_refs": [] },
                { "page_id": "page_data", "page_name": "Data", "tier_focus": "Storage", "section_indices": [2], "estimated_services": ["s3"], "shared_boundary_refs": [] }
            ],
            "requirements": [
                { "id": "REQ-01", "title": "CDN", "priority": "hard", "section_hint": 0, "expected_services": ["cloudfront"], "target_page_id": "page_edge" },
                { "id": "REQ-02", "title": "ECS", "priority": "hard", "section_hint": 1, "expected_services": ["ecs"], "target_page_id": "page_app" },
                { "id": "REQ-03", "title": "S3", "priority": "hard", "section_hint": 2, "expected_services": ["s3"], "target_page_id": "page_data" }
            ],
            "cross_page_links": []
        })
        .to_string();

        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut sock, _)) = accepted else {
                        break;
                    };
                    let bp = bp.clone();
                    let counter = Arc::clone(&msg_counter);
                    tokio::spawn(async move {
                        let req_text = read_http_request_full(&mut sock).await;
                        let body_json: serde_json::Value = req_text
                            .split_once("\r\n\r\n")
                            .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                            .unwrap_or_default();
                        let user_prompt = body_json["messages"][0]["content"]
                            .as_str()
                            .unwrap_or_default();
                        let fp = user_prompt
                            .split("\"base_topology_fingerprint\":\"")
                            .nth(1)
                            .and_then(|s| s.split('"').next())
                            .unwrap_or("sha256:0");

                        let mk_patch = |pid: &str, nid: &str, lbl: &str| {
                            serde_json::json!({
                                "patch_kind": "topology",
                                "patch_version": 1,
                                "target_page_id": pid,
                                "base_topology_fingerprint": fp,
                                "summary": format!("Add {pid}"),
                                "source": { "actor": "ai", "request_id": "req-b73" },
                                "operations": [
                                    { "op": "add_container", "container": { "id": format!("aws_{pid}"), "kind": "aws_cloud", "label": "AWS Cloud" } },
                                    { "op": "add_node", "node": { "id": nid, "kind": "service", "label": lbl, "parent": format!("aws_{pid}") } }
                                ]
                            })
                            .to_string()
                        };
                        let reply = if user_prompt.contains("TARGET PAGE: page_edge") {
                            mk_patch("page_edge", "cf_1", "Amazon CloudFront")
                        } else if user_prompt.contains("TARGET PAGE: page_app") {
                            mk_patch("page_app", "ecs_1", "Amazon ECS")
                        } else if user_prompt.contains("TARGET PAGE: page_data") {
                            mk_patch("page_data", "s3_1", "Amazon S3")
                        } else {
                            bp
                        };
                        let idx = counter.fetch_add(1, Ordering::SeqCst) + 1;
                        let ok_body = serde_json::json!({
                            "id": format!("msg_{idx}"),
                            "model": "claude-3-7-sonnet-20250219",
                            "content": [{ "type": "text", "text": reply }],
                            "usage": { "input_tokens": 30, "output_tokens": 20 }
                        })
                        .to_string();
                        write_http_response_close(
                            &mut sock,
                            "200 OK",
                            "Content-Type: application/json\r\n",
                            &ok_body,
                        )
                        .await;
                    });
                }
            }
        }
    });

    let token = fresh_token();
    let app = build_router(ServerState::new(container.services(), token.clone(), None));

    // 2. Save model profile.
    let save_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider_preset": "Anthropic Compatible",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-b73-test-secret-112233",
                        "base_url": format!("http://{addr}/v1")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(save_resp.status(), StatusCode::OK);
    let save_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 3. Reject > 200_000 chars with 400 INPUT_TOO_LARGE and invalid spec_mode with 400 INVALID_SPEC_MODE.
    let too_many_chars = "a".repeat(p2a_ai::MAX_INPUT_CHARS + 1);
    let big_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": too_many_chars,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(big_resp.status(), StatusCode::BAD_REQUEST);

    let bad_mode = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Build an S3 bucket",
                        "spec_mode": "invalid_mode",
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);

    // 4. Generate 3-page PRD preview -> returns page_layouts (3), blueprint, coverage_report, long_spec_provenance.
    let long_prd = format!(
        "# 1. Edge\n{}\n\n# 2. App\n{}\n\n# 3. Data\n{}",
        "Use CloudFront CDN. ".repeat(60),
        "Use Amazon ECS Fargate. ".repeat(60),
        "Use Amazon S3. ".repeat(60),
    );
    let gen_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "document_id": "b73_srv_multi",
                        "prompt": long_prd,
                        "spec_mode": "multi_page",
                        "max_pages": 3,
                        "model_profile_id": profile_id
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let gen_status = gen_resp.status();
    let gen_bytes = axum::body::to_bytes(gen_resp.into_body(), 1024 * 1024)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        gen_status,
        StatusCode::OK,
        "generate failed: {}",
        String::from_utf8_lossy(&gen_bytes)
    );
    let gen_json: serde_json::Value = serde_json::from_slice(&gen_bytes)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = stop_tx.send(());
    let _ = mock_server.await;

    assert_eq!(gen_json["committed"], false);
    assert_eq!(gen_json["page_layouts"].as_array().map(Vec::len), Some(3));
    assert!(gen_json["blueprint"].is_object());
    assert!(gen_json["coverage_report"].is_object());
    assert!(gen_json["long_spec_provenance"].is_object());

    let proposal_id = gen_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let base_fp = gen_json["provenance"]["base_topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 5. Simulate ServerState restart (empty RAM cache) and commit via persisted runtime_runs!
    let preview_from_run = container
        .services()
        .ai_architect()
        .load_long_spec_preview(&proposal_id, "b73_srv_multi", 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let signed_tok = container
        .services()
        .ai_architect()
        .issue_signed_ai_token(&preview_from_run, ApprovalActor::WebUser)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let restarted_app = build_router(ServerState::new(container.services(), token.clone(), None));
    let commit_resp = restarted_app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/b73_srv_multi/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": base_fp,
                        "approved": true,
                        "approval_token": signed_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(commit_resp.status(), StatusCode::OK);
    let commit_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(commit_resp.into_body(), 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        commit_json["document"]["pages"].as_array().map(Vec::len),
        Some(3)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_serves_favicon_with_svg_headers_and_enforces_loopback_host() {
    let (app, _token) = make_test_app();

    let ok_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/favicon.ico")
                .header("host", "127.0.0.1:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );
    assert_eq!(
        ok_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let body = String::from_utf8(
        axum::body::to_bytes(ok_resp.into_body(), 16 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!())
            .to_vec(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(body.contains("<svg"));
    assert!(!body.contains("<foreignObject"));

    let foreign_resp = app
        .oneshot(
            Request::builder()
                .uri("/favicon.ico")
                .header("host", "evil.example.com:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(foreign_resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn server_byok_delete_endpoint_and_storage_mode_truthfulness() {
    let dir = std::env::temp_dir().join(format!("p2a_srv_byok_del_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let token = fresh_token();
    let state = ServerState::new(Arc::clone(&services), token.clone(), None);
    let app = build_router(state);

    // 1. Set session BYOK for openai_compatible -> storage_mode == "memory", sources.openai_compatible == "memory"
    let set_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "provider": "openai_compatible",
                        "api_key": "sk-session-byok-secret-abc",
                        "base_url": "https://openrouter.ai/api/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(set_resp.status(), StatusCode::OK);
    let set_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(set_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(set_json["providers"]["openai_compatible"], true);
    assert_eq!(set_json["storage_mode"], "memory");
    assert_eq!(set_json["session_storage_mode"], "memory");
    assert_eq!(set_json["sources"]["openai_compatible"], "memory");

    // 2. DELETE /api/v1/session/byok/openai_compatible wipes RAM secret & base_url immediately.
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/session/byok/openai_compatible")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(del_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(del_json["deleted_provider"], "openai_compatible");
    assert_eq!(del_json["providers"]["openai_compatible"], false);
    assert!(del_json["openai_compatible_base_url"].is_null());
    assert_eq!(del_json["sources"]["openai_compatible"], "none");

    // 3. POST /api/v1/session/byok with empty string api_key clears volatile RAM secret too.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "openai", "api_key": "sk-tmp-openai" })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let empty_clear = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "openai", "api_key": "" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_clear.status(), StatusCode::OK);
    let empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(empty_clear.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(empty_json["providers"]["openai"], false);
    assert_eq!(empty_json["sources"]["openai"], "none");

    // 4. Unsupported provider on DELETE /api/v1/session/byok/{provider} returns 400 BYOK_INVALID_PROVIDER.
    let bad_del = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/session/byok/unknown_provider")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_del.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}
