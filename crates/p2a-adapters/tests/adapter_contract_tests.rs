//! Offline contract tests for OpenAI, Gemini, Ollama, and Mock adapters (`phase-4` §5 4C).

use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::ai::gemini::{build_gemini_request_body, parse_gemini_response_body};
use p2a_adapters::ai::ollama::{build_ollama_request_body, parse_ollama_response_body};
use p2a_adapters::ai::openai::{build_openai_request_body, parse_openai_response_body};
use p2a_adapters::{
    classify_http_status, AiHttpConfig, MockAiAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_ports::{
    AiCompletionRequest, AiProviderPort, NeverCancelled, PortErrorCategory, SecretKey, SecretStore,
    SecretString,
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
