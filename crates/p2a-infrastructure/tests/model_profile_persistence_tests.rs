//! Integration tests for `PersistentModelProfileStore`, SQLite v4 restart persistence,
//! atomic metadata/secret rollback, and `disable_os_keyring` memory mode (`WL-2`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_adapters::{DefaultAiProviderFactory, DefaultAiProviderProbe};
use p2a_application::{ModelProfileService, ResolveAiProviderRequest, SaveModelProfileRequest};
use p2a_infrastructure::{wrap_profile_tuned_provider, AppContainer};
use p2a_persistence::{PersistentModelProfileStore, SqliteRepository};
use p2a_ports::{
    AiExecutionHooks, AiProviderFactoryPort, EndpointUrlValidatorPort,
    ModelProfileMetadataRepository, ModelProfileRepository, ModelStorageMode, PortError, SecretKey,
    SecretReader, SecretStore, SecretString, SecretWriter, SessionByokStore,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "p2a_wl2_infra_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

struct FailingSecretStore;

impl SecretReader for FailingSecretStore {
    fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
}

impl SecretWriter for FailingSecretStore {
    fn set_secret(&self, _key: &SecretKey, _value: &SecretString) -> Result<(), PortError> {
        Err(PortError::not_configured("simulated OS keyring locked"))
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<(), PortError> {
        Err(PortError::not_configured("simulated OS keyring locked"))
    }
}

fn build_model_service<T: ModelProfileRepository + SessionByokStore + 'static>(
    store: Arc<T>,
    secrets: Arc<dyn SecretReader>,
) -> ModelProfileService {
    let policy = Arc::new(RwLock::new(None::<OutboundNetPolicy>));
    let factory = Arc::new(
        DefaultAiProviderFactory::new(Arc::clone(&secrets), Arc::clone(&policy))
            .with_profile_tuner(wrap_profile_tuned_provider),
    );
    let probe = Arc::new(DefaultAiProviderProbe::new(Arc::clone(&secrets), policy));
    ModelProfileService::new(
        Arc::clone(&store) as Arc<dyn ModelProfileRepository>,
        store as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        factory as Arc<dyn EndpointUrlValidatorPort>,
        probe,
        secrets,
    )
}

#[test]
fn persistent_model_profiles_survive_sqlite_reopen_with_shared_secret_store() -> TestResult {
    let dir = temp_dir("restart");
    let db_path = dir.join("state.sqlite");
    let shared_secrets = Arc::new(InMemorySecretStore::new());

    // Boot 1: save custom profile with API key
    {
        let repo = Arc::new(SqliteRepository::open(&db_path)?);
        let store = Arc::new(PersistentModelProfileStore::new(
            Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
            Arc::clone(&shared_secrets) as Arc<dyn SecretStore>,
            ModelStorageMode::Keyring,
        ));
        let svc = build_model_service(store, Arc::clone(&shared_secrets) as Arc<dyn SecretReader>);
        let (saved, all) = svc.save_profile(
            SaveModelProfileRequest {
                id: Some("openrouter_prod".to_string()),
                provider_preset: "OpenRouter".to_string(),
                protocol: "openai_compatible".to_string(),
                model_id: "anthropic/claude-3.7-sonnet".to_string(),
                api_key: Some("sk-or-v1-restart-secret-9999".to_string()),
                clear_api_key: false,
                base_url: Some("https://openrouter.ai/api/v1".to_string()),
                reasoning_effort: Some("none".to_string()),
                max_output_tokens: Some(12_288),
            },
            1_700_000_000_000,
        )?;
        assert_eq!(all.len(), 1);
        assert!(saved.has_api_key);
        assert_eq!(saved.storage_mode, ModelStorageMode::Keyring);
        assert_eq!(
            saved.reasoning_effort,
            Some(p2a_ports::ReasoningEffort::None)
        );
        assert_eq!(saved.max_output_tokens, Some(12_288));
    }

    // Boot 2: reopen same SQLite file + same SecretStore -> profile + key + provider resolution survive!
    {
        let repo = Arc::new(SqliteRepository::open(&db_path)?);
        let store = Arc::new(PersistentModelProfileStore::new(
            Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
            Arc::clone(&shared_secrets) as Arc<dyn SecretStore>,
            ModelStorageMode::Keyring,
        ));
        let svc = build_model_service(store, Arc::clone(&shared_secrets) as Arc<dyn SecretReader>);
        let listed = svc.list_profiles()?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "openrouter_prod");
        assert!(listed[0].has_api_key);
        assert_eq!(listed[0].storage_mode, ModelStorageMode::Keyring);
        assert_eq!(
            listed[0].reasoning_effort,
            Some(p2a_ports::ReasoningEffort::None)
        );
        assert_eq!(listed[0].max_output_tokens, Some(12_288));

        let resolved = svc.resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: Some("openrouter_prod".to_string()),
            ..Default::default()
        })?;
        assert_eq!(resolved.provider.provider_id(), "openai_compatible");
        assert_eq!(
            resolved.reasoning_effort,
            Some(p2a_ports::ReasoningEffort::None)
        );
        assert_eq!(resolved.max_output_tokens, Some(12_288));
        assert_eq!(resolved.provider.capabilities().max_output_tokens, 12_288);

        // Update model_id WITHOUT passing api_key -> existing secret MUST be preserved!
        let (updated, _) = svc.save_profile(
            SaveModelProfileRequest {
                id: Some("openrouter_prod".to_string()),
                provider_preset: "OpenRouter".to_string(),
                protocol: "openai_compatible".to_string(),
                model_id: "openai/gpt-4.1".to_string(),
                api_key: None,
                clear_api_key: false,
                base_url: Some("https://openrouter.ai/api/v1".to_string()),
                reasoning_effort: Some("auto".to_string()),
                max_output_tokens: None,
            },
            1_700_000_010_000,
        )?;
        assert!(updated.has_api_key);
        assert_eq!(updated.model_id, "openai/gpt-4.1");
        assert_eq!(updated.reasoning_effort, None);
        assert_eq!(updated.max_output_tokens, None);

        // Clear API key explicitly -> metadata kept, key removed from SecretStore
        let (cleared, _) = svc.save_profile(
            SaveModelProfileRequest {
                id: Some("openrouter_prod".to_string()),
                provider_preset: "OpenRouter".to_string(),
                protocol: "openai_compatible".to_string(),
                model_id: "openai/gpt-4.1".to_string(),
                api_key: None,
                clear_api_key: true,
                base_url: Some("https://openrouter.ai/api/v1".to_string()),
                ..Default::default()
            },
            1_700_000_020_000,
        )?;
        assert!(!cleared.has_api_key);
        assert!(shared_secrets
            .get_secret(&SecretKey::session_model_profile_api_key("openrouter_prod"))?
            .is_none());

        // Delete profile removes SQLite row cleanly
        let remaining = svc.delete_profile("openrouter_prod")?;
        assert!(remaining.is_empty());
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn persistent_model_profile_store_rolls_back_sqlite_when_secret_store_fails() -> TestResult {
    let dir = temp_dir("rollback");
    let db_path = dir.join("rollback.sqlite");
    let repo = Arc::new(SqliteRepository::open(&db_path)?);
    let failing = Arc::new(FailingSecretStore);
    let store = Arc::new(PersistentModelProfileStore::new(
        Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&failing) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    ));
    let svc = build_model_service(store, failing as Arc<dyn SecretReader>);

    // 1. Failed insert rolls back newly inserted SQLite metadata row
    let err = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("fail_insert".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o".to_string(),
            api_key: Some("sk-secret-must-not-persist".to_string()),
            clear_api_key: false,
            base_url: None,
            ..Default::default()
        },
        1_700_000_000_000,
    );
    assert!(err.is_err());
    assert!(repo.get_metadata("fail_insert")?.is_none());

    // 2. Seed valid metadata without key, then fail updating with a key -> prior row restored!
    let ok_save = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("keep_prior".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            api_key: None,
            clear_api_key: false,
            base_url: None,
            ..Default::default()
        },
        1_700_000_001_000,
    )?;
    assert!(!ok_save.0.has_api_key);

    let err_upd = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("keep_prior".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4.1".to_string(),
            api_key: Some("sk-fail-update".to_string()),
            clear_api_key: false,
            base_url: None,
            ..Default::default()
        },
        1_700_000_002_000,
    );
    assert!(err_upd.is_err());
    let restored = repo
        .get_metadata("keep_prior")?
        .ok_or("expected prior row to be restored after secret failure")?;
    assert_eq!(restored.model_id, "gpt-4o-mini");

    // 3. Invalid profile IDs rejected before constructing SecretKey
    for bad_id in ["../escape", "bad id", "a/b", ""] {
        if bad_id.is_empty() {
            continue;
        }
        let bad_res = svc.save_profile(
            SaveModelProfileRequest {
                id: Some(bad_id.to_string()),
                provider_preset: "OpenAI".to_string(),
                protocol: "openai".to_string(),
                model_id: "gpt-4o".to_string(),
                api_key: Some("sk-bad".to_string()),
                clear_api_key: false,
                base_url: None,
                ..Default::default()
            },
            1_700_000_003_000,
        );
        assert!(bad_res.is_err());
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn in_memory_container_disable_os_keyring_supports_memory_save_clear_delete() -> TestResult {
    let container = AppContainer::in_memory()?;
    let services = container.services();

    let (saved, all) = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("mem_profile".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            api_key: Some("sk-mem-secret-123".to_string()),
            clear_api_key: false,
            base_url: None,
            reasoning_effort: Some("medium".to_string()),
            max_output_tokens: Some(4096),
        },
        1_700_000_100_000,
    )?;
    assert_eq!(all.len(), 1);
    assert!(saved.has_api_key);
    assert_eq!(saved.storage_mode, ModelStorageMode::Memory);
    assert_eq!(
        saved.reasoning_effort,
        Some(p2a_ports::ReasoningEffort::Medium)
    );
    assert_eq!(saved.max_output_tokens, Some(4096));

    let (cleared, _) = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("mem_profile".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            api_key: None,
            clear_api_key: true,
            base_url: None,
            ..Default::default()
        },
        1_700_000_101_000,
    )?;
    assert!(!cleared.has_api_key);
    assert_eq!(cleared.storage_mode, ModelStorageMode::Memory);

    let remaining = services.models.delete_profile("mem_profile")?;
    assert!(remaining.is_empty());
    let _ = BTreeMap::<String, String>::new();
    Ok(())
}

