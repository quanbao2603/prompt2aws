//! Pure contract tests verifying object-safety, secret-redaction in `Debug`, and default
//! behaviors of the ISP ports in `p2a-ports` (`P1-3`).

use std::sync::Arc;

use p2a_ports::{
    AiExecutionHooks, AiProbeRequest, AiProviderBuildRequest, AiProviderFactoryPort,
    AiProviderPort, AiProviderProbePort, CatalogCacheReader, CatalogRemoteSyncer,
    CloudDiscoveryFactoryPort, CloudDiscoveryTargetRequest, DocumentReadPort, DocumentWritePort,
    EndpointUrlValidatorPort, HistoryCursorPort, IacCliValidatorPort, IconAssetResolverPort,
    ModelProfileRepository, ModelStorageMode, PortError, ProposalLifecyclePort, ProposalQueryPort,
    ReasoningEffort, RuntimeRunStore, SecretKey, SecretReader, SecretStore, SecretString,
    SecretWriter, SessionByokStore, SessionModelProfile, VersionSnapshotPort,
    WorkspaceFileReadPort, WorkspaceIacReader, WorkspaceIacWriter, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort,
};

struct StubProfileRepository;

impl ModelProfileRepository for StubProfileRepository {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        Ok(Vec::new())
    }

    fn save_profile_with_clear(
        &self,
        mut profile: SessionModelProfile,
        api_key: Option<&SecretString>,
        clear_api_key: bool,
    ) -> Result<SessionModelProfile, PortError> {
        if clear_api_key {
            profile.has_api_key = false;
        } else if api_key.is_some() {
            profile.has_api_key = true;
        }
        Ok(profile)
    }

    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        Err(PortError::not_found(format!(
            "profile '{profile_id}' not found"
        )))
    }

    fn get_profile_with_secret(
        &self,
        _profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        Ok(None)
    }
}

#[test]
fn ai_probe_and_build_requests_redact_secrets_in_debug() {
    let secret = SecretString::new("sk-live-do-not-leak-secret-123456");
    let probe = AiProbeRequest {
        provider: "openai".to_string(),
        model: Some("gpt-4o-mini".to_string()),
        api_key_override: Some(secret.clone()),
        allow_default_secret_store: false,
        ..Default::default()
    };
    let build = AiProviderBuildRequest {
        provider: "openai".to_string(),
        model: Some("gpt-4o-mini".to_string()),
        api_key_override: Some(secret),
        allow_default_secret_store: true,
        ..Default::default()
    };

    let probe_dbg = format!("{probe:?}");
    let build_dbg = format!("{build:?}");
    assert!(!probe_dbg.contains("sk-live-do-not-leak"));
    assert!(!build_dbg.contains("sk-live-do-not-leak"));
    assert!(probe_dbg.contains("[REDACTED]"));
    assert!(build_dbg.contains("[REDACTED]"));
}

