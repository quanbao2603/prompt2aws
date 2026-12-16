//! Offline contract tests for OpenAI, Gemini, Ollama, and Mock adapters (`phase-4` §5 4C).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_adapters::ai::gemini::{
    build_gemini_request_body, build_gemini_request_body_for_model, model_supports_gemini_thinking,
    parse_gemini_response_body, validate_gemini_model_id, GEMINI_INVALID_MODEL_ERROR_CODE,
};
use p2a_adapters::ai::ollama::{build_ollama_request_body, parse_ollama_response_body};
use p2a_adapters::ai::openai::{
    build_openai_request_body, is_reasoning_model_family, parse_openai_response_body,
    parse_openai_response_body_with_provider,
};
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
    AiCompletionRequest, AiExecutionHooks, AiImageAttachment, AiProviderPort, AtomicCancelFlag,
    CloudDiscoveryPort, DiscoveryRequest, NeverCancelled, PortErrorCategory, ReasoningEffort,
    SecretKey, SecretReader, SecretString, SecretWriter,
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
        reasoning_effort: None,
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
fn openai_request_body_omits_json_object_response_format_for_deepseek_models() {
    let req = sample_req();

    for non_deepseek in ["gpt-4.1-mini", "anthropic/claude-3.7-sonnet"] {
        let body_default = build_openai_request_body(&req, non_deepseek);
        assert_eq!(
            body_default.get("response_format"),
            Some(&serde_json::json!({ "type": "json_object" })),
            "expected response_format for default model {non_deepseek}"
        );

        let mut override_req = req.clone();
        override_req.model = Some(non_deepseek.to_string());
        let body_override = build_openai_request_body(&override_req, "deepseek-chat");
        assert_eq!(
            body_override.get("response_format"),
            Some(&serde_json::json!({ "type": "json_object" })),
            "expected response_format for override model {non_deepseek}"
        );
    }

    for deepseek_model in [
        "creq/deepseek-v3",
        "deepseek-chat",
        "deepseek/deepseek-r1",
        "DeepSeek-Reasoner",
    ] {
        let body_default = build_openai_request_body(&req, deepseek_model);
        assert!(
            body_default.get("response_format").is_none(),
            "expected response_format omitted for default model {deepseek_model}"
        );

        let mut override_req = req.clone();
        override_req.model = Some(deepseek_model.to_string());
        let body_override = build_openai_request_body(&override_req, "gpt-4.1-mini");
        assert!(
            body_override.get("response_format").is_none(),
            "expected response_format omitted for override model {deepseek_model}"
        );
    }

    let mut no_json_req = req;
    no_json_req.expect_json = false;
    let body_no_json = build_openai_request_body(&no_json_req, "gpt-4.1-mini");
    assert!(
        body_no_json.get("response_format").is_none(),
        "expected response_format omitted when expect_json == false"
    );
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
        &SecretKey::provider_api_key("openai"),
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
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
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
        max_retries: 2,
        max_response_bytes: 1024,
        retry_base_delay: Duration::from_millis(5),
        ..AiHttpConfig::default()
    };
    let ollama = OllamaAdapter::new_with_policy(
        Some(format!("http://{addr}/api/chat")),
        None,
        cfg,
        OutboundNetPolicy::for_loopback_test(addr.port()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    // Default OllamaAdapter policy MUST fail fast on unauthorized loopback ports (e.g., local server 47831).
    let blocked_err = OllamaAdapter::new(
        Some("http://127.0.0.1:47831/api/chat".to_string()),
        None,
        AiHttpConfig::default(),
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(blocked_err.category, PortErrorCategory::PolicyDenied);

    let ok_resp = ollama
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.content, "{\"healed\":true}");

    let size_err = ollama
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(size_err.category, PortErrorCategory::SizeLimit);

    let _ = server_task.await;

    // Offline deterministic MockAiAdapter smoke check.
    let mock = MockAiAdapter::deterministic_offline();
    let mresp = mock
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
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
        &SecretKey::provider_api_key("openai_compatible"),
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
        .complete(
            vis_req.clone(),
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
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
        .complete(vis_req, AiExecutionHooks::default(), &NeverCancelled)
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
            Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        &SecretKey::provider_api_key("openai_compatible"),
        &SecretString::new("sk-proj-99998888777766665555"),
    );

    let test_loopback = OutboundNetPolicy::for_loopback_test(addr.port());
    let auth_fail = probe_ai_provider_with_policy(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr}/v1")),
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
            Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        &SecretKey::provider_api_key("anthropic_compatible"),
        &SecretString::new("sk-ant-test-9999888877776666"),
    );

    let test_loopback = OutboundNetPolicy::for_loopback_test(addr.port());
    let auth_fail = probe_ai_provider_with_policy(
        "anthropic_compatible",
        Some("claude-3-7-sonnet-20250219".to_string()),
        None,
        Some(format!("http://{addr}")),
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
        &SecretKey::provider_api_key("gemini"),
        &SecretString::new("AIzaSyDummyKeyValue1234567890abcdefghijk"),
    );
    let adapter = GeminiAdapter::new(
        Arc::clone(&store) as Arc<dyn SecretReader>,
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
            Arc::clone(&store) as Arc<dyn SecretReader>,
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
            .complete(req, AiExecutionHooks::default(), &NeverCancelled)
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
    for svc in ["vpc", "subnet", "s3", "dynamodb", "sqs", "lambda", "ecs"] {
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
        "ec2",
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
        &SecretKey::provider_api_key("bedrock"),
        &SecretString::new("AKIAIOSFODNN7EXAMPLE:wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
    );
    let adapter = BedrockAdapter::new(
        "us-east-1",
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let caps = adapter.capabilities();
    assert!(!caps.supports_structured_json);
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
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    assert!(!err.is_retryable());
}

fn encode_base64_bytes(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(TABLE[((n >> 6) & 0x3f) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(TABLE[(n & 0x3f) as usize])
        } else {
            '='
        });
    }
    out
}

fn build_compat_test_adapter(
    addr: std::net::SocketAddr,
    api_key: &str,
    cfg: AiHttpConfig,
) -> OpenAiCompatibleAdapter {
    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::provider_api_key("openai-compatible"),
        &SecretString::new(api_key),
    );
    OpenAiCompatibleAdapter::new_with_policy(
        store,
        Some(format!("http://{addr}/v1")),
        Some("deepseek-chat".to_string()),
        cfg,
        OutboundNetPolicy::for_loopback_test(addr.port()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!())
}

#[tokio::test]
async fn http_transport_succeeds_on_fifth_attempt_after_retryable_503_and_stream_drop() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);

    let server = tokio::spawn(async move {
        for _ in 0..5 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let n = hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            match n {
                0 | 2 => {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                        )
                        .await;
                }
                1 => {
                    // Truncated body stream drop must trigger retryable stream error -> continue.
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 120\r\n\r\n{\"truncated\":")
                        .await;
                    let _ = sock.shutdown().await;
                }
                3 => {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlimit",
                        )
                        .await;
                }
                _ => {
                    let body = r#"{"model":"deepseek-chat","choices":[{"message":{"content":"{\"ok\":5}"}}],"usage":{"prompt_tokens":5,"completion_tokens":3,"total_tokens":8}}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            }
        }
    });

    let cfg = AiHttpConfig {
        retry_base_delay: Duration::from_millis(2),
        ..AiHttpConfig::default()
    };
    assert_eq!(cfg.max_retries, 4);
    let adapter = build_compat_test_adapter(addr, "sk-proj-testkey1234567890", cfg);

    let resp = adapter
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.content, "{\"ok\":5}");
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    let _ = server.await;
}

