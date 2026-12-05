//! Offline contract tests for OpenAI, Gemini, Ollama, and Mock adapters (`phase-4` §5 4C).

use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::ai::gemini::{
    build_gemini_request_body, parse_gemini_response_body, validate_gemini_model_id,
    GEMINI_INVALID_MODEL_ERROR_CODE,
};
use p2a_adapters::ai::ollama::{build_ollama_request_body, parse_ollama_response_body};
use p2a_adapters::ai::openai::{build_openai_request_body, parse_openai_response_body};
use p2a_adapters::ai::probe::probe_ai_provider_with_policy;
use p2a_adapters::ai::{
    build_anthropic_request_body, normalize_anthropic_endpoint,
    normalize_openai_compatible_endpoint, parse_anthropic_response_body, probe_ai_provider,
    AnthropicCompatibleAdapter, OpenAiCompatibleAdapter,
};
use p2a_adapters::{
    classify_http_status, ministack_capabilities, AiHttpConfig, GeminiAdapter,
    MiniStackDiscoveryAdapter, MockAiAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_ports::{
    AiCompletionRequest, AiImageAttachment, AiProviderPort, CloudDiscoveryPort, DiscoveryRequest,
    NeverCancelled, PortErrorCategory, SecretKey, SecretStore, SecretString,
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
        .unwrap_or_else(|| unreachable!())
        .with_policy(OutboundNetPolicy::for_loopback_test(addr.port()));

    // Default OllamaAdapter policy MUST block unauthorized loopback ports (e.g., local server 47831).
    let blocked_ollama = OllamaAdapter::new(
        Some("http://127.0.0.1:47831/api/chat".to_string()),
        None,
        AiHttpConfig::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let blocked_err = blocked_ollama
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(blocked_err.category, PortErrorCategory::PolicyDenied);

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

    // 1. OpenAI & OpenAI-compatible multimodal wire payload (must request detail="high")
    let oa_body = build_openai_request_body(&vis_req, "gpt-4.1-mini");
    let user_content = oa_body["messages"][1]["content"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(user_content.len(), 2);
    assert_eq!(user_content[0]["type"], "text");
    assert_eq!(user_content[1]["type"], "image_url");
    assert_eq!(user_content[1]["image_url"]["detail"], "high");
    assert!(user_content[1]["image_url"]["url"]
        .as_str()
        .unwrap_or_default()
        .starts_with("data:image/png;base64,iVBORw0KGgo"));

    // 1b. Verify OpenAiCompatibleAdapter emits `"detail":"high"` over the wire for Vision requests
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let vision_server = tokio::spawn(async move {
        let mut captured = String::new();
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            captured = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = r#"{"model":"gpt-4o","choices":[{"message":{"content":"{\"ok\":true}"}}],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        captured
    });
    let compat_store = Arc::new(InMemorySecretStore::new());
    let _ = compat_store.set_secret(
        &SecretKey::openai_compatible_api_key(),
        &SecretString::new("sk-compat-vision-test-key"),
    );
    let compat_adapter = OpenAiCompatibleAdapter::new_with_policy(
        compat_store,
        Some(format!("http://{addr}/v1")),
        Some("gpt-4o".to_string()),
        AiHttpConfig::default(),
        OutboundNetPolicy::for_loopback_test(addr.port()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let compat_resp = compat_adapter
        .complete_structured(vis_req.clone(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(compat_resp.content, "{\"ok\":true}");
    let captured_req = vision_server.await.unwrap_or_default();
    assert!(
        captured_req.contains(r#""detail":"high""#),
        "OpenAiCompatibleAdapter must emit detail=high for Vision payloads: {captured_req}"
    );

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

    // 1. SSRF URLs (including default loopback!) blocked immediately on OpenAiCompatibleAdapter construction
    for bad in [
        "http://169.254.169.254/latest/meta-data/",
        "http://127.0.0.1:47831/v1",
        "http://localhost:47831/v1",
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

    // Default probe_ai_provider MUST reject loopback on openai_compatible and non-11434 on ollama!
    let loopback_compat_probe = probe_ai_provider(
        "openai_compatible",
        None,
        None,
        Some("http://127.0.0.1:47831/v1".to_string()),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!loopback_compat_probe.ok);
    assert_eq!(loopback_compat_probe.status, "invalid_url");

    let wrong_port_ollama_probe = probe_ai_provider(
        "ollama",
        None,
        Some("http://127.0.0.1:47831/api/chat".to_string()),
        None,
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!wrong_port_ollama_probe.ok);
    assert_eq!(wrong_port_ollama_probe.status, "invalid_url");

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

    let test_loopback = OutboundNetPolicy::for_loopback_test(addr.port());
    let auth_fail = probe_ai_provider_with_policy(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some(test_loopback.clone()),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!auth_fail.ok);
    assert_eq!(auth_fail.status, "auth_failed");
    assert!(!auth_fail.message.contains("sk-proj-99998888777766665555"));

    let ok_compat = probe_ai_provider_with_policy(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some(test_loopback.clone()),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(ok_compat.ok);
    assert_eq!(ok_compat.status, "connected");

    let ok_ollama = probe_ai_provider_with_policy(
        "ollama",
        None,
        Some(format!("http://{addr}/api/chat")),
        None,
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some(test_loopback),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(ok_ollama.ok);
    assert_eq!(ok_ollama.status, "connected");
    assert!(ok_ollama.message.contains("1 model"));

    let _ = server.await;
}

#[test]
fn anthropic_compatible_endpoint_normalization_wire_vision_and_response_parser() {
    // 1. Anthropic base URL normalization
    assert_eq!(
        normalize_anthropic_endpoint(""),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://api.anthropic.com"),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://api.anthropic.com/"),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://proxy.example.com/v1"),
        "https://proxy.example.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://proxy.example.com/v1/"),
        "https://proxy.example.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://proxy.example.com/v1/messages"),
        "https://proxy.example.com/v1/messages"
    );
    assert_eq!(
        normalize_anthropic_endpoint("https://proxy.example.com/anthropic"),
        "https://proxy.example.com/anthropic/v1/messages"
    );

    // 2. OpenAI-compatible base URL normalization
    assert_eq!(
        normalize_openai_compatible_endpoint("https://openrouter.ai/api/v1"),
        "https://openrouter.ai/api/v1/chat/completions"
    );
    assert_eq!(
        normalize_openai_compatible_endpoint("https://api.deepseek.com/v1/chat/completions"),
        "https://api.deepseek.com/v1/chat/completions"
    );
    assert_eq!(
        normalize_openai_compatible_endpoint("https://api.deepseek.com"),
        "https://api.deepseek.com/v1/chat/completions"
    );

    // 3. Plain-text Anthropic request body
    let req = sample_req();
    let plain_body = build_anthropic_request_body(&req, "claude-3-7-sonnet-20250219");
    assert_eq!(plain_body["model"], "claude-3-7-sonnet-20250219");
    assert_eq!(plain_body["max_tokens"], 1024);
    assert_eq!(plain_body["system"], "Return JSON");
    assert_eq!(plain_body["messages"][0]["role"], "user");
    assert_eq!(plain_body["messages"][0]["content"], "Add Lambda");

    // 4. Multimodal Vision Anthropic request body (images before text)
    let mut vis_req = sample_req();
    vis_req.image_attachments.push(AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUg==".to_string(),
    });
    let vis_body = build_anthropic_request_body(&vis_req, "claude-3-7-sonnet-20250219");
    let content_arr = vis_body["messages"][0]["content"]
        .as_array()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(content_arr.len(), 2);
    assert_eq!(content_arr[0]["type"], "image");
    assert_eq!(content_arr[0]["source"]["type"], "base64");
    assert_eq!(content_arr[0]["source"]["media_type"], "image/png");
    assert_eq!(content_arr[0]["source"]["data"], "iVBORw0KGgoAAAANSUhEUg==");
    assert_eq!(content_arr[1]["type"], "text");
    assert_eq!(content_arr[1]["text"], "Add Lambda");

    // 5. Response parser joins text blocks, ignores non-text blocks, parses token usage
    let parsed = parse_anthropic_response_body(
        r#"{"id":"msg_1","model":"claude-3-7-sonnet-20250219","content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"{\"ok\":"},{"type":"text","text":"true}"}],"usage":{"input_tokens":42,"output_tokens":18}}"#,
        "req-ant-1",
        "fallback-model",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(parsed.provider_id, "anthropic_compatible");
    assert_eq!(parsed.model_id, "claude-3-7-sonnet-20250219");
    assert_eq!(parsed.content, "{\"ok\":true}");
    assert_eq!(parsed.usage.input_tokens, Some(42));
    assert_eq!(parsed.usage.output_tokens, Some(18));
    assert_eq!(parsed.usage.total_tokens, Some(60));

    let missing_text = parse_anthropic_response_body(
        r#"{"content":[{"type":"thinking","thinking":"only thinking"}]}"#,
        "req-ant-2",
        "fallback",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(missing_text.category, PortErrorCategory::InvalidResponse);
}

#[tokio::test]
async fn anthropic_compatible_adapter_ssrf_headers_probe_and_secret_redaction() {
    let store = Arc::new(InMemorySecretStore::new());

    // 1. SSRF URLs (including loopback by default!) blocked immediately
    for bad in [
        "http://169.254.169.254/v1/messages",
        "http://127.0.0.1:47831/v1",
        "http://api.anthropic.com/v1/messages",
        "https://10.0.0.5/v1/messages",
        "https://metadata.google.internal/v1/messages",
    ] {
        let err = AnthropicCompatibleAdapter::new(
            Arc::clone(&store) as Arc<dyn SecretStore>,
            Some(bad.to_string()),
            None,
            AiHttpConfig::default(),
        )
        .err()
        .unwrap_or_else(|| unreachable!());
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }

    // 2. Probe missing_key and invalid_url
    let ssrf_probe = probe_ai_provider(
        "anthropic_compatible",
        None,
        None,
        Some("http://169.254.169.254/v1".to_string()),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!ssrf_probe.ok);
    assert_eq!(ssrf_probe.status, "invalid_url");

    let missing_probe = probe_ai_provider(
        "anthropic_compatible",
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

    // 3. Loopback HTTP mock verifying x-api-key, anthropic-version, /v1/messages path, 401 redaction, and 200 OK
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    let server = tokio::spawn(async move {
        // Request 1: 401 with leaked key in response body
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(req_text.starts_with("post /v1/messages "));
            assert!(req_text.contains("x-api-key: sk-ant-test-9999888877776666"));
            assert!(req_text.contains("anthropic-version: 2023-06-01"));
            let body = r#"{"error":{"message":"invalid x-api-key sk-ant-test-9999888877776666"}}"#;
            let resp = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Request 2: 200 OK valid Anthropic Messages payload
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(req_text.starts_with("post /v1/messages "));
            assert!(req_text.contains("x-api-key: sk-ant-test-9999888877776666"));
            assert!(req_text.contains("anthropic-version: 2023-06-01"));
            let body = r#"{"id":"msg_ok","model":"claude-3-7-sonnet-20250219","content":[{"type":"text","text":"OK"}],"usage":{"input_tokens":5,"output_tokens":2}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let _ = store.set_secret(
        &SecretKey::anthropic_compatible_api_key(),
        &SecretString::new("sk-ant-test-9999888877776666"),
    );

    let test_loopback = OutboundNetPolicy::for_loopback_test(addr.port());
    let auth_fail = probe_ai_provider_with_policy(
        "anthropic_compatible",
        Some("claude-3-7-sonnet-20250219".to_string()),
        None,
        Some(format!("http://{addr}")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some(test_loopback.clone()),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!auth_fail.ok);
    assert_eq!(auth_fail.status, "auth_failed");
    assert!(!auth_fail.message.contains("sk-ant-test-9999888877776666"));

    let ok_probe = probe_ai_provider_with_policy(
        "anthropic_compatible",
        Some("claude-3-7-sonnet-20250219".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some(test_loopback),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(ok_probe.ok);
    assert_eq!(ok_probe.status, "connected");
    assert!(ok_probe.message.contains("claude-3-7-sonnet-20250219"));

    let _ = server.await;
}

#[tokio::test]
async fn gemini_rejects_path_injection_query_fragment_and_whitespace_in_model_name() {
    for valid in [
        "gemini-2.5-flash",
        "gemini-2.0-pro_exp.1",
        "models_v2-beta.0",
    ] {
        assert!(
            validate_gemini_model_id(valid).is_ok(),
            "valid Gemini model '{valid}' should be accepted"
        );
    }

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::gemini_api_key(),
        &SecretString::new("AIzaSyDummyKeyValue1234567890abcdefghijk"),
    );
    let adapter = GeminiAdapter::new(
        Arc::clone(&store) as Arc<dyn SecretStore>,
        Some("gemini-2.5-flash".to_string()),
        AiHttpConfig::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    for hostile in [
        "",
        ".",
        "..",
        "../v1/other",
        "gemini-2.5-flash?key=exfil",
        "gemini-2.5-flash#fragment",
        "models/gemini-2.5-flash",
        "gemini 2.5 flash",
        "gemini\nheader",
        "foo..bar",
    ] {
        // 1. Direct validator check
        let v_err = validate_gemini_model_id(hostile)
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(v_err.code, GEMINI_INVALID_MODEL_ERROR_CODE);
        assert!(!v_err.is_retryable());

        // 2. Constructor rejects hostile default_model
        let ctor_err = GeminiAdapter::new(
            Arc::clone(&store) as Arc<dyn SecretStore>,
            Some(hostile.to_string()),
            AiHttpConfig::default(),
        )
        .err()
        .unwrap_or_else(|| unreachable!());
        assert_eq!(ctor_err.code, GEMINI_INVALID_MODEL_ERROR_CODE);
        assert!(!ctor_err.is_retryable());

        // 3. Per-request override rejects hostile model before any network I/O
        let mut req = sample_req();
        req.model = Some(hostile.to_string());
        let call_err = adapter
            .complete_structured(req, &NeverCancelled)
            .await
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(call_err.code, GEMINI_INVALID_MODEL_ERROR_CODE);
        assert!(!call_err.is_retryable());
    }
}

#[tokio::test]
async fn ministack_reports_truthful_capabilities_and_blocks_ssrf() {
    let caps = ministack_capabilities();
    assert!(!caps.is_empty());
    for svc in [
        "vpc", "subnet", "ec2", "s3", "dynamodb", "sqs", "lambda", "ecs",
    ] {
        let matrix = caps.get(svc).unwrap_or_else(|| unreachable!());
        assert!(
            matrix.can_discover,
            "ministack must report can_discover=true for supported '{svc}'"
        );
        assert!(matrix.supports_local);
        assert!(!matrix.can_read_logs);
        assert!(!matrix.can_deploy);
        assert!(!matrix.can_destroy);
        assert!(!matrix.can_price);
    }
    for svc in [
        "sns",
        "cloudfront",
        "aurora",
        "neptune",
        "fargate",
        "alb",
        "rds",
    ] {
        let matrix = caps.get(svc).unwrap_or_else(|| unreachable!());
        assert!(
            !matrix.can_discover,
            "ministack must truthfully report can_discover=false for '{svc}'"
        );
        assert!(!matrix.can_deploy);
        assert!(!matrix.can_destroy);
    }

    // SSRF endpoint is rejected with PolicyDenied before any network I/O.
    let ssrf_mini = MiniStackDiscoveryAdapter::new("http://169.254.169.254/latest/meta-data/");
    let ssrf_err = ssrf_mini
        .discover(DiscoveryRequest::default(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf_err.category, PortErrorCategory::PolicyDenied);
}

#[cfg(feature = "bedrock")]
#[tokio::test]
async fn bedrock_adapter_reports_live_capabilities_validates_models_and_blocks_ssrf() {
    use p2a_adapters::ai::bedrock::{
        build_bedrock_converse_request_body, parse_bedrock_converse_response_body,
        validate_bedrock_model_id, BEDROCK_INVALID_MODEL_ERROR_CODE,
    };
    use p2a_adapters::BedrockAdapter;

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::bedrock_api_key(),
        &SecretString::new("AKIAIOSFODNN7EXAMPLE:wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
    );
    let adapter = BedrockAdapter::new(
        "us-east-1",
        None,
        Arc::clone(&store) as Arc<dyn SecretStore>,
    );
    let caps = adapter.capabilities();
    assert!(caps.supports_structured_json);
    assert!(caps.supports_vision);
    assert!(caps.supports_tool_calls);
    assert_eq!(caps.data_residency, "aws-bedrock:us-east-1");

    // Model ID injection protection
    assert!(validate_bedrock_model_id("anthropic.claude-3-7-sonnet-20250219-v1:0").is_ok());
    for bad_model in ["", "..", "../other", "model?x=1", "model#frag", "bad model"] {
        let err = validate_bedrock_model_id(bad_model)
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(err.code, BEDROCK_INVALID_MODEL_ERROR_CODE);
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
        assert!(!err.is_retryable());
    }

    // Request/response wire builders
    let mut req = sample_req();
    req.image_attachments.push(AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgo=".to_string(),
    });
    let body = build_bedrock_converse_request_body(&req)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(body["messages"][0]["content"][0]["image"]["format"], "png");
    assert_eq!(
        body["messages"][0]["content"][0]["image"]["source"]["bytes"],
        "iVBORw0KGgo="
    );
    let parsed = parse_bedrock_converse_response_body(
        r#"{"output":{"message":{"content":[{"text":"{\"ok\":true}"}]}},"usage":{"inputTokens":11,"outputTokens":7,"totalTokens":18}}"#,
        "req-b1",
        "anthropic.claude-3-7-sonnet-20250219-v1:0",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(parsed.content, "{\"ok\":true}");
    assert_eq!(parsed.usage.total_tokens, Some(18));

    // SSRF endpoint override is blocked before any network I/O
    let ssrf_adapter = adapter.with_endpoint_override("http://169.254.169.254/latest/meta-data/");
    let err = ssrf_adapter
        .complete_structured(sample_req(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    assert!(!err.is_retryable());
}
