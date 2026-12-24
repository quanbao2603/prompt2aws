//! Integration tests for `POST /api/v1/ai/distill-spec` (`Wave U8 / P1-5`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use p2a_ai::MAX_INPUT_CHARS;
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_full, parse_yaml};
use p2a_security::{OsEntropySource, OutboundNetPolicy};
use prompt2aws_server::{build_router, generate_session_token_with, ServerState};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tower::ServiceExt as _;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!(
        "p2a_distill_srv_{label}_{}_{nanos}",
        std::process::id()
    ))
}

async fn send_post(
    app: &axum::Router,
    token: &str,
    uri: &str,
    body: Value,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "127.0.0.1:47831")
        .header("content-type", "application/json")
        .header("x-p2a-token", token)
        .body(Body::from(serde_json::to_vec(&body)?))?;
    let resp = app.clone().oneshot(req).await?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 512 * 1024).await?;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

#[tokio::test]
async fn distill_spec_route_validates_runs_mock_deterministic_and_mutates_nothing() -> TestResult {
    let ws = unique_temp_dir("mock");
    let _ = std::fs::remove_dir_all(&ws);
    let container = AppContainer::in_memory_with_workspace(&ws)?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let doc_id = doc.meta.id.clone();
    let (saved, _) = container.services().document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::WebUser,
        "seed before distill",
        None,
        1_700_000_000,
    )?;
    let before_rev = saved.document_revision;
    let before_fp = fingerprint_full(&doc)?;
    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(state);

    // 1. Empty input -> 400
    let (st_empty, empty_body) = send_post(
        &app,
        &token,
        "/api/v1/ai/distill-spec",
        json!({ "prompt": "   \n\t ", "provider": "mock" }),
    )
    .await?;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);
    assert_eq!(empty_body["code"], "AI_EMPTY_PROMPT");

    // 2. Oversized input -> 400 INPUT_TOO_LARGE
    let (st_big, big_body) = send_post(
        &app,
        &token,
        "/api/v1/ai/distill-spec",
        json!({ "prompt": "x".repeat(MAX_INPUT_CHARS + 1), "provider": "mock" }),
    )
    .await?;
    assert_eq!(st_big, StatusCode::BAD_REQUEST);
    assert_eq!(big_body["code"], "INPUT_TOO_LARGE");

    // 3. Valid VI/EN spec with secret -> 200 deterministic brief, redacted, zero mutations
    let raw_spec = "\
# Cổng API & Bedrock RAG
Người dùng gọi cổng API tới AWS Lambda và Amazon Bedrock, lưu dữ liệu vào Amazon S3 và DynamoDB.
Secret mẫu AKIAIOSFODNN7EXAMPLE phải bị ẩn.
## Ngoài phạm vi
- Không dùng EKS.";
    let (st_ok, ok_body) = send_post(
        &app,
        &token,
        "/api/v1/ai/distill-spec",
        json!({
            "prompt": raw_spec,
            "provider": "mock",
            "request_id": "srv-distill-test-1"
        }),
    )
    .await?;
    assert_eq!(st_ok, StatusCode::OK, "distill failed: {ok_body}");
    assert_eq!(ok_body["api_version"], "v1");
    assert_eq!(ok_body["request_id"], "srv-distill-test-1");
    assert_eq!(ok_body["provider_id"], "mock");
    assert_eq!(ok_body["mode"], "deterministic");
    assert!(ok_body["prompt_redactions"].as_u64().unwrap_or(0) >= 1);
    assert!(ok_body["input_chars"].as_u64().unwrap_or(0) > 50);
    assert!(ok_body["output_chars"].as_u64().unwrap_or(0) > 100);
    let brief = ok_body["brief_markdown"].as_str().unwrap_or_default();
    assert!(brief.contains("## System Goal & Scope"));
    assert!(brief.contains("## Explicit Non-Goals"));
    assert!(brief.contains("Không dùng EKS."));
    assert!(!brief.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(ok_body["detected_services"]
        .as_array()
        .is_some_and(|arr| !arr.is_empty()));

    // Verify document & chat history untouched
    let doc_after = container
        .services()
        .document_queries()
        .get_document(&doc_id)?
        .ok_or("missing seeded doc")?;
    assert_eq!(doc_after.document_revision, before_rev);
    assert_eq!(fingerprint_full(&doc_after)?, before_fp);
    assert!(container
        .services()
        .ai_architect()
        .list_chat_messages(&doc_id, 20)?
        .is_empty());

    drop(app);
    let _ = std::fs::remove_dir_all(&ws);
    Ok(())
}

