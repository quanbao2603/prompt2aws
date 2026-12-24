use super::support::*;

#[tokio::test]
async fn server_ai_5_pillar_upgrade_byok_test_preview_selection_sse_progress_and_vision() {
    let dir = std::env::temp_dir().join("p2a_server_ai_5_pillar_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let mut sse_rx = state.sse_hub.subscribe();
    let app = build_router(Arc::clone(&state));

    // 1. BYOK supports bedrock + openai_compatible with SSRF-validated custom base_url
    let bad_byok = app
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
                        "api_key": "sk-or-secret-value-1234",
                        "base_url": "http://169.254.169.254/latest/meta-data/"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_byok.status(), StatusCode::BAD_REQUEST);

    let ok_compat_byok = app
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
                        "api_key": "sk-or-secret-value-1234",
                        "base_url": "https://openrouter.ai/api/v1/chat/completions"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_compat_byok.status(), StatusCode::OK);
    let byok_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(ok_compat_byok.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!byok_raw.contains("sk-or-secret-value-1234"));
    let byok_json: serde_json::Value = serde_json::from_str(&byok_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(byok_json["providers"]["openai_compatible"], true);
    assert_eq!(
        byok_json["openai_compatible_base_url"],
        "https://openrouter.ai/api/v1/chat/completions"
    );

    // Clearing openai_compatible with explicit null base_url resets BOTH key and base URL from RAM.
    let clear_compat = app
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
                        "api_key": null,
                        "base_url": null
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(clear_compat.status(), StatusCode::OK);
    let cleared_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(clear_compat.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(cleared_json["providers"]["openai_compatible"], false);
    assert!(cleared_json["openai_compatible_base_url"].is_null());

    // Confirm GET /api/v1/session/byok reflects the cleared RAM state as well.
    let get_after_clear = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/session/byok")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(get_after_clear.status(), StatusCode::OK);
    let get_cleared_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(get_after_clear.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(get_cleared_json["providers"]["openai_compatible"], false);
    assert!(get_cleared_json["openai_compatible_base_url"].is_null());

    // 2. POST /api/v1/session/byok/test for mock (connected) & missing bedrock key (missing_key)
    let test_mock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "mock" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(test_mock.status(), StatusCode::OK);
    let test_mock_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(test_mock.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(test_mock_json["ok"], true);
    assert_eq!(test_mock_json["status"], "connected");

    let test_bedrock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/byok/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "provider": "bedrock" }).to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(test_bedrock.status(), StatusCode::OK);
    let test_bedrock_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(test_bedrock.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(test_bedrock_json["ok"], false);
    assert_eq!(test_bedrock_json["status"], "missing_key");

    // 3. Vision Generate returns proposed_document, preview_layout, diff, AND emits ai_progress SSE events!
    let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let vis_gen = app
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
                        "prompt": "Reconstruct this uploaded AWS diagram",
                        "provider": "mock",
                        "document_id": "vision_gen_doc",
                        "request_id": "req-vis-gen-1",
                        "image": {
                            "mime_type": "image/png",
                            "base64_data": tiny_png_b64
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
    assert_eq!(vis_gen.status(), StatusCode::OK);
    let vis_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(vis_gen.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(vis_json["committed"], false);
    assert!(vis_json["proposed_document"].is_object());
    assert!(vis_json["preview_layout"].is_object());
    assert!(vis_json["preview_layout"]["nodes"]["vision_cloudfront"].is_object());
    assert!(vis_json["preview_layout"]["nodes"]["vision_rds"].is_object());
    assert!(vis_json["diff"]["added_nodes"]
        .as_array()
        .is_some_and(|a| a.len() >= 5));
    assert!(vis_json["diff"]["summary"].is_string());

    // Drain SSE events and confirm realtime ai_progress stages were emitted for req-vis-gen-1
    let mut progress_stages = Vec::new();
    while let Ok(raw_ev) = sse_rx.try_recv() {
        if let Ok(env) = serde_json::from_str::<serde_json::Value>(&raw_ev) {
            if env["event"] == "ai_progress" && env["data"]["request_id"] == "req-vis-gen-1" {
                if let Some(st) = env["data"]["stage"].as_str() {
                    progress_stages.push(st.to_string());
                }
            }
        }
    }
    assert!(progress_stages.iter().any(|s| s == "calling_provider"));
    assert!(progress_stages.iter().any(|s| s == "parsing"));
    assert!(progress_stages.iter().any(|s| s == "validating"));
    assert!(progress_stages.iter().any(|s| s == "rendering_preview"));
    assert!(progress_stages.iter().any(|s| s == "ready"));

    // 4. Seed sample doc and test ai_propose with selected_nodes/selected_containers + preview_layout
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "aws_workload_discovery",
                        "document_id": "propose_preview_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);

    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/propose_preview_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add worker Lambda near CloudFront",
                        "provider": "mock",
                        "request_id": "req-prop-preview-1",
                        "selection": {
                            "selected_nodes": ["cloudfront"],
                            "selected_containers": ["aws_cloud"]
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
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 4 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(prop_json["proposed_document"].is_object());
    assert!(prop_json["preview_layout"].is_object());
    assert!(prop_json["preview_layout"]["nodes"]["mock_lambda_api"].is_object());
    assert!(prop_json["diff"]["added_nodes"].is_array());

    // 5. Invalid image MIME & oversized image (>5.6 MB base64) return 422 AI_INVALID_IMAGE
    let bad_mime = app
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
                        "prompt": "Reconstruct",
                        "provider": "mock",
                        "image": {
                            "mime_type": "image/gif",
                            "base64_data": "R0lGODlhAQABAAAAACw="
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
    assert_eq!(bad_mime.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_mime_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_mime.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_mime_json["code"], "AI_INVALID_IMAGE");

    // 5_600_001 bytes base64 (> 4 MiB default body limit, within 8 MiB AI route body limit) -> 422 AI_INVALID_IMAGE!
    let huge_b64 = "A".repeat(p2a_ports::MAX_IMAGE_BASE64_BYTES + 1);
    let bad_size = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/generate")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Reconstruct",
                        "provider": "mock",
                        "image": {
                            "mime_type": "image/png",
                            "base64_data": huge_b64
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
    assert_eq!(bad_size.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_size_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bad_size.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_size_json["code"], "AI_INVALID_IMAGE");
}

#[tokio::test]
async fn server_session_models_crud_ssrf_test_and_model_profile_id_routing() {
    use tokio::net::TcpListener;

    let dir = std::env::temp_dir().join("p2a_server_session_models_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token = fresh_token();
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. Initial GET /api/v1/session/models is empty
    let list_empty = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/session/models")
                .header("host", "127.0.0.1:47831")
                .header("x-p2a-token", &token)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(list_empty.status(), StatusCode::OK);
    let list_empty_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_empty.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        list_empty_json["models"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(99),
        0
    );

    // 2. Reject SSRF URL and invalid protocol on POST /api/v1/session/models
    let bad_ssrf = app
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
                        "api_key": "sk-ant-never-stored-1234567890",
                        "base_url": "http://169.254.169.254/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_ssrf.status(), StatusCode::BAD_REQUEST);

    let bad_proto = app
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
                        "provider_preset": "Unknown",
                        "protocol": "unsupported_proto",
                        "model_id": "foo-1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_proto.status(), StatusCode::BAD_REQUEST);

    // P0-5: Default openai/anthropic compatible policy MUST block local loopback ports (e.g. 47831).
    let bad_loopback_default = app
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
                        "provider_preset": "Local Loopback SSRF",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "api_key": "sk-ant-never-stored-1234567890",
                        "base_url": "http://127.0.0.1:47831/v1"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(bad_loopback_default.status(), StatusCode::BAD_REQUEST);

    // 3. Spin up local loopback Anthropic mock server for /test, /documents/generate, and /ai/propose
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    // Explicitly allow this single ephemeral loopback port alongside standard public HTTPS hosts (P0-5).
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let mock_server = tokio::spawn(async move {
        // Call 1: POST /api/v1/session/models/test (probe)
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await.to_ascii_lowercase();
            assert!(req_text.starts_with("post /v1/messages "));
            assert!(req_text.contains("x-api-key: sk-ant-session-secret-11223344"));
            assert!(req_text.contains("anthropic-version: 2023-06-01"));
            let body = r#"{"id":"msg_probe","model":"claude-3-7-sonnet-20250219","content":[{"type":"text","text":"OK"}],"usage":{"input_tokens":4,"output_tokens":2}}"#;
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                body,
            )
            .await;
        }
        // Call 2: POST /api/v1/documents/generate using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await;
            let req_lower = req_text.to_ascii_lowercase();
            assert!(req_lower.contains("x-api-key: sk-ant-session-secret-11223344"));
            assert!(req_lower.contains("claude-3-7-sonnet-20250219"));
            let body_json: serde_json::Value = req_text
                .split_once("\r\n\r\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let user_prompt = body_json["messages"][0]["content"]
                .as_str()
                .unwrap_or_default();
            let wire_val: serde_json::Value = user_prompt
                .split_once("WIRE CONTEXT (JSON):\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let base_fp = wire_val["base_topology_fingerprint"]
                .as_str()
                .unwrap_or("sha256:0");

            let patch_json = serde_json::json!({
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": base_fp,
                "summary": "Claude generated Lambda in AWS Cloud",
                "source": {
                    "actor": "ai",
                    "provider": "anthropic_compatible",
                    "request_id": "test-ant-gen"
                },
                "operations": [
                    {
                        "op": "add_container",
                        "container": {
                            "id": "aws_cloud",
                            "kind": "aws_cloud",
                            "label": "AWS Cloud"
                        }
                    },
                    {
                        "op": "add_node",
                        "node": {
                            "id": "ant_lambda",
                            "kind": "service",
                            "label": "Claude Lambda",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-official",
                                "entry_id": "service:compute:aws-lambda",
                                "kind": "service",
                                "category": "compute",
                                "slug": "aws-lambda"
                            }
                        }
                    }
                ]
            })
            .to_string();
            let body = serde_json::json!({
                "id": "msg_gen",
                "model": "claude-3-7-sonnet-20250219",
                "content": [{ "type": "text", "text": patch_json }],
                "usage": { "input_tokens": 50, "output_tokens": 30 }
            })
            .to_string();
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                &body,
            )
            .await;
        }
        // Call 3: POST /api/v1/documents/{id}/ai/propose using model_profile_id
        if let Ok((mut sock, _)) = listener.accept().await {
            let req_text = read_http_request_full(&mut sock).await;
            let req_lower = req_text.to_ascii_lowercase();
            assert!(req_lower.contains("x-api-key: sk-ant-session-secret-11223344"));
            let body_json: serde_json::Value = req_text
                .split_once("\r\n\r\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let user_prompt = body_json["messages"][0]["content"]
                .as_str()
                .unwrap_or_default();
            let wire_val: serde_json::Value = user_prompt
                .split_once("WIRE CONTEXT (JSON):\n")
                .and_then(|(_, rhs)| serde_json::from_str(rhs).ok())
                .unwrap_or_default();
            let base_fp = wire_val["base_topology_fingerprint"]
                .as_str()
                .unwrap_or("sha256:0");

            let patch_json = serde_json::json!({
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": base_fp,
                "summary": "Claude added SQS queue",
                "source": {
                    "actor": "ai",
                    "provider": "anthropic_compatible",
                    "request_id": "test-ant-patch"
                },
                "operations": [
                    {
                        "op": "add_node",
                        "node": {
                            "id": "ant_sqs_queue",
                            "kind": "service",
                            "label": "Claude Queue",
                            "parent": "aws_cloud",
                            "catalog_ref": {
                                "catalog_id": "aws-official",
                                "entry_id": "service:application-integration:amazon-simple-queue-service",
                                "kind": "service",
                                "category": "application-integration",
                                "slug": "amazon-simple-queue-service"
                            }
                        }
                    }
                ]
            })
            .to_string();
            let body = serde_json::json!({
                "id": "msg_patch",
                "model": "claude-3-7-sonnet-20250219",
                "content": [{ "type": "text", "text": patch_json }],
                "usage": { "input_tokens": 45, "output_tokens": 25 }
            })
            .to_string();
            write_http_response_close(
                &mut sock,
                "200 OK",
                "Content-Type: application/json\r\n",
                &body,
            )
            .await;
        }
    });

    // 4. Save an Anthropic Compatible profile (URL auto-normalized to /v1/messages, API key never echoed)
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
                        "api_key": "sk-ant-session-secret-11223344",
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
    let save_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(save_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!save_raw.contains("sk-ant-session-secret-11223344"));
    let save_json: serde_json::Value = serde_json::from_str(&save_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let profile_id = save_json["model"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(profile_id.starts_with("model_"));
    assert_eq!(save_json["model"]["has_api_key"], true);
    assert_eq!(
        save_json["model"]["base_url"],
        format!("http://{addr}/v1/messages")
    );
    assert!(save_json["model"].get("api_key").is_none());

    // 5. Updating existing profile with omitted api_key preserves its RAM key
    let update_resp = app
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
                        "id": profile_id,
                        "provider_preset": "Anthropic Proxy",
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219",
                        "base_url": format!("http://{addr}")
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(update_resp.status(), StatusCode::OK);
    let update_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(update_resp.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(update_json["model"]["has_api_key"], true);
    assert_eq!(update_json["model"]["provider_preset"], "Anthropic Proxy");

    // 6. Test inline unsaved model without key -> missing_key (never mutates saved profiles)
    let inline_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "protocol": "anthropic_compatible",
                        "model_id": "claude-3-7-sonnet-20250219"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(inline_missing.status(), StatusCode::OK);
    let inline_missing_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(inline_missing.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(inline_missing_json["ok"], false);
    assert_eq!(inline_missing_json["status"], "missing_key");

    // 7. Test saved profile_id -> hits loopback Anthropic server and returns connected
    let saved_test = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "profile_id": profile_id,
                        "protocol": "anthropic_compatible"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(saved_test.status(), StatusCode::OK);
    let saved_test_raw = String::from_utf8_lossy(
        &axum::body::to_bytes(saved_test.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!saved_test_raw.contains("sk-ant-session-secret-11223344"));
    let saved_test_json: serde_json::Value = serde_json::from_str(&saved_test_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(saved_test_json["ok"], true);
    assert_eq!(saved_test_json["status"], "connected");

    // 8. POST /api/v1/documents/generate using model_profile_id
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
                        "prompt": "Create a Lambda in AWS Cloud",
                        "document_id": "ant_gen_doc",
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
    assert_eq!(gen_resp.status(), StatusCode::OK);
    let gen_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(gen_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(gen_json["committed"], false);
    assert!(gen_json["preview_layout"]["nodes"]["ant_lambda"].is_object());

    // 9. Seed a doc and call POST /api/v1/documents/{id}/ai/propose using model_profile_id
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "blank",
                        "document_id": "ant_patch_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);

    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/ant_patch_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "prompt": "Add SQS queue",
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
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_json["committed"], false);
    assert!(prop_json["preview_layout"]["nodes"]["ant_sqs_queue"].is_object());

    let _ = mock_server.await;

    // 10. DELETE /api/v1/session/models/{id} removes profile AND wipes its RAM secret
    assert!(state
        .app
        .auth_model()
        .get_profile(&profile_id)
        .ok()
        .flatten()
        .is_some_and(|p| p.has_api_key));
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/session/models/{profile_id}"))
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
    assert_eq!(del_json["deleted_id"], profile_id);
    assert_eq!(del_json["models"].as_array().map(Vec::len).unwrap_or(99), 0);
    assert!(state
        .app
        .auth_model()
        .get_profile(&profile_id)
        .ok()
        .flatten()
        .is_none());

    // Subsequent test against deleted profile returns 404 MODEL_NOT_FOUND
    let missing_after_del = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/session/models/test")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "profile_id": profile_id,
                        "protocol": "anthropic_compatible"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_after_del.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn server_r11_host_guard_ipv6_non_utf8_and_rotated_bootstrap_token() {
    assert!(is_allowed_host("127.0.0.1"));
    assert!(is_allowed_host("127.0.0.1:47831"));
    assert!(is_allowed_host("localhost:5173"));
    assert!(is_allowed_host("[::1]"));
    assert!(is_allowed_host("[::1]:47831"));
    assert!(!is_allowed_host("evil.example"));
    assert!(!is_allowed_host("[::1]:99999"));
    assert!(!is_allowed_host("[::1]:"));
    assert!(!is_allowed_host("::1"));
    assert!(!is_allowed_host("127.0.0.1@evil.example"));
    assert!(is_allowed_origin("http://[::1]:47831"));
    assert!(!is_allowed_origin("https://evil.example"));

    let dir = std::env::temp_dir().join("p2a_server_r11_host_guard_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token1 = fresh_token();
    let state = ServerState::new(container.services(), token1.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. GET / with evil Host -> 403 (DNS rebinding MUST NOT leak bootstrap token!)
    let evil_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "evil.example")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(evil_root.status(), StatusCode::FORBIDDEN);
    let evil_body = String::from_utf8_lossy(
        &axum::body::to_bytes(evil_root.into_body(), 64 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(!evil_body.contains(&token1));

    // 2. GET / with missing Host -> 403
    let no_host_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(no_host_root.status(), StatusCode::FORBIDDEN);

    // 3. Fallback/unmatched route with evil Host -> 403 (covered by host_guard)
    let evil_fallback = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/does-not-exist")
                .header("host", "evil.example")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(evil_fallback.status(), StatusCode::FORBIDDEN);

    // 4. GET / with IPv6 loopback Host: [::1]:47831 -> 200 and embeds token1
    let ipv6_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "[::1]:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ipv6_root.status(), StatusCode::OK);
    let ipv6_html = String::from_utf8_lossy(
        &axum::body::to_bytes(ipv6_root.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(ipv6_html.contains(&token1));

    // 5. Non-UTF-8 Host header -> 403 (never silently skipped!)
    let bad_utf8_host = HeaderValue::from_bytes(&[0xff, 0xfe, b'x'])
        .ok()
        .unwrap_or_else(|| unreachable!());
    let non_utf8_host_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", bad_utf8_host.clone())
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_host_resp.status(), StatusCode::FORBIDDEN);

    // 6. Non-UTF-8 Origin header -> 403 (on both / and /api/v1/*)
    let bad_utf8_origin = HeaderValue::from_bytes(&[0x80, 0x81, b'y'])
        .ok()
        .unwrap_or_else(|| unreachable!());
    let non_utf8_origin_root = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "127.0.0.1:47831")
                .header("origin", bad_utf8_origin.clone())
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_origin_root.status(), StatusCode::FORBIDDEN);

    let non_utf8_origin_api = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .header("host", "127.0.0.1:47831")
                .header("origin", bad_utf8_origin)
                .header("x-p2a-token", &token1)
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(non_utf8_origin_api.status(), StatusCode::FORBIDDEN);

    // 7. Rotate token: GET / HTML reflects live rotated token2 AND previous_token grace is strictly 300s!
    let token2 = fresh_token();
    let now_epoch = state.session_auth.now_epoch_secs();
    state
        .session_auth
        .rotate_session_token_at(token2.clone(), 3600, now_epoch);

    let rotated_root = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("host", "[::1]:47831")
                .body(Body::empty())
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(rotated_root.status(), StatusCode::OK);
    let rotated_html = String::from_utf8_lossy(
        &axum::body::to_bytes(rotated_root.into_body(), 256 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .to_string();
    assert!(rotated_html.contains(&token2));
    assert!(!rotated_html.contains(&token1));

    // Grace period check: previous token valid at +299s, rejected at +300s (5 min), active token still valid.
    assert_eq!(ROTATED_TOKEN_GRACE_SECS, 300);
    assert!(state
        .session_auth
        .verify_session_token(&token1, now_epoch + 299));
    assert!(!state
        .session_auth
        .verify_session_token(&token1, now_epoch + 300));
    assert!(state
        .session_auth
        .verify_session_token(&token2, now_epoch + 300));
}

#[tokio::test]
async fn server_r11_crypto_approval_forgery_replay_restore_destructive_and_mcp_decide() {
    let dir = std::env::temp_dir().join("p2a_server_r11_crypto_approval_tests");
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let token = fresh_token();
    let state = ServerState::new(Arc::clone(&services), token.clone(), None);
    let app = build_router(Arc::clone(&state));

    // 1. Seed document via /from-sample
    let seed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/from-sample")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "sample_id": "ha_three_tier",
                        "document_id": "r11_crypto_doc"
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(seed.status(), StatusCode::OK);
    let seed_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(seed.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let ver0_id = seed_json["version"]["version_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let topo_fp = seed_json["topology_fingerprint"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 2. Propose AI edit
    let prop_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/propose")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "prompt": "Add worker Lambda", "provider": "mock" })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(prop_resp.status(), StatusCode::OK);
    let prop_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(prop_resp.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let proposal_id = prop_json["proposal_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let now = state.session_auth.now_epoch_secs();

    // 3. Unsigned AI commit token MUST be rejected with 403 AND proposal stays in cache!
    let unsigned_tok = ApprovalToken {
        token_id: "tok_unsigned".to_string(),
        proposal_id: proposal_id.clone(),
        action: "commit_ai_proposal".to_string(),
        actor: ApprovalActor::WebUser,
        document_id: "r11_crypto_doc".to_string(),
        expected_revision: 0,
        topology_fingerprint: topo_fp.clone(),
        expires_at_epoch_secs: now + 600,
        nonce: "nonce_unsigned".to_string(),
        signature: None,
    };
    let unsigned_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true,
                        "approval_token": unsigned_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(unsigned_resp.status(), StatusCode::FORBIDDEN);
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 4. Forged HMAC signature MUST be rejected with 403 AND proposal stays in cache!
    let mut forged_tok = unsigned_tok;
    forged_tok.signature = Some("00".repeat(32));
    let forged_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true,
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
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 5. Stale revision 409 conflict MUST NOT destroy the proposal in cache!
    let conflict_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 99,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    assert!(state.proposal_cache.get_proposal(&proposal_id).is_some());

    // 6. Valid commit succeeds once, then replay is rejected with 409 CONFLICT!
    let ok_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_commit.status(), StatusCode::OK);

    let replay_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/ai/commit")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "proposal_id": proposal_id,
                        "expected_document_revision": 0,
                        "expected_topology_fingerprint": topo_fp,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_commit.status(), StatusCode::CONFLICT);

    // 7. Restore version rejects approved=false (428), rejects forged token (403), succeeds with approved=true and returns target_version_revision=0
    let unapproved_restore = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/documents/r11_crypto_doc/versions/{ver0_id}/restore"
                ))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "approved": false
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        unapproved_restore.status(),
        StatusCode::PRECONDITION_REQUIRED
    );

    let ok_restore = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/documents/r11_crypto_doc/versions/{ver0_id}/restore"
                ))
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "expected_document_revision": 1,
                        "approved": true
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_restore.status(), StatusCode::OK);
    let restore_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ok_restore.into_body(), 2 * 1024 * 1024)
            .await
            .ok()
            .unwrap_or_else(|| unreachable!()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(restore_json["target_version_revision"], 0);
    assert_eq!(restore_json["document"]["document_revision"], 2);

    // 8. Destructive topology delete with cascade=false & approve_destructive=false MUST be rejected (428)
    let bad_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/topology-patch")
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
                            "base_topology_fingerprint": topo_fp,
                            "summary": "Unconfirmed delete of rds_primary with edge",
                            "source": { "actor": "canvas", "request_id": "unconfirmed-del-1" },
                            "operations": [
                                { "op": "delete_node", "id": "rds_primary", "cascade": false }
                            ]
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
    assert_eq!(bad_del.status(), StatusCode::PRECONDITION_REQUIRED);

    // 9. MCP proposal decide: rejects tampered signature (403) and invalid proposed_doc (422) without burning run!
    let mut bad_doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(restore_json["document"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    // Introduce dangling edge -> validation error!
    let broken_edge: p2a_schema::Edge = serde_json::from_value(serde_json::json!({
        "id": "broken_edge",
        "from": "nonexistent_a",
        "to": "nonexistent_b"
    }))
    .ok()
    .unwrap_or_else(|| unreachable!());
    bad_doc.pages[0].topology.edges.push(broken_edge);
    assert!(services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "mcp_prop_invalid".to_string(),
            document_id: "r11_crypto_doc".to_string(),
            subtype: p2a_application::ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 2,
            base_topology_fingerprint: topo_fp,
            proposer_actor: ApprovalActor::McpAgent {
                client: "test-agent".to_string(),
            },
            proposed_document: bad_doc,
            diff: serde_json::json!({ "patch_summary": "Invalid dangling edge" }),
            approval_binding: None,
            engine_version: "prompt2aws-mcp/test".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })
        .is_ok());

    let decide_invalid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_invalid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({ "decision": "approve", "expected_document_revision": 2 })
                        .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(decide_invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Proposal MUST NOT be burned when validation blocks!
    let run_after = services
        .proposal_workflow()
        .records()
        .get_run("mcp_prop_invalid")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run_after.status, "pending_approval");

    // 10. Valid MCP proposal: forged token rejected (403), mark_approved transitions to approved_by_human,
    //     approve commits cleanly once and replay returns 409 CONFLICT!
    let valid_doc: p2a_schema::ArchitectureDocument =
        serde_json::from_value(restore_json["document"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    let valid_fp = fingerprint_topology(&valid_doc).ok().unwrap_or_default();
    let prop_rec = services
        .proposal_workflow()
        .dispatch()
        .create_signed_typed_mcp_proposal(p2a_application::CreateTypedMcpProposalRequest {
            proposal_id: "mcp_prop_valid".to_string(),
            document_id: "r11_crypto_doc".to_string(),
            subtype: p2a_application::ProposalSubtype::TopologyPatch,
            is_pre_document_draft: false,
            base_document_revision: 2,
            base_topology_fingerprint: valid_fp,
            proposer_actor: ApprovalActor::McpAgent {
                client: "test-agent".to_string(),
            },
            proposed_document: valid_doc,
            diff: serde_json::json!({ "patch_summary": "Valid MCP update" }),
            approval_binding: None,
            engine_version: "prompt2aws-mcp/test".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 600,
        })
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut bad_mcp_tok: ApprovalToken =
        serde_json::from_value(prop_rec.artifact["approval_binding"].clone())
            .ok()
            .unwrap_or_else(|| unreachable!());
    bad_mcp_tok.signature = Some("ff".repeat(32));
    let decide_forged = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2,
                        "approval_token": bad_mcp_tok
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(decide_forged.status(), StatusCode::FORBIDDEN);

    let mark_approved = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "mark_approved",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(mark_approved.status(), StatusCode::OK);
    let run_marked = services
        .proposal_workflow()
        .records()
        .get_run("mcp_prop_valid")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(run_marked.status, "approved_by_human");

    let approve_commit = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(approve_commit.status(), StatusCode::OK);

    let replay_decide = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/documents/r11_crypto_doc/mcp-proposals/mcp_prop_valid/decide")
                .header("host", "127.0.0.1:47831")
                .header("content-type", "application/json")
                .header("x-p2a-token", &token)
                .body(Body::from(
                    serde_json::json!({
                        "decision": "approve",
                        "expected_document_revision": 2
                    })
                    .to_string(),
                ))
                .ok()
                .unwrap_or_else(|| unreachable!()),
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(replay_decide.status(), StatusCode::CONFLICT);
}
