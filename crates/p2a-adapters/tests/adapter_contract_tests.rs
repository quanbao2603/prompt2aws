//! Offline contract tests for OpenAI, Gemini, Ollama, and Mock adapters (`phase-4` §5 4C).

use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::ai::gemini::{build_gemini_request_body, parse_gemini_response_body};
use p2a_adapters::ai::ollama::{build_ollama_request_body, parse_ollama_response_body};
use p2a_adapters::ai::openai::{build_openai_request_body, parse_openai_response_body};
use p2a_adapters::ai::{probe_ai_provider, OpenAiCompatibleAdapter};
use p2a_adapters::{
    classify_http_status, AiHttpConfig, MockAiAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_ports::{
    AiCompletionRequest, AiImageAttachment, AiProviderPort, NeverCancelled, PortErrorCategory,
    SecretKey, SecretStore, SecretString,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn sample_req() -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: "req-contract-1".to_string(),
        model: None,
        system_prompt: "Return JSON".to_string(),
        user_prompt: "Add Lambda".to_string(),
        max_output_tokens: 1024,
        temperature_tenths: 1,
        expect_json: true,
        image_attachments: Vec::new(),
    }
}

#[test]
fn openai_gemini_and_ollama_wire_builders_and_parsers_conform_to_contract() {
    let req = sample_req();

    let oa_body = build_openai_request_body(&req, "gpt-4.1-mini");
    assert_eq!(oa_body["response_format"]["type"], "json_object");
    let oa_resp = parse_openai_response_body(
        r#"{"model":"gpt-4.1-mini","choices":[{"message":{"content":"{\"ok\":true}"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#,
        "req-1",
        "gpt-4.1-mini",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(oa_resp.content, "{\"ok\":true}");
    assert_eq!(oa_resp.usage.total_tokens, Some(15));

    let gem_body = build_gemini_request_body(&req);
    assert_eq!(
        gem_body["generationConfig"]["responseMimeType"],
        "application/json"
    );
    let gem_resp = parse_gemini_response_body(
        r#"{"candidates":[{"content":{"parts":[{"text":"{\"ok\":true}"}]}}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":6,"totalTokenCount":18}}"#,
        "req-2",
        "gemini-2.5-flash",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(gem_resp.content, "{\"ok\":true}");
    assert_eq!(gem_resp.usage.total_tokens, Some(18));

    let ol_body = build_ollama_request_body(&req, "llama3.1:8b");
    assert_eq!(ol_body["format"], "json");
    assert_eq!(ol_body["stream"], false);
    let ol_resp = parse_ollama_response_body(
        r#"{"model":"llama3.1:8b","message":{"content":"{\"ok\":true}"},"prompt_eval_count":20,"eval_count":10}"#,
        "req-3",
        "llama3.1:8b",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(ol_resp.content, "{\"ok\":true}");
    assert_eq!(ol_resp.usage.total_tokens, Some(30));
}

#[test]
fn http_status_classification_separates_retryable_and_redacts_secrets() {
    let e401 = classify_http_status("openai", 401, "invalid key sk-proj-1234567890abcdef123456");
    assert_eq!(e401.category, PortErrorCategory::Auth);
    assert!(!e401.is_retryable());
    assert!(!e401.message.contains("sk-proj-1234567890"));

    let e429 = classify_http_status("openai", 429, "rate limit");
    assert_eq!(e429.category, PortErrorCategory::RateLimited);
    assert!(e429.is_retryable());

    let e503 = classify_http_status("gemini", 503, "backend unavailable");
    assert_eq!(e503.category, PortErrorCategory::Network);
    assert!(e503.is_retryable());

    let e400 = classify_http_status("ollama", 400, "bad request");
    assert_eq!(e400.category, PortErrorCategory::InvalidResponse);
    assert!(!e400.is_retryable());
}

#[tokio::test]
async fn cloud_adapter_blocks_ssrf_and_ollama_enforces_size_limit_and_retries_500() {
    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::openai_api_key(),
        &SecretString::new("sk-test-1234567890abcdef"),
    );

    let ssrf_adapter = OpenAiAdapter::new(store, None, AiHttpConfig::default())
        .ok()
        .unwrap_or_else(|| unreachable!())
        .with_endpoint_and_policy(
            "http://169.254.169.254/latest/meta-data/",
            OutboundNetPolicy::cloud_ai_default(),
        );
    let ssrf_err = ssrf_adapter
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf_err.category, PortErrorCategory::PolicyDenied);

    // Local loopback mock HTTP server verifying retry on 500 -> 200 and response byte cap.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let server_task = tokio::spawn(async move {
        // Request 1: transient 500 (retryable)
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nfail")
                .await;
        }
        // Request 2: valid 200
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"model":"llama3.1:8b","message":{"content":"{\"healed\":true}"}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Request 3: oversized body exceeding max_response_bytes
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let huge = "x".repeat(4096);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                huge.len(),
                huge
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let cfg = AiHttpConfig {
        connect_timeout: Duration::from_secs(5),
        total_timeout: Duration::from_secs(10),
        max_retries: 2,
        max_response_bytes: 1024,
    };
    let ollama = OllamaAdapter::new(Some(format!("http://{addr}/api/chat")), None, cfg)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let ok_resp = ollama
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.content, "{\"healed\":true}");

    let size_err = ollama
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(size_err.category, PortErrorCategory::SizeLimit);

    let _ = server_task.await;

    // Offline deterministic MockAiAdapter smoke check.
    let mock = MockAiAdapter::deterministic_offline();
    let mresp = mock
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(mresp.content.contains("mock_lambda_api"));
}

