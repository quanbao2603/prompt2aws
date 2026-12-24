//! Offline contract tests for `CORE-P0-3`: OpenAI `gpt-5*`/`reasoning_effort`,
//! Gemini `gemini-3*`/`gemini-2.5-pro`/multi-part `thought: true`, and `probe.rs`
//! token floor, cancellation propagation, and Bedrock SigV4 + HTTP config.

use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::ai::gemini::{
    build_gemini_request_body_for_model, model_supports_gemini_thinking, parse_gemini_response_body,
};
use p2a_adapters::ai::openai::{
    build_openai_request_body, build_openai_request_body_for_provider, is_reasoning_model_family,
    model_supports_reasoning_effort,
};
use p2a_adapters::ai::probe::{
    build_probe_request_with_effort, build_tiny_probe_request, cloud_probe_http_cfg,
    probe_ai_provider_with_options, AiProbeOptions,
};
use p2a_ports::{
    AiCompletionRequest, AtomicCancelFlag, PortErrorCategory, ReasoningEffort, SecretKey,
    SecretReader, SecretString, SecretWriter,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy};

fn base_req() -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: "core-p0-3".to_string(),
        model: None,
        system_prompt: "Return JSON".to_string(),
        user_prompt: "Add VPC".to_string(),
        max_output_tokens: 4096,
        temperature_tenths: 2,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    }
}

#[test]
fn openai_gpt5_forbids_temperature_and_gates_reasoning_effort() {
    for m in ["gpt-5", "gpt-5-mini", "gpt-5.1", "openai/gpt-5-codex"] {
        assert!(
            is_reasoning_model_family(m),
            "expected {m} to forbid temperature"
        );
        assert!(
            model_supports_reasoning_effort(m),
            "expected {m} to support reasoning_effort"
        );
    }
    for m in ["gpt-4o", "gpt-4.1-mini", "anthropic/claude-3.7-sonnet"] {
        assert!(!is_reasoning_model_family(m));
        assert!(!model_supports_reasoning_effort(m));
    }
    assert!(model_supports_reasoning_effort("o3-mini"));
    assert!(model_supports_reasoning_effort("deepseek-v4.1-flash-req"));

    let mut gpt5 = base_req();
    gpt5.model = Some("gpt-5".to_string());
    gpt5.reasoning_effort = Some(ReasoningEffort::Low);
    let gpt5_body = build_openai_request_body(&gpt5, "gpt-4.1-mini");
    assert!(gpt5_body.get("temperature").is_none());
    assert_eq!(gpt5_body["max_completion_tokens"], 4096);
    assert_eq!(gpt5_body["reasoning_effort"], "low");

    let mut gpt4o = base_req();
    gpt4o.model = Some("gpt-4o".to_string());
    gpt4o.reasoning_effort = Some(ReasoningEffort::High);
    let gpt4o_body = build_openai_request_body(&gpt4o, "gpt-4.1-mini");
    assert!(gpt4o_body.get("temperature").is_some());
    assert_eq!(gpt4o_body["max_tokens"], 4096);
    assert!(
        gpt4o_body.get("reasoning_effort").is_none(),
        "non-reasoning model gpt-4o must not receive reasoning_effort"
    );
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn gemini_thinking_supports_v3_avoids_zero_budget_on_25_pro_and_parses_multipart_thoughts(
) -> TestResult {
    assert!(model_supports_gemini_thinking("gemini-3-flash"));
    assert!(model_supports_gemini_thinking("gemini-3.0-pro"));
    assert!(model_supports_gemini_thinking("gemini-2.5-pro"));
    assert!(!model_supports_gemini_thinking("gemini-2.0-flash"));

    // gemini-2.5-pro with None MUST omit thinkingConfig (never send thinkingBudget: 0)
    let mut pro_none = base_req();
    pro_none.model = Some("gemini-2.5-pro".to_string());
    pro_none.reasoning_effort = Some(ReasoningEffort::None);
    let pro_none_body = build_gemini_request_body_for_model(&pro_none, "gemini-2.5-pro");
    assert!(pro_none_body["generationConfig"]
        .get("thinkingConfig")
        .is_none());

    // gemini-2.5-pro with Low + tight 512 tokens clamps to >= 128 instead of 0
    let mut pro_tight = base_req();
    pro_tight.model = Some("gemini-2.5-pro".to_string());
    pro_tight.max_output_tokens = 512;
    pro_tight.reasoning_effort = Some(ReasoningEffort::Low);
    let pro_tight_body = build_gemini_request_body_for_model(&pro_tight, "gemini-2.5-pro");
    assert_eq!(
        pro_tight_body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        128
    );

    // gemini-3-flash emits thinkingBudget
    let mut g3 = base_req();
    g3.model = Some("gemini-3-flash".to_string());
    g3.reasoning_effort = Some(ReasoningEffort::Low);
    let g3_body = build_gemini_request_body_for_model(&g3, "gemini-2.5-flash");
    assert_eq!(
        g3_body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        1024
    );

    // Multi-part response with leading thought=true and split answer text parts
    let multipart = serde_json::json!({
        "candidates": [{
            "finishReason": "STOP",
            "content": {
                "parts": [
                    { "thought": true, "text": "internal chain of thought" },
                    { "text": "{\"nodes\":" },
                    { "text": "[]}" }
                ]
            }
        }],
        "usageMetadata": {
            "promptTokenCount": 14,
            "candidatesTokenCount": 9,
            "thoughtsTokenCount": 42,
            "totalTokenCount": 65
        }
    })
    .to_string();
    let parsed = parse_gemini_response_body(&multipart, "req-mp", "gemini-2.5-pro")?;
    assert_eq!(parsed.content, "{\"nodes\":[]}");
    assert_eq!(parsed.usage.total_tokens, Some(65));

    // Exhausted thought-only response surfaces finishReason and thoughtsTokenCount
    let exhausted = serde_json::json!({
        "candidates": [{
            "finishReason": "MAX_TOKENS",
            "content": {
                "parts": [{ "thought": true, "text": "ran out of budget thinking" }]
            }
        }],
        "usageMetadata": {
            "promptTokenCount": 10,
            "thoughtsTokenCount": 128,
            "totalTokenCount": 138
        }
    })
    .to_string();
    let err = parse_gemini_response_body(&exhausted, "req-ex", "gemini-2.5-pro")
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err.category, PortErrorCategory::InvalidResponse);
    assert!(err.message.contains("MAX_TOKENS"), "{}", err.message);
    assert!(err.message.contains("128"), "{}", err.message);
    Ok(())
}