#[tokio::test]
async fn http_transport_fails_cleanly_after_five_attempts_and_stops_early_on_401_400() {
    // 1. 5/5 exhaustion with redacted secret and switch key/model guidance
    let listener_5 = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr_5 = listener_5
        .local_addr()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let hits_5 = Arc::new(AtomicUsize::new(0));
    let hits_5_srv = Arc::clone(&hits_5);
    let srv_5 = tokio::spawn(async move {
        for _ in 0..5 {
            let Ok((mut sock, _)) = listener_5.accept().await else {
                break;
            };
            hits_5_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":"upstream fail sk-proj-leak5555666677778888"}"#;
            let resp = format!(
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    let adapter_5 = build_compat_test_adapter(
        addr_5,
        "sk-proj-leak5555666677778888",
        AiHttpConfig {
            retry_base_delay: Duration::from_millis(2),
            ..AiHttpConfig::default()
        },
    );
    let err_5 = adapter_5
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(hits_5.load(Ordering::SeqCst), 5);
    assert!(
        err_5
            .message
            .contains("failed after 5/5 attempts — please switch API key or model"),
        "unexpected 5/5 error message: {}",
        err_5.message
    );
    assert!(!err_5.message.contains("sk-proj-leak5555666677778888"));
    let _ = srv_5.await;

    // 2. Early non-retryable stop on 401 and 400 (1 request each, no retries, redacted)
    for (status_line, code, secret, expected_hint) in [
        (
            "401 Unauthorized",
            401u16,
            "sk-proj-secret401401401401",
            "API key or model",
        ),
        (
            "400 Bad Request",
            400u16,
            "sk-proj-secret400400400400",
            "switch models",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = format!(r#"{{"error":"rejected {secret}"}}"#);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        let adapter = build_compat_test_adapter(
            addr,
            secret,
            AiHttpConfig {
                retry_base_delay: Duration::from_millis(2),
                ..AiHttpConfig::default()
            },
        );
        let err = adapter
            .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
            .await
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(err.status_code, Some(code));
        assert!(!err.is_retryable());
        assert!(!err.message.contains(secret));
        assert!(err.message.contains(expected_hint));
        assert!(!err.message.contains("failed after"));
        let _ = srv.await;
    }
}

#[tokio::test]
async fn http_transport_honors_retry_after_cancels_mid_backoff_and_keeps_single_attempt_clean() {
    // 1. Honors Retry-After: 1 even when retry_base_delay is 1ms
    let listener_ra = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr_ra = listener_ra
        .local_addr()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let srv_ra = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener_ra.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 4\r\nConnection: close\r\n\r\nwait",
                )
                .await;
        }
        if let Ok((mut sock, _)) = listener_ra.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body =
                r#"{"model":"deepseek-chat","choices":[{"message":{"content":"{\"ok\":true}"}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    let adapter_ra = build_compat_test_adapter(
        addr_ra,
        "sk-proj-retry-after-key",
        AiHttpConfig {
            retry_base_delay: Duration::from_millis(1),
            ..AiHttpConfig::default()
        },
    );
    let started = Instant::now();
    let ok_ra = adapter_ra
        .complete(sample_req(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_ra.content, "{\"ok\":true}");
    assert!(
        started.elapsed() >= Duration::from_millis(850),
        "expected Retry-After: 1 to delay retry, elapsed={:?}",
        started.elapsed()
    );
    let _ = srv_ra.await;

    // 2. Retry-After: 120 (clamped <= 15s) + cooperative cancellation aborts mid-backoff promptly
    let listener_cancel = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr_cancel = listener_cancel
        .local_addr()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let srv_cancel = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener_cancel.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 120\r\nContent-Length: 4\r\nConnection: close\r\n\r\nwait",
                )
                .await;
        }
    });
    let adapter_cancel = build_compat_test_adapter(
        addr_cancel,
        "sk-proj-cancel-test-key",
        AiHttpConfig::default(),
    );
    let cancel_flag = AtomicCancelFlag::new();
    let cancel_trigger = cancel_flag.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_trigger.cancel();
    });
    let cancel_started = Instant::now();
    let cancel_err = adapter_cancel
        .complete(sample_req(), AiExecutionHooks::default(), &cancel_flag)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cancel_err.category, PortErrorCategory::Cancelled);
    assert!(
        cancel_started.elapsed() < Duration::from_secs(2),
        "cancellation should abort mid-backoff promptly, elapsed={:?}",
        cancel_started.elapsed()
    );
    let _ = srv_cancel.await;

    // 3. Single-attempt probe / get_bounded (attempts == 1) must NOT emit "1/1 attempts — please switch API key or model"
    let listener_probe = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr_probe = listener_probe
        .local_addr()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let probe_hits = Arc::new(AtomicUsize::new(0));
    let probe_hits_srv = Arc::clone(&probe_hits);
    let srv_probe = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut sock, _)) = listener_probe.accept().await else {
                break;
            };
            probe_hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown",
                )
                .await;
        }
    });
    let probe_store = Arc::new(InMemorySecretStore::new());
    let _ = probe_store.set_secret(
        &SecretKey::provider_api_key("openai_compatible"),
        &SecretString::new("sk-proj-probe-test-key"),
    );
    let policy = OutboundNetPolicy::for_loopback_test(addr_probe.port());
    let compat_probe = probe_ai_provider_with_policy(
        "openai_compatible",
        Some("deepseek-chat".to_string()),
        None,
        Some(format!("http://{addr_probe}/v1")),
        None,
        Arc::clone(&probe_store) as Arc<dyn SecretReader>,
        Some(policy.clone()),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!compat_probe.ok);
    assert!(!compat_probe.message.contains("1/1 attempts"));
    assert!(!compat_probe
        .message
        .contains("please switch API key or model"));

    let ollama_probe = probe_ai_provider_with_policy(
        "ollama",
        None,
        Some(format!("http://{addr_probe}/api/chat")),
        None,
        None,
        probe_store,
        Some(policy),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(!ollama_probe.ok);
    assert!(!ollama_probe.message.contains("1/1 attempts"));
    assert!(!ollama_probe
        .message
        .contains("please switch API key or model"));
    assert_eq!(probe_hits.load(Ordering::SeqCst), 2);
    let _ = srv_probe.await;
}

