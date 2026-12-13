//! Conformance test suite for `ModelProfileStore` (`F-R17-11` / `F-R17-07`).
//!
//! Verifies both `PersistentModelProfileStore` (in `Keyring` and `Memory` modes) and
//! `InMemoryModelProfileStore` satisfy the full `save_profile_with_clear`, `storage_mode`,
//! `delete_profile`, and volatile session BYOK isolation contracts.

use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_infrastructure::{InMemoryModelProfileStore, PersistentModelProfileStore};
use p2a_persistence::SqliteRepository;
use p2a_ports::{
    ModelProfileMetadataRepository, ModelProfileStore, ModelStorageMode, PortError,
    PortErrorCategory, SecretKey, SecretStore, SecretString, SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

type TestResult = Result<(), Box<dyn Error>>;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "p2a_model_conf_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

struct SpySecretStore {
    inner: InMemorySecretStore,
    set_calls: AtomicUsize,
    delete_calls: AtomicUsize,
}

impl SpySecretStore {
    fn new() -> Self {
        Self {
            inner: InMemorySecretStore::new(),
            set_calls: AtomicUsize::new(0),
            delete_calls: AtomicUsize::new(0),
        }
    }
}

impl SecretStore for SpySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        self.inner.get_secret(key)
    }

    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        self.set_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.set_secret(key, value)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        self.delete_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.delete_secret(key)
    }
}

fn sample_profile(id: &str) -> SessionModelProfile {
    SessionModelProfile {
        id: id.to_string(),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o".to_string(),
        base_url: None,
        has_api_key: false,
        storage_mode: ModelStorageMode::Memory,
        reasoning_effort: None,
        max_output_tokens: None,
    }
}

fn run_model_profile_store_conformance(
    store: &dyn ModelProfileStore,
    expected_mode: ModelStorageMode,
) -> TestResult {
    assert_eq!(store.persistent_storage_mode(), expected_mode);

    // 1. Save profile with API key.
    let saved = store.save_profile_with_clear(
        sample_profile("conf_prof_1"),
        Some(&SecretString::new("sk-conformance-secret-1")),
        false,
    )?;
    assert!(saved.has_api_key);
    assert_eq!(saved.storage_mode, expected_mode);

    // 2. Update metadata with `api_key: None, clear_api_key: false` -> retains existing secret.
    let mut updated_req = saved.clone();
    updated_req.model_id = "gpt-4.1".to_string();
    let updated = store.save_profile_with_clear(updated_req, None, false)?;
    assert!(updated.has_api_key);
    assert_eq!(updated.storage_mode, expected_mode);
    let (_, fetched_secret) = store
        .get_profile_with_secret("conf_prof_1")?
        .ok_or("expected saved profile")?;
    assert_eq!(
        fetched_secret.as_ref().map(SecretString::expose_secret),
        Some("sk-conformance-secret-1")
    );

    // 3. `clear_api_key: true` MUST wipe secret even if `api_key` is `Some(...)`.
    let cleared = store.save_profile_with_clear(
        updated.clone(),
        Some(&SecretString::new("sk-must-not-be-saved")),
        true,
    )?;
    assert!(!cleared.has_api_key);
    assert_eq!(cleared.storage_mode, expected_mode);
    let (after_clear, secret_after_clear) = store
        .get_profile_with_secret("conf_prof_1")?
        .ok_or("expected profile metadata after key clear")?;
    assert!(!after_clear.has_api_key);
    assert!(secret_after_clear.is_none());
    let listed = store.list_profiles()?;
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].has_api_key);
    assert_eq!(listed[0].storage_mode, expected_mode);

    // 4. Re-save with new key, then `delete_profile` removes profile and secret completely.
    let resaved = store.save_profile_with_clear(
        cleared,
        Some(&SecretString::new("sk-conformance-secret-2")),
        false,
    )?;
    assert!(resaved.has_api_key);
    store.delete_profile("conf_prof_1")?;
    assert!(store.list_profiles()?.is_empty());
    assert!(store.get_profile_with_secret("conf_prof_1")?.is_none());
    let missing_del = store
        .delete_profile("conf_prof_1")
        .err()
        .ok_or("expected NotFound deleting absent profile")?;
    assert_eq!(missing_del.category, PortErrorCategory::NotFound);

    // 5. Volatile session BYOK set/get/delete works in RAM.
    store.set_session_provider_secret("openai", Some(&SecretString::new("sk-session-ram")))?;
    assert_eq!(
        store
            .get_session_provider_secret("openai")?
            .as_ref()
            .map(SecretString::expose_secret),
        Some("sk-session-ram")
    );
    store.delete_session_provider_secret("openai")?;
    assert!(store.get_session_provider_secret("openai")?.is_none());

    Ok(())
}

#[test]
fn in_memory_model_profile_store_satisfies_conformance() -> TestResult {
    let store = InMemoryModelProfileStore::new();
    run_model_profile_store_conformance(&store, ModelStorageMode::Memory)
}

#[test]
fn persistent_model_profile_store_memory_and_keyring_satisfy_conformance() -> TestResult {
    let dir = temp_dir("persistent");
    let mem_repo = Arc::new(SqliteRepository::open_in_memory()?);
    let mem_secrets = Arc::new(InMemorySecretStore::new());
    let mem_store = PersistentModelProfileStore::new(
        mem_repo as Arc<dyn ModelProfileMetadataRepository>,
        mem_secrets,
        ModelStorageMode::Memory,
    );
    run_model_profile_store_conformance(&mem_store, ModelStorageMode::Memory)?;

    let db_path = dir.join("profiles.sqlite");
    let file_repo = Arc::new(SqliteRepository::open(&db_path)?);
    let spy_keyring = Arc::new(SpySecretStore::new());
    let keyring_store = PersistentModelProfileStore::new(
        file_repo as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&spy_keyring) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    );
    run_model_profile_store_conformance(&keyring_store, ModelStorageMode::Keyring)?;

    // Confirm profile operations wrote/deleted on SpySecretStore while volatile BYOK did NOT.
    assert!(spy_keyring.set_calls.load(Ordering::SeqCst) >= 2);
    assert!(spy_keyring.delete_calls.load(Ordering::SeqCst) >= 2);
    assert!(spy_keyring
        .get_secret(&SecretKey::openai_api_key())?
        .is_none());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
