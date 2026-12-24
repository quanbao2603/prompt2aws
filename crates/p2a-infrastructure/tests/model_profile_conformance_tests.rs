//! Conformance test suite for `ModelProfileStore` (`F-R17-11` / `F-R17-07`).
//!
//! Verifies both `PersistentModelProfileStore` (in `Keyring` and `Memory` modes) and
//! `InMemoryModelProfileStore` satisfy the full `save_profile_with_clear`, `storage_mode`,
//! `delete_profile`, and volatile session BYOK isolation contracts.

use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use p2a_persistence::model_profile::contract::{
    assert_storage_mode, normalize_profile_read, validate_profile_id,
};
use p2a_persistence::{InMemoryModelProfileStore, PersistentModelProfileStore, SqliteRepository};
use p2a_ports::{
    ModelProfileMetadataRepository, ModelProfileRepository, ModelStorageMode, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretReader, SecretStore, SecretString,
    SecretWriter, SessionByokStore, SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

type TestResult = Result<(), Box<dyn Error>>;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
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

impl SecretReader for SpySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        self.inner.get_secret(key)
    }
}

impl SecretWriter for SpySecretStore {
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

struct FaultInjectingSecretStore {
    inner: InMemorySecretStore,
    fail_set: AtomicBool,
    fail_delete: AtomicBool,
    delete_returns_not_found: AtomicBool,
    sticky_secret_after_delete: AtomicBool,
    get_calls: AtomicUsize,
}

impl FaultInjectingSecretStore {
    fn new() -> Self {
        Self {
            inner: InMemorySecretStore::new(),
            fail_set: AtomicBool::new(false),
            fail_delete: AtomicBool::new(false),
            delete_returns_not_found: AtomicBool::new(false),
            sticky_secret_after_delete: AtomicBool::new(false),
            get_calls: AtomicUsize::new(0),
        }
    }
}

impl SecretReader for FaultInjectingSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        self.get_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.get_secret(key)
    }
}

impl SecretWriter for FaultInjectingSecretStore {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        if self.fail_set.load(Ordering::SeqCst) {
            return Err(PortError::not_configured(
                "simulated secret store write error",
            ));
        }
        self.inner.set_secret(key, value)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        if self.fail_delete.load(Ordering::SeqCst) {
            return Err(PortError::not_configured(
                "simulated secret store delete error",
            ));
        }
        if self.delete_returns_not_found.load(Ordering::SeqCst) {
            let _ = self.inner.delete_secret(key);
            return Err(PortError::not_found("secret already absent"));
        }
        if self.sticky_secret_after_delete.load(Ordering::SeqCst) {
            // Simulate broken keyring backend that returns Ok(()) without deleting.
            return Ok(());
        }
        self.inner.delete_secret(key)
    }
}