#[tokio::test]
async fn vision_multimodal_wire_payloads_and_mock_vision_architecture_conform_to_contract() {
    let mut vis_req = sample_req();
    vis_req.image_attachments.push(AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    });

    // 1. OpenAI & OpenAI-compatible multimodal wire payload
    let oa_body = build_openai_request_body(&vis_req, "gpt-4.1-mini");
    let user_content = oa_body["messages"][1]["content"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(user_content.len(), 2);
    assert_eq!(user_content[0]["type"], "text");
    assert_eq!(user_content[1]["type"], "image_url");
    assert!(user_content[1]["image_url"]["url"]
        .as_str()
        .unwrap_or_default()
        .starts_with("data:image/png;base64,iVBORw0KGgo"));

    // 2. Gemini inlineData multimodal wire payload
    let gem_body = build_gemini_request_body(&vis_req);
    let parts = gem_body["contents"][0]["parts"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
    assert!(parts[1]["inlineData"]["data"]
        .as_str()
        .unwrap_or_default()
        .starts_with("iVBORw0KGgo"));

    // 3. MockAiAdapter Vision mode emits deterministic multi-tier AWS stack (CloudFront+S3+ALB+ECS+RDS)
    let mock = MockAiAdapter::deterministic_offline();
    assert!(mock.capabilities().supports_vision);
    let mresp = mock
        .complete_structured(vis_req, &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(mresp.content.contains("vision_cloudfront"));
    assert!(mresp.content.contains("vision_s3"));
    assert!(mresp.content.contains("vision_alb"));
    assert!(mresp.content.contains("vision_ecs"));
    assert!(mresp.content.contains("vision_rds"));
    assert!(mresp.content.contains("vision_vpc"));
}

#[tokio::test]
async fn openai_compatible_adapter_blocks_ssrf_and_probe_classifies_providers_safely() {
    let store = Arc::new(InMemorySecretStore::new());

    // 1. SSRF URLs blocked immediately on OpenAiCompatibleAdapter construction
    for bad in [
        "http://169.254.169.254/latest/meta-data/",
        "http://openrouter.ai/api/v1/chat/completions",
        "https://10.0.0.5/v1/chat/completions",
        "https://metadata.google.internal/v1/chat/completions",
    ] {
        let err = OpenAiCompatibleAdapter::new(
            Arc::clone(&store) as Arc<dyn SecretStore>,
            Some(bad.to_string()),
            None,
            AiHttpConfig::default(),
        )
        .err()
        .unwrap_or_else(|| unreachable!());
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }

    // 2. Probe mock (connected) & missing keys (missing_key) & invalid URL (invalid_url)
    let mock_probe = probe_ai_provider(
        "mock",
        None,
        None,
        None,
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(mock_probe.ok);
    assert_eq!(mock_probe.status, "connected");

    let missing_probe = probe_ai_provider(
        "openai",
        None,
        None,
        None,
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!missing_probe.ok);
    assert_eq!(missing_probe.status, "missing_key");

    let ssrf_probe = probe_ai_provider(
        "openai_compatible",
        None,
        None,
        Some("http://169.254.169.254/v1/chat/completions".to_string()),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!ssrf_probe.ok);
    assert_eq!(ssrf_probe.status, "invalid_url");

    // 3. Local loopback HTTP mock server testing OpenAiCompatibleAdapter, 401 redaction, and Ollama /api/tags
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let server = tokio::spawn(async move {
        // Call 1: OpenAI-compatible 401 with leaked secret in error body (must be redacted!)
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":"bad key sk-proj-99998888777766665555"}"#;
            let resp = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Call 2: OpenAI-compatible 200 OK
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"model":"deepseek-chat","choices":[{"message":{"content":"OK"}}],"usage":{"prompt_tokens":4,"completion_tokens":2,"total_tokens":6}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Call 3: Ollama GET /api/tags 200 OK
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"models":[{"name":"llama3.1:8b"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let _ = store.set_secret(
        &SecretKey::openai_compatible_api_key(),
        &SecretString::new("sk-proj-99998888777766665555"),
    );

    let auth_fail = probe_ai_provider(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!auth_fail.ok);
    assert_eq!(auth_fail.status, "auth_failed");
    assert!(!auth_fail.message.contains("sk-proj-99998888777766665555"));

    let ok_compat = probe_ai_provider(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(ok_compat.ok);
    assert_eq!(ok_compat.status, "connected");

    let ok_ollama = probe_ai_provider(
        "ollama",
        None,
        Some(format!("http://{addr}/api/chat")),
        None,
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(ok_ollama.ok);
    assert_eq!(ok_ollama.status, "connected");
    assert!(ok_ollama.message.contains("1 model"));

    let _ = server.await;
}
