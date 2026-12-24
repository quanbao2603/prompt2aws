//! LSP contract tests across all `AiProviderPort` adapters (`S1-3`).

use std::sync::{Arc, Mutex};

use p2a_adapters::ai::{
    AiHttpConfig, AnthropicCompatibleAdapter, GeminiAdapter, MockAiAdapter, OllamaAdapter,
    OpenAiAdapter, OpenAiCompatibleAdapter,
};
use p2a_ports::{
    AiCompletionRequest, AiDeltaSink, AiExecutionHooks, AiImageAttachment, AiProviderCapabilities,
    AiProviderPort, AiRetryAttemptEvent, AiRetryObserver, NetworkState, NeverCancelled, PortError,
    PortErrorCategory, SecretKey, SecretReader, SecretString, SecretWriter,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct RecordingObserver(Mutex<Vec<AiRetryAttemptEvent>>);

impl RecordingObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Vec::new())))
    }

    fn events(&self) -> Vec<AiRetryAttemptEvent> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl AiRetryObserver for RecordingObserver {
    fn on_retry(&self, event: &AiRetryAttemptEvent) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event.clone());
    }
}

struct RecordingDeltas(Mutex<Vec<String>>);

impl RecordingDeltas {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Vec::new())))
    }

    fn joined(&self) -> String {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).concat()
    }

    fn count(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl AiDeltaSink for RecordingDeltas {
    fn on_delta(&self, delta: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(delta.to_string());
    }
}

fn secret_store_all() -> Arc<dyn SecretReader> {
    let store = Arc::new(InMemorySecretStore::new());
    for prov in [
        "openai",
        "openai_compatible",
        "anthropic_compatible",
        "gemini",
        "bedrock",
    ] {
        let _ = store.set_secret(
            &SecretKey::provider_api_key(prov),
            &SecretString::new("AKIAIOSFODNN7EXAMPLE:dummy-secret-token-value"),
        );
    }
    store
}

fn invalid_image_request(mime_type: &str, base64_data: &str) -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: "req-img-invalid".to_string(),
        model: None,
        system_prompt: "Return JSON".to_string(),
        user_prompt: "Analyze".to_string(),
        max_output_tokens: 256,
        temperature_tenths: 0,
        expect_json: true,
        image_attachments: vec![AiImageAttachment {
            mime_type: mime_type.to_string(),
            base64_data: base64_data.to_string(),
        }],
        reasoning_effort: None,
    }
}

