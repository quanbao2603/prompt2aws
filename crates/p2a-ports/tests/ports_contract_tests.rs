//! Pure contract tests verifying object-safety, secret-redaction in `Debug`, and default
//! behaviors of the ISP ports in `p2a-ports` (`P1-3`).

use std::sync::Arc;

use p2a_ports::{
    AiProbeRequest, AiProviderBuildRequest, AiProviderFactoryPort, AiProviderProbePort,
    CatalogSyncPort, CloudDiscoveryFactoryPort, CloudDiscoveryTargetRequest, IacCliValidatorPort,
    IconAssetResolverPort, ModelProfileStore, PortError, PortErrorCategory, ReasoningEffort,
    SecretString, SessionModelProfile,
};

struct StubProfileStore;

impl ModelProfileStore for StubProfileStore {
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
fn model_profile_store_defaults_and_port_object_safety_compile() {
    let store: Arc<dyn ModelProfileStore> = Arc::new(StubProfileStore);
    assert_eq!(store.list_profiles().ok(), Some(Vec::new()));
    assert_eq!(
        store.persistent_storage_mode(),
        p2a_ports::ModelStorageMode::Memory
    );
    let sample_profile = SessionModelProfile {
        id: "p1".to_string(),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o".to_string(),
        base_url: None,
        has_api_key: false,
        storage_mode: p2a_ports::ModelStorageMode::Memory,
        reasoning_effort: None,
        max_output_tokens: None,
    };
    let with_key = store
        .save_profile(
            sample_profile,
            Some(&SecretString::new("sk-port-contract-123")),
        )
        .ok();
    assert_eq!(with_key.as_ref().map(|p| p.has_api_key), Some(true));
    let cleared = with_key.and_then(|p| store.save_profile_with_clear(p, None, true).ok());
    assert_eq!(cleared.as_ref().map(|p| p.has_api_key), Some(false));
    assert_eq!(
        store.get_session_provider_secret("openai").ok().flatten(),
        None
    );
    assert_eq!(store.get_openai_compatible_base_url().ok().flatten(), None);
    assert_eq!(
        store
            .set_session_provider_secret("openai", None)
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::NotSupported)
    );
    assert_eq!(
        store
            .delete_session_provider_secret("openai")
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::NotSupported)
    );
    assert_eq!(
        store
            .set_openai_compatible_base_url(Some("https://example.com"))
            .err()
            .map(|e| e.category),
        Some(PortErrorCategory::NotSupported)
    );

    // Compile-time object-safety assertions for all new/updated ISP ports.
    fn _assert_object_safe(
        _catalog: &dyn CatalogSyncPort,
        _icons: &dyn IconAssetResolverPort,
        _probe: &dyn AiProviderProbePort,
        _ai_factory: &dyn AiProviderFactoryPort,
        _profiles: &dyn ModelProfileStore,
        _cloud_factory: &dyn CloudDiscoveryFactoryPort,
        _iac_cli: &dyn IacCliValidatorPort,
    ) {
    }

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