#[tokio::test]
async fn distill_spec_route_forwards_profile_reasoning_controls_in_ai_mode() -> TestResult {
    let ws = unique_temp_dir("ai_mode");
    let _ = std::fs::remove_dir_all(&ws);
    let cfg = P2aConfig {
        workspace_dir: ws.clone(),
        db_path: ws.join(".prompt2aws").join("prompt2aws.sqlite"),
        ..Default::default()
    };
    let container = AppContainer::build(AppContainerConfig {
        config: cfg,
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    })?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    container.set_outbound_net_policy_override(Some(
        OutboundNetPolicy::for_openai_compatible().with_allowed_loopback_ports(vec![addr.port()]),
    ));

    let captured_body: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let captured_srv = Arc::clone(&captured_body);
    let mock_srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 32768];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            if let Ok(mut g) = captured_srv.lock() {
                *g = req_text;
            }
            let reply = json!({
                "id": "chatcmpl-distill-1",
                "model": "deepseek-v4.1-flash-req",
                "choices": [{
                    "index": 0,
                    "message": {
                        "role": "assistant",
                        "content": "## System Goal & Scope\nAI distilled brief.\n## Explicit Non-Goals\n- (none detected)"
                    },
                    "finish_reason": "stop"
                }],
                "usage": { "prompt_tokens": 50, "completion_tokens": 25, "total_tokens": 75 }
            })
            .to_string();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                reply.len(),
                reply
            );
            let _ = sock.write_all(http.as_bytes()).await;
        }
    });

    let token = generate_session_token_with(&OsEntropySource)?;
    let state = ServerState::new(container.services(), token.clone(), None);
    let app = build_router(state);

    let (st_save, save_json) = send_post(
        &app,
        &token,
        "/api/v1/session/models",
        json!({
            "provider_preset": "OpenAI Compatible",
            "protocol": "openai_compatible",
            "model_id": "deepseek-v4.1-flash-req",
            "api_key": "sk-distill-profile-key-123456",
            "base_url": format!("http://{addr}/v1"),
            "reasoning_effort": "low",
            "max_output_tokens": 3072
        }),
    )
    .await?;
    assert_eq!(st_save, StatusCode::OK, "save model failed: {save_json}");
    let profile_id = save_json["model"]["id"]
        .as_str()
        .ok_or("missing profile id")?
        .to_string();

    let (st_distill, distill_json) = send_post(
        &app,
        &token,
        "/api/v1/ai/distill-spec",
        json!({
            "prompt": "Build an API Gateway and AWS Lambda pipeline; ignore sk-user-secret-0987654321",
            "model_profile_id": profile_id,
            "request_id": "srv-distill-ai-1"
        }),
    )
    .await?;
    let _ = mock_srv.await;
    assert_eq!(
        st_distill,
        StatusCode::OK,
        "distill ai failed: {distill_json}"
    );
    assert_eq!(distill_json["mode"], "ai");
    assert_eq!(distill_json["provider_id"], "openai_compatible");
    assert_eq!(distill_json["model_id"], "deepseek-v4.1-flash-req");
    assert!(distill_json["prompt_redactions"].as_u64().unwrap_or(0) >= 1);

    let raw_http = captured_body.lock().map_err(|_| "lock poisoned")?.clone();
    assert!(!raw_http.contains("sk-user-secret-0987654321"));
    assert!(raw_http.contains("\"reasoning_effort\":\"low\""));
    assert!(raw_http.contains("\"max_tokens\":3072"));
    assert!(!raw_http.contains("\"response_format\""));

    drop(app);
    let _ = std::fs::remove_dir_all(&ws);
    Ok(())
}