#[test]
fn volatile_session_byok_never_touches_mock_keyring_and_reports_truthful_storage_mode() -> TestResult
{
    use p2a_security::{EnvSecretStore, LayeredSecretStore};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockKeyringStore {
        inner: InMemorySecretStore,
        set_calls: AtomicUsize,
        delete_calls: AtomicUsize,
    }

    impl MockKeyringStore {
        fn new() -> Self {
            Self {
                inner: InMemorySecretStore::new(),
                set_calls: AtomicUsize::new(0),
                delete_calls: AtomicUsize::new(0),
            }
        }
    }

    impl SecretReader for MockKeyringStore {
        fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
            self.inner.get_secret(key)
        }
    }

    impl SecretWriter for MockKeyringStore {
        fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
            self.set_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.set_secret(key, value)
        }
        fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.delete_secret(key)
        }
    }

    let dir = temp_dir("byok_mock_keyring");
    let db_path = dir.join("byok.sqlite");
    let repo = Arc::new(SqliteRepository::open(&db_path)?);
    let mock_keyring = Arc::new(MockKeyringStore::new());
    let env_store = Arc::new(EnvSecretStore::new(false));
    let layered = Arc::new(
        LayeredSecretStore::default()
            .with_read_write(Arc::clone(&mock_keyring))
            .with_read_only(Arc::clone(&env_store)),
    );
    let store = Arc::new(PersistentModelProfileStore::new(
        Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&layered) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    ));
    let policy = Arc::new(RwLock::new(None::<OutboundNetPolicy>));
    let factory = Arc::new(
        DefaultAiProviderFactory::new(
            Arc::clone(&layered) as Arc<dyn SecretReader>,
            Arc::clone(&policy),
        )
        .with_profile_tuner(wrap_profile_tuned_provider),
    );
    let probe = Arc::new(DefaultAiProviderProbe::new(
        Arc::clone(&layered) as Arc<dyn SecretReader>,
        policy,
    ));
    let svc = ModelProfileService::new(
        Arc::clone(&store) as Arc<dyn ModelProfileRepository>,
        Arc::clone(&store) as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        factory as Arc<dyn EndpointUrlValidatorPort>,
        probe,
        layered as Arc<dyn SecretReader>,
    )
    .with_byok_source_stores(
        Arc::clone(&mock_keyring) as Arc<dyn SecretReader>,
        env_store as Arc<dyn SecretReader>,
    );

    // 1. Volatile session BYOK writes ONLY to RAM, NEVER to MockKeyring.
    let status = svc.upsert_byok_key("openai", Some("sk-ram-only-session-123"), None)?;
    assert!(status.providers.is_ready("openai"));
    assert_eq!(status.storage_mode, "memory");
    assert_eq!(status.session_storage_mode, "memory");
    assert_eq!(status.sources.source_of("openai"), "memory");
    assert_eq!(mock_keyring.set_calls.load(Ordering::SeqCst), 0);
    assert!(mock_keyring
        .get_secret(&SecretKey::provider_api_key("openai"))?
        .is_none());
    assert!(store.get_session_provider_secret("openai")?.is_some());

    // 2. Clearing via empty string or delete_byok_key wipes RAM immediately without touching MockKeyring.
    let cleared_empty = svc.upsert_byok_key("openai", Some("   "), None)?;
    assert!(!cleared_empty.providers.is_ready("openai"));
    assert_eq!(cleared_empty.sources.source_of("openai"), "none");
    assert!(store.get_session_provider_secret("openai")?.is_none());
    assert_eq!(mock_keyring.delete_calls.load(Ordering::SeqCst), 0);

    let _ = svc.upsert_byok_key(
        "openai_compatible",
        Some("sk-compat-ram-456"),
        Some(Some("https://openrouter.ai/api/v1")),
    )?;
    let cleared_del = svc.delete_byok_key("openai_compatible")?;
    assert!(!cleared_del.providers.is_ready("openai_compatible"));
    assert!(cleared_del.openai_compatible_base_url.is_none());
    assert!(store
        .get_session_provider_secret("openai_compatible")?
        .is_none());
    assert_eq!(mock_keyring.delete_calls.load(Ordering::SeqCst), 0);

    // 3. When a key exists in MockKeyring (e.g. `auth set`), byok_status truthfully reports "keyring".
    mock_keyring.set_secret(
        &SecretKey::provider_api_key("openai"),
        &SecretString::new("sk-keyring-persisted-789"),
    )?;
    let kr_status = svc.byok_status();
    assert!(kr_status.providers.is_ready("openai"));
    assert_eq!(kr_status.sources.source_of("openai"), "keyring");
    assert_eq!(kr_status.storage_mode, "keyring");

    // Mixing RAM gemini + keyring openai reports "mixed" with exact per-provider sources.
    let mixed = svc.upsert_byok_key("gemini", Some("AIzaSySessionRamKey12345"), None)?;
    assert_eq!(mixed.sources.source_of("openai"), "keyring");
    assert_eq!(mixed.sources.source_of("gemini"), "memory");
    assert_eq!(mixed.storage_mode, "mixed");

    let after_gemini_del = svc.delete_byok_key("gemini")?;
    assert!(!after_gemini_del.providers.is_ready("gemini"));
    assert_eq!(after_gemini_del.sources.source_of("openai"), "keyring");
    assert_eq!(after_gemini_del.storage_mode, "keyring");

    // 4. Persistent model profile save / clear_api_key / delete_profile writes & deletes MockKeyring.
    let (saved_prof, _) = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("kr_prof".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o".to_string(),
            api_key: Some("sk-prof-keyring-999".to_string()),
            clear_api_key: false,
            base_url: None,
            ..Default::default()
        },
        1_700_000_200_000,
    )?;
    assert_eq!(saved_prof.storage_mode, ModelStorageMode::Keyring);
    assert!(saved_prof.has_api_key);
    let prof_key = SecretKey::session_model_profile_api_key("kr_prof");
    assert!(mock_keyring.get_secret(&prof_key)?.is_some());

    let (cleared_prof, _) = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("kr_prof".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o".to_string(),
            api_key: None,
            clear_api_key: true,
            base_url: None,
            ..Default::default()
        },
        1_700_000_201_000,
    )?;
    assert!(!cleared_prof.has_api_key);
    assert!(mock_keyring.get_secret(&prof_key)?.is_none());

    // Re-add key and verify delete_profile removes it from MockKeyring too.
    let _ = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("kr_prof".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o".to_string(),
            api_key: Some("sk-prof-keyring-888".to_string()),
            clear_api_key: false,
            base_url: None,
            ..Default::default()
        },
        1_700_000_202_000,
    )?;
    assert!(mock_keyring.get_secret(&prof_key)?.is_some());
    let rem = svc.delete_profile("kr_prof")?;
    assert!(rem.is_empty());
    assert!(mock_keyring.get_secret(&prof_key)?.is_none());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::test]