#[tokio::test]
async fn all_multimodal_adapters_validate_and_reject_invalid_images_before_egress() -> TestResult {
    let store = secret_store_all();
    let deny_all = OutboundNetPolicy::for_loopback_test(1);

    let mut adapters: Vec<Box<dyn AiProviderPort>> = vec![
        Box::new(
            OpenAiAdapter::new(Arc::clone(&store), None, AiHttpConfig::default())?
                .with_policy(deny_all.clone()),
        ),
        Box::new(OpenAiCompatibleAdapter::new_with_policy(
            Arc::clone(&store),
            Some("http://127.0.0.1:1/v1".to_string()),
            Some("gpt-4o".to_string()),
            AiHttpConfig::default(),
            deny_all.clone(),
        )?),
        Box::new(AnthropicCompatibleAdapter::new_with_policy(
            Arc::clone(&store),
            Some("http://127.0.0.1:1/v1/messages".to_string()),
            Some("claude-3-7-sonnet-20250219".to_string()),
            AiHttpConfig::default(),
            deny_all.clone(),
        )?),
        Box::new(
            GeminiAdapter::new(Arc::clone(&store), None, AiHttpConfig::default())?
                .with_policy(deny_all.clone()),
        ),
        Box::new(OllamaAdapter::new_with_policy(
            Some("http://127.0.0.1:1/api/chat".to_string()),
            Some("llava:latest".to_string()),
            AiHttpConfig::default(),
            deny_all.clone(),
        )?),
        Box::new(MockAiAdapter::deterministic_offline()),
    ];

    #[cfg(feature = "bedrock")]
    {
        adapters.push(Box::new(
            p2a_adapters::BedrockAdapter::new("us-east-1", None, Arc::clone(&store))?
                .with_net_policy(deny_all),
        ));
    }

    for adapter in &adapters {
        for (mime, data, expected_cat) in [
            ("image/gif", "R0lGODlh", PortErrorCategory::InvalidInput),
            (
                "image/png",
                "data:image/png;base64,iVBORw0KGgo=",
                PortErrorCategory::InvalidInput,
            ),
            (
                "image/png",
                "not!valid*b64",
                PortErrorCategory::InvalidInput,
            ),
            ("image/png", "   ", PortErrorCategory::InvalidInput),
        ] {
            let err = adapter
                .complete(
                    invalid_image_request(mime, data),
                    AiExecutionHooks::default(),
                    &NeverCancelled,
                )
                .await
                .err()
                .ok_or_else(|| {
                    format!(
                        "{} should reject invalid image ({mime})",
                        adapter.provider_id()
                    )
                })?;
            assert_eq!(
                err.category,
                expected_cat,
                "adapter '{}' returned wrong error category for ({mime}): {err}",
                adapter.provider_id()
            );
        }
    }

    // Ollama text-only default model (`llama3.1:8b`) must reject valid image with NotSupported.
    let text_ollama = OllamaAdapter::new(
        None,
        Some("llama3.1:8b".to_string()),
        AiHttpConfig::default(),
    )?;
    let unsupported_err = text_ollama
        .complete(
            invalid_image_request(" IMAGE/PNG ", " iVBORw0KGgo= "),
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected text-only Ollama model to reject image attachment")?;
    assert_eq!(unsupported_err.category, PortErrorCategory::NotSupported);

    Ok(())
}

#[test]
fn adapters_report_truthful_model_and_profile_capabilities() -> TestResult {
    let store = secret_store_all();

    // 1. Ollama: text-only vs vision models
    let ol_text = OllamaAdapter::new(
        None,
        Some("llama3.1:8b".to_string()),
        AiHttpConfig::default(),
    )?;
    assert!(!ol_text.capabilities().supports_vision);
    assert!(ol_text.capabilities().supports_structured_json);

    for vis_model in ["llava:13b", "llama3.2-vision", "qwen2.5vl:7b", "gemma3:12b"] {
        let ol_vis =
            OllamaAdapter::new(None, Some(vis_model.to_string()), AiHttpConfig::default())?;
        assert!(
            ol_vis.capabilities().supports_vision,
            "expected {vis_model} to support vision"
        );
    }
    let ol_custom = OllamaAdapter::new(
        None,
        Some("custom-alias".to_string()),
        AiHttpConfig::default(),
    )?
    .with_vision_support(true);
    assert!(ol_custom.capabilities().supports_vision);

    // 2. OpenAiCompatibleAdapter: model-accurate capabilities + profile override
    let ds = OpenAiCompatibleAdapter::new(
        Arc::clone(&store),
        Some("https://api.deepseek.com/v1".to_string()),
        Some("deepseek-chat".to_string()),
        AiHttpConfig::default(),
    )?;
    let ds_caps = ds.capabilities();
    assert!(!ds_caps.supports_structured_json);
    assert!(!ds_caps.supports_vision);
    assert!(!ds_caps.supports_tool_calls);

    let groq_llama = OpenAiCompatibleAdapter::new(
        Arc::clone(&store),
        Some("https://api.groq.com/openai/v1".to_string()),
        Some("llama-3.3-70b-versatile".to_string()),
        AiHttpConfig::default(),
    )?;
    assert!(groq_llama.capabilities().supports_structured_json);
    assert!(!groq_llama.capabilities().supports_vision);

    let custom_caps = AiProviderCapabilities {
        provider_id: "openai_compatible".to_string(),
        model_id: "custom-multimodal-gw".to_string(),
        supports_structured_json: true,
        supports_vision: true,
        supports_tool_calls: true,
        supports_streaming: true,
        max_context_bytes: 128 * 1024,
        max_output_tokens: 8192,
        network_state: NetworkState::OnlineRequired,
        data_residency: "eu-gateway".to_string(),
    };
    let overridden = OpenAiCompatibleAdapter::new(
        Arc::clone(&store),
        Some("https://openrouter.ai/api/v1".to_string()),
        Some("custom-multimodal-gw".to_string()),
        AiHttpConfig::default(),
    )?
    .with_capabilities(custom_caps.clone());
    assert_eq!(overridden.capabilities(), custom_caps);

    // 3. AnthropicCompatibleAdapter: honest supports_structured_json=false & model vision check
    let ant = AnthropicCompatibleAdapter::new(
        Arc::clone(&store),
        None,
        Some("claude-3-7-sonnet-20250219".to_string()),
        AiHttpConfig::default(),
    )?;
    let ant_caps = ant.capabilities();
    assert!(!ant_caps.supports_structured_json);
    assert!(ant_caps.supports_vision);
    assert!(!ant_caps.supports_tool_calls);

    let ant_legacy = AnthropicCompatibleAdapter::new(
        Arc::clone(&store),
        None,
        Some("claude-2.1".to_string()),
        AiHttpConfig::default(),
    )?;
    assert!(!ant_legacy.capabilities().supports_vision);

    // 4. OpenAiAdapter: vision model accuracy
    let oa_mini = OpenAiAdapter::new(
        Arc::clone(&store),
        Some("o3-mini".to_string()),
        AiHttpConfig::default(),
    )?;
    assert!(!oa_mini.capabilities().supports_vision);
    assert!(oa_mini.capabilities().supports_structured_json);

    let oa_41 = OpenAiAdapter::new(
        Arc::clone(&store),
        Some("gpt-4.1-mini".to_string()),
        AiHttpConfig::default(),
    )?;
    assert!(oa_41.capabilities().supports_vision);

    // 5. BedrockAdapter: honest supports_structured_json=false & model-accurate vision
    #[cfg(feature = "bedrock")]
    {
        let br_claude = p2a_adapters::BedrockAdapter::new(
            "us-east-1",
            Some("anthropic.claude-3-7-sonnet-20250219-v1:0".to_string()),
            Arc::clone(&store),
        )?;
        assert!(!br_claude.capabilities().supports_structured_json);
        assert!(br_claude.capabilities().supports_vision);

        let br_text = p2a_adapters::BedrockAdapter::new(
            "us-east-1",
            Some("meta.llama3-8b-instruct-v1:0".to_string()),
            Arc::clone(&store),
        )?;
        assert!(!br_text.capabilities().supports_structured_json);
        assert!(!br_text.capabilities().supports_vision);
    }

    Ok(())
}

#[tokio::test]
async fn mock_adapter_emits_observer_and_deltas_and_honors_require_streaming() -> TestResult {
    let observer = RecordingObserver::new();
    let deltas = RecordingDeltas::new();
    let mock =
        MockAiAdapter::deterministic_offline().with_retry_events(vec![AiRetryAttemptEvent {
            attempt: 1,
            max_attempts: 3,
            status_code: Some(503),
            delay_ms: 10,
            retryable: true,
            message: "simulated transient 503".to_string(),
        }]);
    assert!(!mock.capabilities().supports_streaming);

    let req = AiCompletionRequest {
        request_id: "req-mock-hooks".to_string(),
        model: None,
        system_prompt: "sys".to_string(),
        user_prompt: "Add lambda".to_string(),
        max_output_tokens: 512,
        temperature_tenths: 0,
        expect_json: true,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    };

    // 1. require_streaming=true when supports_streaming=false -> UnsupportedCapability (NotSupported)
    let err = mock
        .complete(
            req.clone(),
            AiExecutionHooks {
                observer: Some(Arc::clone(&observer) as Arc<dyn AiRetryObserver>),
                delta_sink: Some(Arc::clone(&deltas) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected NotSupported when require_streaming=true and supports_streaming=false")?;
    assert_eq!(err.category, PortErrorCategory::NotSupported);

    // 2. require_streaming=false with delta_sink + observer -> emits both cleanly
    let resp = mock
        .complete(
            req.clone(),
            AiExecutionHooks {
                observer: Some(Arc::clone(&observer) as Arc<dyn AiRetryObserver>),
                delta_sink: Some(Arc::clone(&deltas) as Arc<dyn AiDeltaSink>),
                require_streaming: false,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(observer.events().len(), 1);
    assert_eq!(observer.events()[0].status_code, Some(503));
    assert_eq!(deltas.joined(), resp.content);
    assert!(deltas.count() > 1);

    // 3. with_streaming(true) allows require_streaming=true
    let streaming_mock =
        MockAiAdapter::with_responses(vec![Ok("{\"ok\":true}".to_string())]).with_streaming(true);
    assert!(streaming_mock.capabilities().supports_streaming);
    let deltas2 = RecordingDeltas::new();
    let resp2 = streaming_mock
        .complete(
            req,
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(Arc::clone(&deltas2) as Arc<dyn AiDeltaSink>),
                require_streaming: true,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(deltas2.joined(), resp2.content);
    assert_eq!(resp2.content, "{\"ok\":true}");

    // Also verify scripted Err propagates after observer drain.
    let err_mock = MockAiAdapter::with_responses(vec![Err(PortError::not_configured("missing"))]);
    assert!(err_mock
        .complete(
            AiCompletionRequest::default(),
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .is_err());

    Ok(())
}

#[test]
fn adapter_constructors_validate_endpoints_and_regions_fail_fast() -> TestResult {
    let store = secret_store_all();

    // OpenAiAdapter::new_with_policy blocks SSRF immediately
    let oa_err = OpenAiAdapter::new_with_policy(
        Arc::clone(&store),
        Some("http://169.254.169.254/v1/chat/completions".to_string()),
        None,
        AiHttpConfig::default(),
        OutboundNetPolicy::cloud_ai_default(),
    )
    .err()
    .ok_or("expected OpenAiAdapter constructor to reject SSRF")?;
    assert_eq!(oa_err.category, PortErrorCategory::PolicyDenied);

    // OllamaAdapter::new blocks SSRF & non-11434 loopback immediately
    for bad in [
        "http://169.254.169.254/api/chat",
        "http://127.0.0.1:47831/api/chat",
        "https://evil.example.com/api/chat",
    ] {
        let ol_err = OllamaAdapter::new(Some(bad.to_string()), None, AiHttpConfig::default())
            .err()
            .ok_or_else(|| format!("expected OllamaAdapter::new to reject {bad}"))?;
        assert_eq!(ol_err.category, PortErrorCategory::PolicyDenied);
    }

    // GeminiAdapter::new_with_policy blocks SSRF immediately
    let gem_err = GeminiAdapter::new_with_policy(
        Arc::clone(&store),
        Some("http://127.0.0.1:47831/v1beta/models".to_string()),
        None,
        AiHttpConfig::default(),
        OutboundNetPolicy::cloud_ai_default(),
    )
    .err()
    .ok_or("expected GeminiAdapter constructor to reject SSRF")?;
    assert_eq!(gem_err.category, PortErrorCategory::PolicyDenied);

    // BedrockAdapter::new returns Result and rejects empty/hostile region or model ID
    #[cfg(feature = "bedrock")]
    {
        assert!(p2a_adapters::BedrockAdapter::new("", None, Arc::clone(&store)).is_err());
        assert!(
            p2a_adapters::BedrockAdapter::new("us-east-1/evil", None, Arc::clone(&store)).is_err()
        );
        assert!(p2a_adapters::BedrockAdapter::new(
            "us-east-1",
            Some("../bad-model".to_string()),
            store,
        )
        .is_err());
    }

    Ok(())
}