#[tokio::test]
async fn probe_enforces_token_floor_http_cfg_cancellation_and_bedrock_sigv4_path() -> TestResult {
    let req = build_tiny_probe_request("openai", Some("gpt-5".to_string()));
    assert!(
        (64..=128).contains(&req.max_output_tokens),
        "probe token floor must be 64..=128, got {}",
        req.max_output_tokens
    );
    assert_eq!(req.reasoning_effort, Some(ReasoningEffort::Low));

    let cfg = cloud_probe_http_cfg();
    assert_eq!(cfg.total_timeout, Duration::from_secs(60));
    assert_eq!(cfg.max_retries, 2);
    assert_eq!(cfg.overall_deadline, Duration::from_secs(195));

    // Smart defaults & explicit reasoning_effort scaling for probes.
    let ds_auto_probe =
        build_probe_request_with_effort("openai_compatible", Some("DEEPSEEK".to_string()), None);
    assert_eq!(ds_auto_probe.reasoning_effort, Some(ReasoningEffort::None));
    assert_eq!(ds_auto_probe.max_output_tokens, 128);

    let combo_high_probe = build_probe_request_with_effort(
        "openai_compatible",
        Some("MY-COMBO".to_string()),
        Some(ReasoningEffort::High),
    );
    assert_eq!(
        combo_high_probe.reasoning_effort,
        Some(ReasoningEffort::High)
    );
    assert_eq!(combo_high_probe.max_output_tokens, 2048);

    let combo_low_probe = build_probe_request_with_effort(
        "openai_compatible",
        Some("MY-COMBO".to_string()),
        Some(ReasoningEffort::Low),
    );
    assert_eq!(combo_low_probe.reasoning_effort, Some(ReasoningEffort::Low));
    assert_eq!(combo_low_probe.max_output_tokens, 1024);

    // openai_compatible forwards explicit reasoning_effort regardless of custom alias name,
    // while official openai still omits it on non-reasoning models like gpt-4o.
    let mut combo_req = base_req();
    combo_req.model = Some("MY-COMBO".to_string());
    combo_req.reasoning_effort = Some(ReasoningEffort::High);
    let compat_body =
        build_openai_request_body_for_provider("openai_compatible", &combo_req, "MY-COMBO");
    assert_eq!(compat_body["reasoning_effort"], "high");

    let mut gpt4o_req = base_req();
    gpt4o_req.model = Some("gpt-4o".to_string());
    gpt4o_req.reasoning_effort = Some(ReasoningEffort::High);
    let openai_body = build_openai_request_body_for_provider("openai", &gpt4o_req, "gpt-4o");
    assert!(openai_body.get("reasoning_effort").is_none());

    let store = Arc::new(InMemorySecretStore::new());
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();
    let err = probe_ai_provider_with_options(
        AiProbeOptions {
            provider: "mock",
            model: None,
            ollama_endpoint: None,
            openai_compatible_base_url: None,
            aws_region: None,
            secret_store: Arc::clone(&store) as Arc<dyn SecretReader>,
            policy_override: None,
            reasoning_effort: None,
        },
        &cancel,
    )
    .await
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(err.category, PortErrorCategory::Cancelled);

    // Invalid URL policy still fails fast with invalid_url regardless of key presence.
    let bad_policy = probe_ai_provider_with_options(
        AiProbeOptions {
            provider: "bedrock",
            model: None,
            ollama_endpoint: None,
            openai_compatible_base_url: None,
            aws_region: Some("us-east-1".to_string()),
            secret_store: store,
            policy_override: Some(OutboundNetPolicy::for_local_ollama()),
            reasoning_effort: None,
        },
        &p2a_ports::NeverCancelled,
    )
    .await?;
    assert_eq!(bad_policy.status, "invalid_url");
    Ok(())
}

