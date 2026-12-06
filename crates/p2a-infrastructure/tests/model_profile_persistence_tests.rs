//! Integration tests for `PersistentModelProfileStore`, SQLite v4 restart persistence,
//! atomic metadata/secret rollback, and `disable_os_keyring` memory mode (`WL-2`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::{ModelProfileService, ResolveAiProviderRequest, SaveModelProfileRequest};
use p2a_infrastructure::{
    AppContainer, DefaultAiProviderFactory, DefaultAiProviderProbe, PersistentModelProfileStore,
};
use p2a_persistence::SqliteRepository;
use p2a_ports::{
    ModelProfileMetadataRepository, ModelProfileStore, ModelStorageMode, PortError, SecretKey,
    SecretStore, SecretString,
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

impl SecretStore for FailingSecretStore {
    fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }

    fn set_secret(&self, _key: &SecretKey, _value: &SecretString) -> Result<(), PortError> {
        Err(PortError::not_configured("simulated OS keyring locked"))
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<(), PortError> {
        Err(PortError::not_configured("simulated OS keyring locked"))
    }
}

fn build_model_service(
    store: Arc<dyn ModelProfileStore>,
    secrets: Arc<dyn SecretStore>,
) -> ModelProfileService {
    let policy = Arc::new(RwLock::new(None::<OutboundNetPolicy>));
    let factory = Arc::new(DefaultAiProviderFactory::new(
        Arc::clone(&secrets),
        Arc::clone(&policy),
    ));
    let probe = Arc::new(DefaultAiProviderProbe::new(Arc::clone(&secrets), policy));
    ModelProfileService::new(store, factory, probe, secrets)
}

#[test]
fn persistent_model_profiles_survive_sqlite_reopen_with_shared_secret_store() -> TestResult {
    let dir = temp_dir("restart");
    let db_path = dir.join("state.sqlite");
    let shared_secrets = Arc::new(InMemorySecretStore::new());

    // Boot 1: save custom profile with API key
    {
        let repo = Arc::new(SqliteRepository::open(&db_path)?);
        let store: Arc<dyn ModelProfileStore> = Arc::new(PersistentModelProfileStore::new(
            Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
            Arc::clone(&shared_secrets) as Arc<dyn SecretStore>,
            ModelStorageMode::Keyring,
        ));
        let svc = build_model_service(store, Arc::clone(&shared_secrets) as Arc<dyn SecretStore>);
        let (saved, all) = svc.save_profile(
            SaveModelProfileRequest {
                id: Some("openrouter_prod".to_string()),
                provider_preset: "OpenRouter".to_string(),
                protocol: "openai_compatible".to_string(),
                model_id: "anthropic/claude-3.7-sonnet".to_string(),
                api_key: Some("sk-or-v1-restart-secret-9999".to_string()),
                clear_api_key: false,
                base_url: Some("https://openrouter.ai/api/v1".to_string()),
            },
            1_700_000_000_000,
        )?;
        assert_eq!(all.len(), 1);
        assert!(saved.has_api_key);
        assert_eq!(saved.storage_mode, ModelStorageMode::Keyring);
    }

    // Boot 2: reopen same SQLite file + same SecretStore -> profile + key + provider resolution survive!
    {
        let repo = Arc::new(SqliteRepository::open(&db_path)?);
        let store: Arc<dyn ModelProfileStore> = Arc::new(PersistentModelProfileStore::new(
            Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
            Arc::clone(&shared_secrets) as Arc<dyn SecretStore>,
            ModelStorageMode::Keyring,
        ));
        let svc = build_model_service(store, Arc::clone(&shared_secrets) as Arc<dyn SecretStore>);
        let listed = svc.list_profiles()?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "openrouter_prod");
        assert!(listed[0].has_api_key);
        assert_eq!(listed[0].storage_mode, ModelStorageMode::Keyring);

        let resolved = svc.resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: Some("openrouter_prod".to_string()),
            ..Default::default()
        })?;
        assert_eq!(resolved.provider.provider_id(), "openai_compatible");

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
            },
            1_700_000_010_000,
        )?;
        assert!(updated.has_api_key);
        assert_eq!(updated.model_id, "openai/gpt-4.1");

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
    let store: Arc<dyn ModelProfileStore> = Arc::new(PersistentModelProfileStore::new(
        Arc::clone(&repo) as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&failing) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    ));
    let svc = build_model_service(store, failing);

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
        },
        1_700_000_100_000,
    )?;
    assert_eq!(all.len(), 1);
    assert!(saved.has_api_key);
    assert_eq!(saved.storage_mode, ModelStorageMode::Memory);

    let (cleared, _) = services.models.save_profile(
        SaveModelProfileRequest {
            id: Some("mem_profile".to_string()),
            provider_preset: "OpenAI".to_string(),
            protocol: "openai".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            api_key: None,
            clear_api_key: true,
            base_url: None,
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