async fn profile_tuned_ai_provider_injects_reasoning_effort_and_max_output_tokens_on_wire(
) -> TestResult {
    use p2a_ports::{AiCompletionRequest, NeverCancelled, ReasoningEffort};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let captured_body = Arc::new(std::sync::Mutex::new(String::new()));
    let captured_srv = Arc::clone(&captured_body);

    tokio::spawn(async move {
        for _ in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            header_end = Some(pos + 4);
                        }
                    }
                    if let Some(he) = header_end {
                        if buf.len() >= he + content_len {
                            let body =
                                String::from_utf8_lossy(&buf[he..he + content_len]).to_string();
                            *captured_srv.lock().unwrap_or_else(|p| p.into_inner()) = body;
                            break;
                        }
                    }
                }
                let reply_json = serde_json::json!({
                    "model": "deepseek-v4.1-flash-req",
                    "choices": [{ "finish_reason": "stop", "message": { "content": "{\"ok\":true}" } }],
                    "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }
                })
                .to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply_json.len(),
                    reply_json
                );
                let _ = sock.write_all(http.as_bytes()).await;
            }
        }
    });

    let secrets = Arc::new(InMemorySecretStore::new());
    let policy = Arc::new(RwLock::new(Some(OutboundNetPolicy::for_loopback_test(
        addr.port(),
    ))));
    let repo = Arc::new(SqliteRepository::open_in_memory()?);
    let store = Arc::new(PersistentModelProfileStore::new(
        repo as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&secrets) as Arc<dyn SecretStore>,
        ModelStorageMode::Memory,
    ));
    let factory = Arc::new(
        DefaultAiProviderFactory::new(
            Arc::clone(&secrets) as Arc<dyn SecretReader>,
            Arc::clone(&policy),
        )
        .with_profile_tuner(wrap_profile_tuned_provider),
    );
    let probe = Arc::new(DefaultAiProviderProbe::new(
        Arc::clone(&secrets) as Arc<dyn SecretReader>,
        policy,
    ));
    let svc = ModelProfileService::new(
        Arc::clone(&store) as Arc<dyn ModelProfileRepository>,
        store as Arc<dyn SessionByokStore>,
        Arc::clone(&factory) as Arc<dyn AiProviderFactoryPort>,
        factory as Arc<dyn EndpointUrlValidatorPort>,
        probe,
        secrets as Arc<dyn SecretReader>,
    );

    let (saved, _) = svc.save_profile(
        SaveModelProfileRequest {
            id: Some("ds_tuned".to_string()),
            provider_preset: "Custom".to_string(),
            protocol: "openai_compatible".to_string(),
            model_id: "deepseek-v4.1-flash-req".to_string(),
            api_key: Some("sk-loopback-test-key".to_string()),
            clear_api_key: false,
            base_url: Some(format!("http://127.0.0.1:{}/v1", addr.port())),
            reasoning_effort: Some("none".to_string()),
            max_output_tokens: Some(12_288),
        },
        1_700_000_300_000,
    )?;
    assert_eq!(saved.reasoning_effort, Some(ReasoningEffort::None));
    assert_eq!(saved.max_output_tokens, Some(12_288));

    let resolved = svc.resolve_provider_for_request(ResolveAiProviderRequest {
        model_profile_id: Some("ds_tuned".to_string()),
        ..Default::default()
    })?;
    assert_eq!(resolved.provider.capabilities().max_output_tokens, 12_288);

    let resp = resolved
        .provider
        .complete(
            AiCompletionRequest {
                request_id: "req-tuned-1".to_string(),
                model: None,
                system_prompt: "Return JSON".to_string(),
                user_prompt: "Draw VPC".to_string(),
                max_output_tokens: 32_768,
                temperature_tenths: 1,
                expect_json: true,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp.content, "{\"ok\":true}");

    let wire_json: serde_json::Value = {
        let raw = captured_body
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        serde_json::from_str(&raw)?
    };
    assert_eq!(wire_json["model"], "deepseek-v4.1-flash-req");
    assert_eq!(wire_json["max_tokens"], 12_288);
    assert_eq!(wire_json["reasoning_effort"], "none");

    // Verify lower caller budget (4096) is never inflated up to profile cap (12288).
    let resp_low = resolved
        .provider
        .complete(
            AiCompletionRequest {
                request_id: "req-tuned-2".to_string(),
                model: None,
                system_prompt: "Return JSON".to_string(),
                user_prompt: "Draw VPC".to_string(),
                max_output_tokens: 4096,
                temperature_tenths: 1,
                expect_json: true,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp_low.content, "{\"ok\":true}");

    let wire_json_low: serde_json::Value = {
        let raw = captured_body
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        serde_json::from_str(&raw)?
    };
    assert_eq!(wire_json_low["max_tokens"], 4096);
    assert_eq!(wire_json_low["reasoning_effort"], "none");
    Ok(())
}