fn run_model_profile_store_conformance<T: ModelProfileRepository + SessionByokStore>(
    store: &T,
    expected_mode: ModelStorageMode,
) -> TestResult {
    assert_eq!(store.persistent_storage_mode(), expected_mode);

    // 0. ID validation parity on save / delete / get (`InvalidInput` on save/delete, `Ok(None)` on get).
    for bad_id in ["", "../escape", "bad id", "a/b", "foo..bar"] {
        assert_eq!(
            validate_profile_id(bad_id).err().map(|e| e.category),
            Some(PortErrorCategory::InvalidInput)
        );
        let save_err = store
            .save_profile_with_clear(sample_profile(bad_id), None, false)
            .err()
            .ok_or("expected InvalidInput saving bad profile id")?;
        assert_eq!(save_err.category, PortErrorCategory::InvalidInput);
        let del_err = store
            .delete_profile(bad_id)
            .err()
            .ok_or("expected InvalidInput deleting bad profile id")?;
        assert_eq!(del_err.category, PortErrorCategory::InvalidInput);
        assert!(store.get_profile_with_secret(bad_id)?.is_none());
    }

    // 1. Save profile with API key, Auto reasoning_effort, and mismatched storage_mode -> normalized!
    let mut prof1 = sample_profile("conf_prof_1");
    prof1.reasoning_effort = Some(ReasoningEffort::Auto);
    prof1.storage_mode = match expected_mode {
        ModelStorageMode::Keyring => ModelStorageMode::Memory,
        ModelStorageMode::Memory => ModelStorageMode::Keyring,
    };
    let saved = store.save_profile_with_clear(
        prof1,
        Some(&SecretString::new("sk-conformance-secret-1")),
        false,
    )?;
    assert!(saved.has_api_key);
    assert_eq!(saved.reasoning_effort, None);
    assert_storage_mode(store, &saved, expected_mode)?;

    // 2. Update metadata with `api_key: None, clear_api_key: false` -> retains existing secret.
    let mut updated_req = saved.clone();
    updated_req.model_id = "gpt-4.1".to_string();
    updated_req.reasoning_effort = Some(ReasoningEffort::Auto);
    let updated = store.save_profile_with_clear(updated_req, None, false)?;
    assert!(updated.has_api_key);
    assert_eq!(updated.reasoning_effort, None);
    assert_storage_mode(store, &updated, expected_mode)?;
    let (fetched_prof, fetched_secret) = store
        .get_profile_with_secret("conf_prof_1")?
        .ok_or("expected saved profile")?;
    assert_eq!(fetched_prof.reasoning_effort, None);
    assert_storage_mode(store, &fetched_prof, expected_mode)?;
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
    assert_storage_mode(store, &cleared, expected_mode)?;
    let (after_clear, secret_after_clear) = store
        .get_profile_with_secret("conf_prof_1")?
        .ok_or("expected profile metadata after key clear")?;
    assert!(!after_clear.has_api_key);
    assert!(secret_after_clear.is_none());
    assert_storage_mode(store, &after_clear, expected_mode)?;
    let listed = store.list_profiles()?;
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].has_api_key);
    assert_eq!(listed[0].reasoning_effort, None);
    assert_storage_mode(store, &listed[0], expected_mode)?;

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