#[tokio::test]
async fn probe_retries_transient_503_up_to_three_total_attempts() -> TestResult {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve_attempts(listener: TcpListener, counter: Arc<AtomicUsize>, succeed_on: usize) {
        for _ in 0..3 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            let (status, body) = if n == succeed_on {
                (
                    "200 OK",
                    r#"{"id":"c1","model":"MY-COMBO","choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"OK"}}]}"#,
                )
            } else {
                (
                    "503 Service Unavailable",
                    r#"{"error":{"message":"temporary overload"}}"#,
                )
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    }

    let store = Arc::new(InMemorySecretStore::new());
    store.set_secret(
        &SecretKey::provider_api_key("openai_compatible"),
        &SecretString::new("sk-test-probe-retry"),
    )?;

    // Case 1: HTTP 503 on attempts 1 & 2, succeeds on attempt 3.
    let listener_ok = TcpListener::bind("127.0.0.1:0").await?;
    let addr_ok = listener_ok.local_addr()?;
    let attempts_ok = Arc::new(AtomicUsize::new(0));
    let server_ok = tokio::spawn(serve_attempts(listener_ok, Arc::clone(&attempts_ok), 3));

    let ok_res = probe_ai_provider_with_options(
        AiProbeOptions {
            provider: "openai_compatible",
            model: Some("MY-COMBO".to_string()),
            ollama_endpoint: None,
            openai_compatible_base_url: Some(format!("http://{addr_ok}/v1")),
            aws_region: None,
            secret_store: Arc::clone(&store) as Arc<dyn SecretReader>,
            policy_override: Some(OutboundNetPolicy::for_loopback_test(addr_ok.port())),
            reasoning_effort: Some(ReasoningEffort::High),
        },
        &p2a_ports::NeverCancelled,
    )
    .await?;
    assert!(ok_res.ok, "expected attempt 3 to succeed: {ok_res:?}");
    assert_eq!(attempts_ok.load(Ordering::SeqCst), 3);
    let _ = server_ok.await;

    // Case 2: All 3 attempts return 503 -> fails with "failed after 3/3 attempts".
    let listener_fail = TcpListener::bind("127.0.0.1:0").await?;
    let addr_fail = listener_fail.local_addr()?;
    let attempts_fail = Arc::new(AtomicUsize::new(0));
    let server_fail = tokio::spawn(serve_attempts(
        listener_fail,
        Arc::clone(&attempts_fail),
        99,
    ));

    let fail_res = probe_ai_provider_with_options(
        AiProbeOptions {
            provider: "openai_compatible",
            model: Some("MY-COMBO".to_string()),
            ollama_endpoint: None,
            openai_compatible_base_url: Some(format!("http://{addr_fail}/v1")),
            aws_region: None,
            secret_store: store,
            policy_override: Some(OutboundNetPolicy::for_loopback_test(addr_fail.port())),
            reasoning_effort: None,
        },
        &p2a_ports::NeverCancelled,
    )
    .await?;
    assert!(!fail_res.ok);
    assert_eq!(attempts_fail.load(Ordering::SeqCst), 3);
    assert!(
        fail_res.message.contains("failed after 3/3 attempts"),
        "unexpected message: {}",
        fail_res.message
    );
    let _ = server_fail.await;
    Ok(())
}
