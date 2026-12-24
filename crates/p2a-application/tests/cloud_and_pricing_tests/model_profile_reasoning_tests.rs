//! Application-layer contract tests for model profile `reasoning_effort` & `max_output_tokens`
//! validation, `"auto"` normalization, and provider build propagation (`Wave U8 / P1-4`).

use std::sync::{Arc, Mutex};

use p2a_application::{
    ApplicationError, ModelProfileService, ResolveAiProviderRequest, SaveModelProfileRequest,
};
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProbeRequest, AiProbeResponse,
    AiProviderBuildRequest, AiProviderCapabilities, AiProviderFactoryPort, AiProviderPort,
    AiProviderProbePort, BoxFuture, CancellationCheck, ClockPort, EndpointUrlValidatorPort,
    FixedClock, ModelProfileRepository, ModelStorageMode, NetworkState, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretReader, SecretString, SessionByokStore,
    SessionModelProfile, TokenUsage, WorkspaceLeaseGuard, WorkspaceLeaseHandle, WorkspaceLeaseInfo,
    WorkspaceLeasePort,
};

struct InMemStore(Mutex<Vec<SessionModelProfile>>);

impl InMemStore {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl ModelProfileRepository for InMemStore {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        Ok(self.0.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }

    fn save_profile_with_clear(
        &self,
        profile: SessionModelProfile,
        _api_key: Option<&SecretString>,
        _clear_api_key: bool,
    ) -> Result<SessionModelProfile, PortError> {
        let mut g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = g.iter_mut().find(|p| p.id == profile.id) {
            *slot = profile.clone();
        } else {
            g.push(profile.clone());
        }
        Ok(profile)
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        let mut g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let pos = g
            .iter()
            .position(|p| p.id == profile_id)
            .ok_or_else(|| PortError::not_found("missing"))?;
        g.remove(pos);
        Ok(())
    }

    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        let g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        Ok(g.iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .map(|p| (p, None)))
    }

    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}

impl SessionByokStore for InMemStore {
    fn get_session_provider_secret(
        &self,
        _provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }

    fn set_session_provider_secret(
        &self,
        _provider: &str,
        _secret: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Ok(())
    }

    fn delete_session_provider_secret(&self, _provider: &str) -> Result<(), PortError> {
        Ok(())
    }

    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }

    fn set_openai_compatible_base_url(&self, _base_url: Option<&str>) -> Result<(), PortError> {
        Ok(())
    }
}

struct StubProvider;

impl AiProviderPort for StubProvider {
    fn provider_id(&self) -> &str {
        "stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "stub".to_string(),
            model_id: "stub-1".to_string(),
            supports_structured_json: true,
            supports_streaming: false,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 64 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            Ok(AiCompletionResponse {
                provider_id: "stub".to_string(),
                model_id: request.model.unwrap_or_else(|| "stub-1".to_string()),
                request_id: request.request_id,
                content: "{}".to_string(),
                usage: TokenUsage::default(),
            })
        })
    }
}

struct RecordingFactory {
    build_requests: Mutex<Vec<AiProviderBuildRequest>>,
}

impl RecordingFactory {
    fn new() -> Self {
        Self {
            build_requests: Mutex::new(Vec::new()),
        }
    }