fn run_fault_tolerance_conformance<T: ModelProfileRepository>(
    store: &T,
    secrets: &FaultInjectingSecretStore,
    expected_mode: ModelStorageMode,
) -> TestResult {
    // 1. Invalid ID on `get_profile_with_secret` must not touch secret store.
    let before_gets = secrets.get_calls.load(Ordering::SeqCst);
    assert!(store.get_profile_with_secret("../escape")?.is_none());
    assert_eq!(secrets.get_calls.load(Ordering::SeqCst), before_gets);

    // 2. Failed set_secret on insert rolls back profile metadata completely.
    secrets.fail_set.store(true, Ordering::SeqCst);
    let ins_err = store
        .save_profile_with_clear(
            sample_profile("fault_prof"),
            Some(&SecretString::new("sk-fail-insert")),
            false,
        )
        .err()
        .ok_or("expected error when set_secret fails on insert")?;
    assert_eq!(ins_err.category, PortErrorCategory::NotConfigured);
    assert!(store.get_profile_with_secret("fault_prof")?.is_none());
    assert!(store.list_profiles()?.is_empty());
    secrets.fail_set.store(false, Ordering::SeqCst);

    // 3. Seed valid profile with secret, then fail set_secret on update -> prior profile preserved.
    let seeded = store.save_profile_with_clear(
        sample_profile("fault_prof"),
        Some(&SecretString::new("sk-initial")),
        false,
    )?;
    assert_storage_mode(store, &seeded, expected_mode)?;

    let mut update_attempt = seeded.clone();
    update_attempt.model_id = "gpt-4.1-mini".to_string();
    secrets.fail_set.store(true, Ordering::SeqCst);
    assert!(store
        .save_profile_with_clear(
            update_attempt,
            Some(&SecretString::new("sk-fail-update")),
            false
        )
        .is_err());
    secrets.fail_set.store(false, Ordering::SeqCst);
    let (after_upd_fail, after_upd_sec) = store
        .get_profile_with_secret("fault_prof")?
        .ok_or("expected prior profile after failed update")?;
    assert_eq!(after_upd_fail.model_id, "gpt-4o");
    assert_eq!(
        after_upd_sec.as_ref().map(SecretString::expose_secret),
        Some("sk-initial")
    );

    // 4. `clear_api_key` post-delete verification fails with Internal + rolls back metadata if key remains.
    let mut clear_attempt = seeded.clone();
    clear_attempt.model_id = "gpt-4.1".to_string();
    secrets
        .sticky_secret_after_delete
        .store(true, Ordering::SeqCst);
    let clear_err = store
        .save_profile_with_clear(clear_attempt, None, true)
        .err()
        .ok_or("expected Internal error when secret persists after clear_api_key")?;
    assert_eq!(clear_err.category, PortErrorCategory::Internal);
    secrets
        .sticky_secret_after_delete
        .store(false, Ordering::SeqCst);
    let (after_sticky, _) = store
        .get_profile_with_secret("fault_prof")?
        .ok_or("expected rollback after post-delete clear failure")?;
    assert_eq!(after_sticky.model_id, "gpt-4o");
    assert!(after_sticky.has_api_key);

    // 5. `delete_profile` rolls back metadata and propagates non-NotFound secret errors.
    secrets.fail_delete.store(true, Ordering::SeqCst);
    let del_err = store
        .delete_profile("fault_prof")
        .err()
        .ok_or("expected delete_profile to propagate secret delete error")?;
    assert_eq!(del_err.category, PortErrorCategory::NotConfigured);
    secrets.fail_delete.store(false, Ordering::SeqCst);
    let (after_del_fail, del_sec) = store
        .get_profile_with_secret("fault_prof")?
        .ok_or("expected profile restored after delete_secret failure")?;
    assert!(after_del_fail.has_api_key);
    assert_eq!(
        del_sec.as_ref().map(SecretString::expose_secret),
        Some("sk-initial")
    );

    // 6. `NotFound` from secret store during `delete_profile` is treated as clean success.
    secrets
        .delete_returns_not_found
        .store(true, Ordering::SeqCst);
    store.delete_profile("fault_prof")?;
    secrets
        .delete_returns_not_found
        .store(false, Ordering::SeqCst);
    assert!(store.list_profiles()?.is_empty());

    // 7. Shared normalization helper check.
    let mut raw = sample_profile("norm_check");
    raw.reasoning_effort = Some(ReasoningEffort::Auto);
    let normalized = normalize_profile_read(raw, false, expected_mode);
    assert_eq!(normalized.reasoning_effort, None);
    assert_eq!(normalized.storage_mode, expected_mode);

    Ok(())
}

#[test]
fn in_memory_model_profile_store_satisfies_conformance() -> TestResult {
    let store = InMemoryModelProfileStore::new();
    run_model_profile_store_conformance(&store, ModelStorageMode::Memory)?;

    let fault_secrets = Arc::new(FaultInjectingSecretStore::new());
    let fault_store =
        InMemoryModelProfileStore::with_secrets(Arc::clone(&fault_secrets) as Arc<dyn SecretStore>);
    run_fault_tolerance_conformance(&fault_store, &fault_secrets, ModelStorageMode::Memory)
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
        Arc::clone(&file_repo) as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&spy_keyring) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    );
    run_model_profile_store_conformance(&keyring_store, ModelStorageMode::Keyring)?;

    // Confirm profile operations wrote/deleted on SpySecretStore while volatile BYOK did NOT.
    assert!(spy_keyring.set_calls.load(Ordering::SeqCst) >= 2);
    assert!(spy_keyring.delete_calls.load(Ordering::SeqCst) >= 2);
    assert!(spy_keyring
        .get_secret(&SecretKey::provider_api_key("openai"))?
        .is_none());

    let fault_repo = Arc::new(SqliteRepository::open_in_memory()?);
    let fault_secrets = Arc::new(FaultInjectingSecretStore::new());
    let fault_store = PersistentModelProfileStore::new(
        fault_repo as Arc<dyn ModelProfileMetadataRepository>,
        Arc::clone(&fault_secrets) as Arc<dyn SecretStore>,
        ModelStorageMode::Keyring,
    );
    run_fault_tolerance_conformance(&fault_store, &fault_secrets, ModelStorageMode::Keyring)?;

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
