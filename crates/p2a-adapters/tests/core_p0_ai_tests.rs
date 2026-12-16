//! Offline contract tests for `CORE-P0-3`: OpenAI `gpt-5*`/`reasoning_effort`,
//! Gemini `gemini-3*`/`gemini-2.5-pro`/multi-part `thought: true`, and `probe.rs`
//! token floor, cancellation propagation, and Bedrock SigV4 + HTTP config.

use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::ai::gemini::{
    build_gemini_request_body_for_model, model_supports_gemini_thinking, parse_gemini_response_body,
};
use p2a_adapters::ai::openai::{
    build_openai_request_body, is_reasoning_model_family, model_supports_reasoning_effort,
};
use p2a_adapters::ai::probe::{
    build_tiny_probe_request, cloud_probe_http_cfg, probe_ai_provider_with_options, AiProbeOptions,
};
use p2a_ports::{
    AiCompletionRequest, AtomicCancelFlag, PortErrorCategory, ReasoningEffort, SecretReader,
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
    assert_eq!(cfg.total_timeout, Duration::from_secs(10));
    assert_eq!(cfg.max_retries, 0);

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
        },
        &p2a_ports::NeverCancelled,
    )
    .await?;
    assert_eq!(bad_policy.status, "invalid_url");
    Ok(())
}