    fn recorded(&self) -> Vec<AiProviderBuildRequest> {
        self.build_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

impl AiProviderFactoryPort for RecordingFactory {
    fn build_provider(
        &self,
        req: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError> {
        self.build_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(req.clone());
        Ok(Arc::new(StubProvider))
    }
}

impl EndpointUrlValidatorPort for RecordingFactory {
    fn normalize_and_validate_endpoint(
        &self,
        _protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError> {
        Ok(raw_url.trim().to_string())
    }
}

struct NoopProbe;

impl AiProviderProbePort for NoopProbe {
    fn probe_provider<'a>(
        &'a self,
        _req: AiProbeRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, PortError>> {
        Box::pin(async {
            Err(PortError::new(
                "NONE",
                PortErrorCategory::Internal,
                "noop",
                false,
            ))
        })
    }
}

struct EmptySecrets;

impl SecretReader for EmptySecrets {
    fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
}

#[test]
fn model_profile_service_validates_normalizes_and_propagates_reasoning_controls() {
    let store = Arc::new(InMemStore::new());
    let factory = Arc::new(RecordingFactory::new());
    let svc = ModelProfileService::new(
        Arc::clone(&store) as Arc<dyn ModelProfileRepository>,
        store as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        Arc::clone(&factory) as Arc<dyn EndpointUrlValidatorPort>,
        Arc::new(NoopProbe),
        Arc::new(EmptySecrets),
    );

    // 1. Reject invalid reasoning_effort with MODEL_INVALID_REASONING_EFFORT
    let bad_eff = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("bad_eff".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "o3-mini".to_string(),
            reasoning_effort: Some("extreme".to_string()),
            ..Default::default()
        },
        1000,
    );
    assert!(matches!(
        bad_eff,
        Err(ApplicationError::InvalidInput {
            code: "MODEL_INVALID_REASONING_EFFORT",
            ..
        })
    ));

    // 2. Reject out-of-range max_output_tokens (< 512 or > 65536) with MODEL_INVALID_MAX_TOKENS
    for bad_tok in [0, 511, 65_537] {
        let bad_res = svc.save_profile(
            SaveModelProfileRequest {
                id: Some("bad_tok".to_string()),
                provider_preset: "OpenAI".to_string(),
                protocol: "openai".to_string(),
                model_id: "gpt-4.1-mini".to_string(),
                max_output_tokens: Some(bad_tok),
                ..Default::default()
            },
            1001,
        );
        assert!(
            matches!(
                bad_res,
                Err(ApplicationError::InvalidInput {
                    code: "MODEL_INVALID_MAX_TOKENS",
                    ..
                })
            ),
            "expected MODEL_INVALID_MAX_TOKENS for {bad_tok}"
        );
    }

    // 3. "auto" normalizes to None; "off" normalizes to Some(ReasoningEffort::None); bounds 512/65536 accepted
    let (auto_prof, _) = svc
        .save_profile(
            SaveModelProfileRequest {
                id: Some("p_auto".to_string()),
                provider_preset: "OpenAI".to_string(),
                protocol: "openai".to_string(),
                model_id: "gpt-4.1-mini".to_string(),
                reasoning_effort: Some("auto".to_string()),
                max_output_tokens: Some(512),
                ..Default::default()
            },
            1002,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(auto_prof.reasoning_effort, None);
    assert_eq!(auto_prof.max_output_tokens, Some(512));

    let (off_prof, _) = svc
        .save_profile(
            SaveModelProfileRequest {
                id: Some("p_off".to_string()),
                provider_preset: "OpenRouter".to_string(),
                protocol: "openai_compatible".to_string(),
                model_id: "deepseek-v4.1-flash-req".to_string(),
                reasoning_effort: Some("off".to_string()),
                max_output_tokens: Some(65_536),
                ..Default::default()
            },
            1003,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(off_prof.reasoning_effort, Some(ReasoningEffort::None));
    assert_eq!(off_prof.max_output_tokens, Some(65_536));

    // 4. resolve_provider_for_request propagates controls to AiProviderBuildRequest & ResolvedAiProvider
    let resolved = svc
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: Some("p_off".to_string()),
            ..Default::default()
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resolved.reasoning_effort, Some(ReasoningEffort::None));
    assert_eq!(resolved.max_output_tokens, Some(65_536));

    let recorded = factory.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].reasoning_effort, Some(ReasoningEffort::None));
    assert_eq!(recorded[0].max_output_tokens, Some(65_536));

    // 5. Fallback non-profile resolution leaves controls as None
    let fallback = svc
        .resolve_provider_for_request(ResolveAiProviderRequest {
            provider: Some("mock".to_string()),
            ..Default::default()
        })
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fallback.reasoning_effort, None);
    assert_eq!(fallback.max_output_tokens, None);
}

#[derive(Debug)]
struct DummyLeaseHandle(WorkspaceLeaseInfo);

impl WorkspaceLeaseHandle for DummyLeaseHandle {
    fn info(&self) -> &WorkspaceLeaseInfo {
        &self.0
    }
}

struct RecordingLease(Mutex<Vec<(String, u64, u64)>>);

impl RecordingLease {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn recorded(&self) -> Vec<(String, u64, u64)> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl WorkspaceLeasePort for RecordingLease {
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push((
            owner.to_string(),
            now_epoch_secs,
            lease_ttl_secs,
        ));
        Ok(WorkspaceLeaseGuard::new(Box::new(DummyLeaseHandle(
            WorkspaceLeaseInfo {
                owner: owner.to_string(),
                owner_token: "test-token".to_string(),
                acquired_at_epoch_secs: now_epoch_secs,
                expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs),
            },
        ))))
    }
}

#[test]
fn model_profile_service_delete_uses_injected_clock_epoch_not_zero() {
    let store = Arc::new(InMemStore::new());
    let factory = Arc::new(RecordingFactory::new());
    let lease = Arc::new(RecordingLease::new());
    let clock: Arc<dyn ClockPort> = Arc::new(FixedClock::at_epoch_secs(1_777_000_123));

    let svc = ModelProfileService::new(
        Arc::clone(&store) as Arc<dyn ModelProfileRepository>,
        store as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        Arc::clone(&factory) as Arc<dyn EndpointUrlValidatorPort>,
        Arc::new(NoopProbe),
        Arc::new(EmptySecrets),
    )
    .with_workspace_lease(Arc::clone(&lease) as Arc<dyn WorkspaceLeasePort>)
    .with_clock(clock);

    let _ = svc.delete_profile("missing_profile");
    let calls = lease.recorded();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "model_profile");
    assert_eq!(calls[0].1, 1_777_000_123);
    assert_ne!(calls[0].1, 0);
}