#[test]
fn segregated_ports_object_safety_and_secret_key_normalization_work() {
    let store: Arc<dyn ModelProfileRepository> = Arc::new(StubProfileRepository);
    assert_eq!(store.list_profiles().ok(), Some(Vec::new()));
    assert_eq!(store.persistent_storage_mode(), ModelStorageMode::Memory);
    let sample_profile = SessionModelProfile {
        id: "p1".to_string(),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o".to_string(),
        base_url: None,
        has_api_key: false,
        storage_mode: ModelStorageMode::Memory,
        reasoning_effort: None,
        max_output_tokens: None,
    };
    let with_key = store
        .save_profile_with_clear(
            sample_profile,
            Some(&SecretString::new("sk-port-contract-123")),
            false,
        )
        .ok();
    assert_eq!(with_key.as_ref().map(|p| p.has_api_key), Some(true));
    let cleared = with_key.and_then(|p| store.save_profile_with_clear(p, None, true).ok());
    assert_eq!(cleared.as_ref().map(|p| p.has_api_key), Some(false));

    assert_eq!(
        SecretKey::provider_api_key("openai").account,
        "openai_api_key"
    );
    assert_eq!(
        SecretKey::provider_api_key("OpenAI-Compatible").account,
        "openai_compatible_api_key"
    );
    assert_eq!(
        SecretKey::provider_api_key("anthropic_compatible").account,
        "anthropic_compatible_api_key"
    );

    let hooks = AiExecutionHooks::default();
    assert!(!hooks.require_streaming);
    assert!(format!("{hooks:?}").contains("require_streaming"));

    // Compile-time object-safety assertions for all segregated ISP ports.
    fn _assert_object_safe<T: ?Sized>() {}
    _assert_object_safe::<dyn DocumentReadPort>();
    _assert_object_safe::<dyn DocumentWritePort>();
    _assert_object_safe::<dyn HistoryCursorPort>();
    _assert_object_safe::<dyn VersionSnapshotPort>();
    _assert_object_safe::<dyn RuntimeRunStore>();
    _assert_object_safe::<dyn ProposalLifecyclePort>();
    _assert_object_safe::<dyn ProposalQueryPort>();
    _assert_object_safe::<dyn WorkspaceIacReader>();
    _assert_object_safe::<dyn WorkspaceIacWriter>();
    _assert_object_safe::<dyn WorkspaceFileReadPort>();
    _assert_object_safe::<dyn WorkspaceWaiverPort>();
    _assert_object_safe::<dyn WorkspaceRuntimeDescriptorPort>();
    _assert_object_safe::<dyn CatalogCacheReader>();
    _assert_object_safe::<dyn CatalogRemoteSyncer>();
    _assert_object_safe::<dyn IconAssetResolverPort>();
    _assert_object_safe::<dyn AiProviderPort>();
    _assert_object_safe::<dyn AiProviderProbePort>();
    _assert_object_safe::<dyn AiProviderFactoryPort>();
    _assert_object_safe::<dyn EndpointUrlValidatorPort>();
    _assert_object_safe::<dyn ModelProfileRepository>();
    _assert_object_safe::<dyn SessionByokStore>();
    _assert_object_safe::<dyn SecretReader>();
    _assert_object_safe::<dyn SecretWriter>();
    _assert_object_safe::<dyn SecretStore>();
    _assert_object_safe::<dyn CloudDiscoveryFactoryPort>();
    _assert_object_safe::<dyn IacCliValidatorPort>();

    let req = CloudDiscoveryTargetRequest::new("mock", "us-east-1");
    assert_eq!(req.target, "mock");
    assert_eq!(req.region, "us-east-1");
}

#[test]
fn reasoning_effort_parsing_and_serde_backward_compatibility() {
    assert_eq!(ReasoningEffort::default(), ReasoningEffort::Auto);
    assert_eq!(ReasoningEffort::Auto.as_str(), "auto");
    assert_eq!(ReasoningEffort::None.as_str(), "none");
    assert_eq!(ReasoningEffort::Low.as_str(), "low");
    assert_eq!(ReasoningEffort::Medium.as_str(), "medium");
    assert_eq!(ReasoningEffort::High.as_str(), "high");

    assert_eq!(ReasoningEffort::parse("auto"), Some(ReasoningEffort::Auto));
    assert_eq!(ReasoningEffort::parse("none"), Some(ReasoningEffort::None));
    assert_eq!(ReasoningEffort::parse("OFF"), Some(ReasoningEffort::None));
    assert_eq!(ReasoningEffort::parse(" low "), Some(ReasoningEffort::Low));
    assert_eq!(
        ReasoningEffort::parse("Medium"),
        Some(ReasoningEffort::Medium)
    );
    assert_eq!(ReasoningEffort::parse("HIGH"), Some(ReasoningEffort::High));
    assert_eq!(ReasoningEffort::parse("ultra"), None);
    assert_eq!(ReasoningEffort::parse(""), None);

    let legacy_json = r#"{
        "id":"p1",
        "provider_preset":"OpenAI",
        "protocol":"openai",
        "model_id":"gpt-4o",
        "has_api_key":false,
        "storage_mode":"memory"
    }"#;
    let decoded: SessionModelProfile = serde_json::from_str(legacy_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(decoded.reasoning_effort, None);
    assert_eq!(decoded.max_output_tokens, None);
}