#[ignore = "requires live API credentials via env"]
#[tokio::test]
async fn live_preflight_ping_15_png() -> Result<(), String> {
    let api_key = match std::env::var("P2A_OPENAI_COMPATIBLE_API_KEY") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => return Err("missing P2A_OPENAI_COMPATIBLE_API_KEY env var".to_string()),
    };
    let base_url = match std::env::var("P2A_PREFLIGHT_BASE_URL") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => return Err("missing P2A_PREFLIGHT_BASE_URL env var".to_string()),
    };
    let model = match std::env::var("P2A_PREFLIGHT_MODEL") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => return Err("missing P2A_PREFLIGHT_MODEL env var".to_string()),
    };

    let img_path = std::env::var("P2A_PREFLIGHT_IMAGE")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let rel = Path::new("fixtures/vision-benchmark/images/15.png");
            if rel.exists() {
                rel.to_path_buf()
            } else {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/vision-benchmark/images/15.png")
            }
        });
    let png_bytes = match std::fs::read(&img_path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return Err(format!(
                "failed reading preflight image {}: {e}",
                img_path.display()
            ))
        }
    };
    let b64 = encode_base64_bytes(&png_bytes);

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::provider_api_key("openai_compatible"),
        &SecretString::new(api_key),
    );
    let adapter = match OpenAiCompatibleAdapter::new(
        store,
        Some(base_url),
        Some(model),
        AiHttpConfig::default(),
    ) {
        Ok(a) => a,
        Err(e) => return Err(format!("preflight adapter construction failed: {e}")),
    };

    let req = AiCompletionRequest {
        request_id: "b3-0-preflight-15".to_string(),
        model: None,
        system_prompt: "You are an AWS architecture extractor. Return strictly valid JSON (TopologyPatch v1) listing every service, actor, and directed edge visible in the diagram.".to_string(),
        user_prompt: "Extract the AWS architecture from this diagram as JSON with nodes and edges.".to_string(),
        max_output_tokens: 2048,
        temperature_tenths: 0,
        expect_json: true,
        image_attachments: vec![AiImageAttachment {
            mime_type: "image/png".to_string(),
            base64_data: b64,
        }],
        reasoning_effort: None,
    };
    let resp = match adapter
        .complete(req, AiExecutionHooks::default(), &NeverCancelled)
        .await
    {
        Ok(r) => r,
        Err(e) => return Err(format!("preflight ping failed: {e}")),
    };
    eprintln!(
        "PREFLIGHT_OK model={} tokens={:?}",
        resp.model_id, resp.usage.total_tokens
    );
    let trimmed = resp.content.trim();
    let json_text = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let parsed: serde_json::Value = match serde_json::from_str(json_text) {
        Ok(v) => v,
        Err(e) => return Err(format!("preflight JSON parse failed: {e}")),
    };
    assert!(parsed.is_object());
    let lower = json_text.to_ascii_lowercase();
    for expected in ["users", "s3", "lambda", "dynamodb", "iam"] {
        assert!(
            lower.contains(expected),
            "preflight JSON missing '{expected}'"
        );
    }
    assert!(
        lower.contains("api gateway")
            || lower.contains("api_gateway")
            || lower.contains("apigateway"),
        "preflight JSON missing API Gateway"
    );
    Ok(())
}

#[test]
fn openai_parser_fails_fast_with_clear_error_on_empty_content_and_reasoning_exhaustion() {
    let length_exhausted = serde_json::json!({
        "model": "creq/deepseek-r1",
        "choices": [{
            "finish_reason": "length",
            "message": {
                "content": "",
                "reasoning_content": "Thinking step 1... running out of tokens before writing JSON."
            }
        }],
        "usage": { "prompt_tokens": 17000, "completion_tokens": 16384, "total_tokens": 33384 }
    })
    .to_string();
    let err1 = parse_openai_response_body_with_provider(
        "openai_compatible",
        &length_exhausted,
        "req-empty-1",
        "creq/deepseek-r1",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err1.category, PortErrorCategory::InvalidResponse);
    assert!(!err1.is_retryable());
    assert!(
        err1.message.contains("reasoning_content"),
        "{}",
        err1.message
    );
    assert!(
        err1.message.contains("finish_reason=length"),
        "{}",
        err1.message
    );
    assert!(err1.message.contains("16384"), "{}", err1.message);
    assert!(err1.message.contains("non-thinking"), "{}", err1.message);

    let null_with_reasoning = serde_json::json!({
        "model": "creq/deepseek-thinking",
        "choices": [{
            "finish_reason": "stop",
            "message": {
                "content": null,
                "reasoning": "Only reasoning field populated."
            }
        }],
        "usage": { "prompt_tokens": 100, "completion_tokens": 50, "total_tokens": 150 }
    })
    .to_string();
    let err2 = parse_openai_response_body_with_provider(
        "openai_compatible",
        &null_with_reasoning,
        "req-empty-2",
        "creq/deepseek-thinking",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err2.category, PortErrorCategory::InvalidResponse);
    assert!(!err2.is_retryable());
    assert!(
        err2.message.contains("reasoning_content"),
        "{}",
        err2.message
    );

    let whitespace_only = serde_json::json!({
        "model": "gpt-4.1-mini",
        "choices": [{
            "finish_reason": "stop",
            "message": { "content": "   \n\t  " }
        }],
        "usage": { "prompt_tokens": 50, "completion_tokens": 4, "total_tokens": 54 }
    })
    .to_string();
    let err3 = parse_openai_response_body_with_provider(
        "openai",
        &whitespace_only,
        "req-empty-3",
        "gpt-4.1-mini",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err3.category, PortErrorCategory::InvalidResponse);
    assert!(!err3.is_retryable());
    assert!(
        err3.message.contains("empty message.content"),
        "{}",
        err3.message
    );

    let missing_content = serde_json::json!({
        "model": "gpt-4.1-mini",
        "choices": [{ "finish_reason": "stop", "message": {} }]
    })
    .to_string();
    let err4 = parse_openai_response_body_with_provider(
        "openai",
        &missing_content,
        "req-empty-4",
        "gpt-4.1-mini",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err4.category, PortErrorCategory::InvalidResponse);
    assert!(
        err4.message.contains("missing choices[0].message.content"),
        "{}",
        err4.message
    );

    let content_with_reasoning = serde_json::json!({
        "model": "creq/deepseek-r1",
        "choices": [{
            "finish_reason": "stop",
            "message": {
                "content": "{\"ok\":true}",
                "reasoning_content": "Internal reasoning trace."
            }
        }],
        "usage": { "prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120 }
    })
    .to_string();
    let ok_resp = parse_openai_response_body_with_provider(
        "openai_compatible",
        &content_with_reasoning,
        "req-ok-reasoning",
        "creq/deepseek-r1",
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_resp.content, "{\"ok\":true}");
}

#[test]
fn openai_request_builder_handles_reasoning_effort_max_completion_tokens_and_temperature() {
    assert!(is_reasoning_model_family("o1"));
    assert!(is_reasoning_model_family("o3-mini"));
    assert!(is_reasoning_model_family("openai/o4-mini"));
    assert!(is_reasoning_model_family("gpt-5"));
    assert!(is_reasoning_model_family("openai/gpt-5-mini"));
    assert!(!is_reasoning_model_family("gpt-4.1-mini"));
    assert!(!is_reasoning_model_family("deepseek-v4.1-flash-req"));

    assert!(is_reasoning_model_family("o1-preview"));
    assert!(is_reasoning_model_family("o3"));

    // 1. Standard gpt-4.1-mini with Auto effort -> max_tokens, temperature, no reasoning_effort
    let mut std_req = sample_req();
    std_req.reasoning_effort = Some(ReasoningEffort::Auto);
    let std_body = build_openai_request_body(&std_req, "gpt-4.1-mini");
    assert_eq!(std_body["max_tokens"], 1024);
    assert!(std_body.get("max_completion_tokens").is_none());
    assert!(std_body.get("temperature").is_some());
    assert!(std_body.get("reasoning_effort").is_none());

    // 2. o3-mini / openai/o4-mini -> max_completion_tokens, omits temperature, emits reasoning_effort
    let mut o3_req = sample_req();
    o3_req.model = Some("openai/o4-mini".to_string());
    o3_req.max_output_tokens = 12_000;
    o3_req.reasoning_effort = Some(ReasoningEffort::Medium);
    let o3_body = build_openai_request_body(&o3_req, "gpt-4.1-mini");
    assert_eq!(o3_body["max_completion_tokens"], 12_000);
    assert!(o3_body.get("max_tokens").is_none());
    assert!(o3_body.get("temperature").is_none());
    assert_eq!(o3_body["reasoning_effort"], "medium");

    // 3. gpt-5 -> max_completion_tokens, omits temperature, emits reasoning_effort
    let mut gpt5_req = sample_req();
    gpt5_req.model = Some("gpt-5".to_string());
    gpt5_req.max_output_tokens = 8192;
    gpt5_req.reasoning_effort = Some(ReasoningEffort::Low);
    let gpt5_body = build_openai_request_body(&gpt5_req, "gpt-4.1-mini");
    assert_eq!(gpt5_body["max_completion_tokens"], 8192);
    assert!(gpt5_body.get("max_tokens").is_none());
    assert!(gpt5_body.get("temperature").is_none());
    assert_eq!(gpt5_body["reasoning_effort"], "low");

    // 4. deepseek-v4.1-flash-req with reasoning_effort=None -> max_tokens, reasoning_effort="none", no response_format
    let mut ds_req = sample_req();
    ds_req.model = Some("deepseek-v4.1-flash-req".to_string());
    ds_req.reasoning_effort = Some(ReasoningEffort::None);
    let ds_body = build_openai_request_body(&ds_req, "gpt-4.1-mini");
    assert_eq!(ds_body["max_tokens"], 1024);
    assert_eq!(ds_body["reasoning_effort"], "none");
    assert!(ds_body.get("response_format").is_none());

    // 5. Exhaustion error suggests Model Profile controls
    let length_exhausted = serde_json::json!({
        "model": "deepseek-v4.1-flash-req",
        "choices": [{
            "finish_reason": "length",
            "message": { "content": "", "reasoning_content": "thinking..." }
        }],
        "usage": { "completion_tokens": 4096 }
    })
    .to_string();
    let err = parse_openai_response_body_with_provider(
        "openai_compatible",
        &length_exhausted,
        "req-ds",
        "deepseek-v4.1-flash-req",
    )
    .err()
    .unwrap_or_else(|| unreachable!());
    assert!(err.message.contains("reasoning_effort"), "{}", err.message);
    assert!(err.message.contains("max_output_tokens"), "{}", err.message);
    assert!(err.message.contains("Model Profile"), "{}", err.message);
}

#[test]
fn gemini_request_builder_maps_max_output_tokens_and_clamped_thinking_budget() {
    assert!(model_supports_gemini_thinking("gemini-2.5-flash"));
    assert!(model_supports_gemini_thinking("gemini-2.5-pro"));
    assert!(!model_supports_gemini_thinking("gemini-2.0-flash"));

    // 1. gemini-2.5-flash + max_output_tokens=8192 + High -> thinkingBudget clamped to 8192 - 512 = 7680
    let mut g25_high = sample_req();
    g25_high.model = Some("gemini-2.5-flash".to_string());
    g25_high.max_output_tokens = 8192;
    g25_high.reasoning_effort = Some(ReasoningEffort::High);
    let body_high = build_gemini_request_body_for_model(&g25_high, "gemini-2.5-flash");
    assert_eq!(body_high["generationConfig"]["maxOutputTokens"], 8192);
    assert_eq!(
        body_high["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        7680
    );

    // 2. gemini-2.5-flash + max_output_tokens=16384 + High -> un-clamped 8192
    g25_high.max_output_tokens = 16_384;
    let body_large = build_gemini_request_body_for_model(&g25_high, "gemini-2.5-flash");
    assert_eq!(body_large["generationConfig"]["maxOutputTokens"], 16_384);
    assert_eq!(
        body_large["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        8192
    );

    // 3. gemini-2.5-flash + None -> thinkingBudget: 0
    let mut g25_none = sample_req();
    g25_none.model = None;
    g25_none.max_output_tokens = 4096;
    g25_none.reasoning_effort = Some(ReasoningEffort::None);
    let body_none = build_gemini_request_body_for_model(&g25_none, "gemini-2.5-flash");
    assert_eq!(body_none["generationConfig"]["maxOutputTokens"], 4096);
    assert_eq!(
        body_none["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );

    // 4. gemini-2.5-flash + small max_output_tokens=512 + Low -> clamped safely to 0
    let mut g25_small = sample_req();
    g25_small.model = Some("gemini-2.5-flash".to_string());
    g25_small.max_output_tokens = 512;
    g25_small.reasoning_effort = Some(ReasoningEffort::Low);
    let body_small = build_gemini_request_body_for_model(&g25_small, "gemini-2.5-flash");
    assert_eq!(body_small["generationConfig"]["maxOutputTokens"], 512);
    assert_eq!(
        body_small["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );

    // 5. gemini-2.5-flash + Auto -> omits thinkingConfig, preserves maxOutputTokens
    let mut g25_auto = sample_req();
    g25_auto.max_output_tokens = 4096;
    g25_auto.reasoning_effort = Some(ReasoningEffort::Auto);
    let body_auto = build_gemini_request_body_for_model(&g25_auto, "gemini-2.5-flash");
    assert_eq!(body_auto["generationConfig"]["maxOutputTokens"], 4096);
    assert!(body_auto["generationConfig"]
        .get("thinkingConfig")
        .is_none());

    // 6. gemini-2.0-flash + High -> omits thinkingConfig, still sends maxOutputTokens
    let mut g20 = sample_req();
    g20.model = Some("gemini-2.0-flash".to_string());
    g20.max_output_tokens = 4096;
    g20.reasoning_effort = Some(ReasoningEffort::High);
    let body_g20 = build_gemini_request_body_for_model(&g20, "gemini-2.0-flash");
    assert_eq!(body_g20["generationConfig"]["maxOutputTokens"], 4096);
    assert!(body_g20["generationConfig"].get("thinkingConfig").is_none());
}
