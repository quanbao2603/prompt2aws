//! Shared server state holding wired persistence, catalog, in-memory proposal cache,
//! session token, and bounded SSE broadcaster (`AGENTS.md` §10 & §15).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use p2a_application::AiProposalPreview;
use p2a_catalog::{validate_archive_entry_path, CatalogRegistry};
use p2a_export::IconAssetProvider;
use p2a_infrastructure::wiring::{
    build_ai_provider_extended, normalize_anthropic_endpoint, normalize_openai_compatible_endpoint,
};
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::{AiProviderPort, ApprovalToken, SecretKey, SecretStore, SecretString};
use p2a_security::{constant_time_eq, InMemorySecretStore, LayeredSecretStore, OutboundNetPolicy};
use tokio::sync::broadcast;

use crate::dto::{ApiError, SessionModelProfileDto};

pub type ResolvedAiProvider = (Box<dyn AiProviderPort>, Option<String>);

pub const MAX_CONCURRENT_SSE_STREAMS: usize = 16;
pub const DEFAULT_SESSION_TOKEN_TTL_SECS: u64 = 12 * 3600;

/// Process/session-scoped bearer token state supporting expiry and rotation (`refactor.md` §4 R8).
#[derive(Debug, Clone)]
pub struct SessionTokenState {
    pub active_token: String,
    pub previous_token: Option<String>,
    pub expires_at_epoch_secs: u64,
}

impl SessionTokenState {
    pub fn new(token: String, ttl_secs: u64) -> Self {
        let now = unix_now_secs();
        Self {
            active_token: token,
            previous_token: None,
            expires_at_epoch_secs: now.saturating_add(ttl_secs.max(60)),
        }
    }

    pub fn verify(&self, provided: &str, now_epoch_secs: u64) -> bool {
        if provided.is_empty() || now_epoch_secs > self.expires_at_epoch_secs {
            return false;
        }
        if constant_time_eq(provided.as_bytes(), self.active_token.as_bytes()) {
            return true;
        }
        self.previous_token
            .as_deref()
            .is_some_and(|prev| constant_time_eq(provided.as_bytes(), prev.as_bytes()))
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// RAM-only session custom AI model profile (API key stored strictly in `session_secrets`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionModelProfile {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    pub base_url: Option<String>,
}

/// Maps a normalized protocol string to its corresponding adapter `SecretKey`.
pub fn protocol_secret_key(protocol: &str) -> Option<SecretKey> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "openai" => Some(SecretKey::openai_api_key()),
        "gemini" => Some(SecretKey::gemini_api_key()),
        "bedrock" => Some(SecretKey::bedrock_api_key()),
        "openai_compatible" => Some(SecretKey::openai_compatible_api_key()),
        "anthropic_compatible" => Some(SecretKey::anthropic_compatible_api_key()),
        _ => None,
    }
}

/// Returns true for protocols allowed in user-configured custom model profiles.
pub fn is_supported_model_protocol(protocol: &str) -> bool {
    matches!(
        protocol,
        "openai" | "gemini" | "bedrock" | "ollama" | "openai_compatible" | "anthropic_compatible"
    )
}

#[derive(Debug, Clone)]
pub struct CachedProposal {
    pub preview: AiProposalPreview,
    pub token: Option<ApprovalToken>,
}

/// Thread-safe server application state shared across Axum routes.
pub struct ServerState {
    pub wiring: Arc<RuntimeWiring>,
    pub live_catalog: RwLock<Arc<CatalogRegistry>>,
    pub live_catalog_root: RwLock<Option<PathBuf>>,
    pub session_token: String,
    pub token_state: RwLock<SessionTokenState>,
    /// Ephemeral RAM-only BYOK keys submitted during the local web session (never persisted to disk).
    pub session_secrets: Arc<InMemorySecretStore>,
    /// Ephemeral RAM-only base URL for `openai_compatible` gateways (never persisted to disk).
    pub openai_compatible_base_url: RwLock<Option<String>>,
    /// Ephemeral RAM-only custom AI model profiles (secrets live exclusively in `session_secrets`).
    pub session_models: RwLock<Vec<SessionModelProfile>>,
    model_id_counter: AtomicUsize,
    pub static_web_dir: Option<PathBuf>,
    pub proposals: RwLock<BTreeMap<String, CachedProposal>>,
    pub events_tx: broadcast::Sender<String>,
    pub active_sse_streams: AtomicUsize,
}

impl std::fmt::Debug for ServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerState")
            .field("static_web_dir", &self.static_web_dir)
            .field(
                "active_sse",
                &self.active_sse_streams.load(Ordering::Relaxed),
            )
            .finish()
    }
}

struct SharedSecretStore(Arc<dyn SecretStore>);

impl SecretStore for SharedSecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, p2a_ports::PortError> {
        self.0.get_secret(key)
    }

    fn set_secret(
        &self,
        key: &SecretKey,
        value: &SecretString,
    ) -> Result<(), p2a_ports::PortError> {
        self.0.set_secret(key, value)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), p2a_ports::PortError> {
        self.0.delete_secret(key)
    }
}

/// Ephemeral single-key read-only `SecretStore` scoped to one custom model profile or test call.
struct ScopedSingleKeySecretStore {
    expected_key: Option<SecretKey>,
    secret: Option<SecretString>,
    fallback: Option<Arc<dyn SecretStore>>,
}

impl SecretStore for ScopedSingleKeySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, p2a_ports::PortError> {
        if let Some(ref expected) = self.expected_key {
            if key == expected {
                if let Some(ref secret) = self.secret {
                    return Ok(Some(secret.clone()));
                }
            }
        }
        if let Some(ref fallback) = self.fallback {
            return fallback.get_secret(key);
        }
        Ok(None)
    }

    fn set_secret(
        &self,
        _key: &SecretKey,
        _value: &SecretString,
    ) -> Result<(), p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported(
            "scoped single-key secret store is read-only",
        ))
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<(), p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported(
            "scoped single-key secret store is read-only",
        ))
    }
}

impl ServerState {
    pub fn new(
        wiring: Arc<RuntimeWiring>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(64);
        let token_state =
            SessionTokenState::new(session_token.clone(), DEFAULT_SESSION_TOKEN_TTL_SECS);
        let live_catalog = RwLock::new(Arc::clone(&wiring.catalog));
        let live_catalog_root = RwLock::new(wiring.catalog_root.clone());
        Arc::new(Self {
            wiring,
            live_catalog,
            live_catalog_root,
            session_token,
            token_state: RwLock::new(token_state),
            session_secrets: Arc::new(InMemorySecretStore::new()),
            openai_compatible_base_url: RwLock::new(None),
            session_models: RwLock::new(Vec::new()),
            model_id_counter: AtomicUsize::new(0),
            static_web_dir,
            proposals: RwLock::new(BTreeMap::new()),
            events_tx,
            active_sse_streams: AtomicUsize::new(0),
        })
    }

    /// Returns a layered `SecretStore` checking volatile RAM session keys first,
    /// then falling back to `wiring.secret_store` (environment / keyring).
    pub fn effective_secret_store(&self) -> Arc<dyn SecretStore> {
        Arc::new(LayeredSecretStore::new(vec![
            Box::new(SharedSecretStore(
                Arc::clone(&self.session_secrets) as Arc<dyn SecretStore>
            )),
            Box::new(SharedSecretStore(Arc::clone(&self.wiring.secret_store))),
        ]))
    }

    /// Returns the ephemeral RAM-only OpenAI-compatible base URL, if configured in this session.
    pub fn openai_compatible_base_url(&self) -> Option<String> {
        self.openai_compatible_base_url
            .read()
            .ok()
            .and_then(|g| g.clone())
    }

    /// Validates (via SSRF-hardened `OutboundNetPolicy`) and stores or clears the ephemeral
    /// RAM-only OpenAI-compatible base URL.
    pub fn set_openai_compatible_base_url(&self, base_url: Option<&str>) -> Result<(), String> {
        let next = match base_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(url) => {
                OutboundNetPolicy::for_openai_compatible()
                    .validate_url(url)
                    .map_err(|e| e.to_string())?;
                Some(url.to_string())
            }
            None => None,
        };
        if let Ok(mut guard) = self.openai_compatible_base_url.write() {
            *guard = next;
        }
        Ok(())
    }

    /// Reports boolean configuration status per provider without EVER exposing secret material.
    pub fn byok_status(&self) -> serde_json::Value {
        let store = self.effective_secret_store();
        let openai = store
            .get_secret(&SecretKey::openai_api_key())
            .ok()
            .flatten()
            .is_some();
        let gemini = store
            .get_secret(&SecretKey::gemini_api_key())
            .ok()
            .flatten()
            .is_some();
        let bedrock = store
            .get_secret(&SecretKey::bedrock_api_key())
            .ok()
            .flatten()
            .is_some();
        let openai_compatible = store
            .get_secret(&SecretKey::openai_compatible_api_key())
            .ok()
            .flatten()
            .is_some();
        let anthropic_compatible = store
            .get_secret(&SecretKey::anthropic_compatible_api_key())
            .ok()
            .flatten()
            .is_some();
        serde_json::json!({
            "openai": openai,
            "gemini": gemini,
            "bedrock": bedrock,
            "openai_compatible": openai_compatible,
            "anthropic_compatible": anthropic_compatible,
            "ollama": true,
            "mock": true
        })
    }

    /// Stores or clears a temporary BYOK secret in volatile RAM for the active server process only.
    pub fn set_session_secret(&self, provider: &str, api_key: Option<&str>) -> Result<(), String> {
        let key = match provider.trim().to_ascii_lowercase().as_str() {
            "openai" => SecretKey::openai_api_key(),
            "gemini" => SecretKey::gemini_api_key(),
            "bedrock" => SecretKey::bedrock_api_key(),
            "openai_compatible" => SecretKey::openai_compatible_api_key(),
            "anthropic_compatible" => SecretKey::anthropic_compatible_api_key(),
            other => {
                return Err(format!(
                    "unsupported BYOK provider '{other}'; expected openai | gemini | bedrock | openai_compatible | anthropic_compatible"
                ))
            }
        };
        match api_key.map(str::trim).filter(|s| !s.is_empty()) {
            Some(val) => self
                .session_secrets
                .set_secret(&key, &SecretString::new(val))
                .map_err(|e| e.to_string()),
            None => self
                .session_secrets
                .delete_secret(&key)
                .map_err(|e| e.to_string()),
        }
    }

    fn profile_to_dto(&self, profile: &SessionModelProfile) -> SessionModelProfileDto {
        let has_api_key = self
            .session_secrets
            .get_secret(&SecretKey::session_model_profile_api_key(&profile.id))
            .ok()
            .flatten()
            .is_some();
        SessionModelProfileDto {
            id: profile.id.clone(),
            provider_preset: profile.provider_preset.clone(),
            protocol: profile.protocol.clone(),
            model_id: profile.model_id.clone(),
            base_url: profile.base_url.clone(),
            has_api_key,
        }
    }

    /// Lists all RAM-only session custom model profiles without ever exposing secret values.
    pub fn list_session_models(&self) -> Vec<SessionModelProfileDto> {
        let Ok(guard) = self.session_models.read() else {
            return Vec::new();
        };
        guard.iter().map(|p| self.profile_to_dto(p)).collect()
    }

    /// Looks up a RAM-only session model profile by its stable ID.
    pub fn get_session_model(&self, id: &str) -> Option<SessionModelProfile> {
        let trimmed = id.trim();
        let guard = self.session_models.read().ok()?;
        guard.iter().find(|p| p.id == trimmed).cloned()
    }

    /// Reads the RAM-only secret associated with a custom model profile ID.
    pub fn get_session_model_secret(&self, id: &str) -> Option<SecretString> {
        self.session_secrets
            .get_secret(&SecretKey::session_model_profile_api_key(id.trim()))
            .ok()
            .flatten()
    }

    /// Builds an ephemeral single-key `SecretStore` scoped strictly to the target protocol & key.
    pub fn build_scoped_secret_store(
        &self,
        protocol: &str,
        secret: Option<SecretString>,
        allow_wiring_fallback: bool,
    ) -> Arc<dyn SecretStore> {
        Arc::new(ScopedSingleKeySecretStore {
            expected_key: protocol_secret_key(protocol),
            secret,
            fallback: if allow_wiring_fallback {
                Some(Arc::clone(&self.wiring.secret_store))
            } else {
                None
            },
        })
    }

    /// Validates, normalizes, and upserts a RAM-only custom AI model profile.
    pub fn save_session_model(
        &self,
        id: Option<&str>,
        provider_preset: &str,
        protocol: &str,
        model_id: &str,
        api_key: Option<&str>,
        base_url: Option<&str>,
    ) -> Result<
        (SessionModelProfileDto, Vec<SessionModelProfileDto>),
        (StatusCode, &'static str, String),
    > {
        let proto = protocol.trim().to_ascii_lowercase();
        if !is_supported_model_protocol(&proto) {
            return Err((
                StatusCode::BAD_REQUEST,
                "MODEL_INVALID_PROTOCOL",
                format!(
                    "unsupported model protocol '{proto}'; expected openai | gemini | bedrock | ollama | openai_compatible | anthropic_compatible"
                ),
            ));
        }

        let clean_model = model_id.trim();
        if clean_model.is_empty() || clean_model.len() > 256 {
            return Err((
                StatusCode::BAD_REQUEST,
                "MODEL_INVALID_ID",
                "model_id must be non-empty and at most 256 characters".to_string(),
            ));
        }

        let preset_trimmed = provider_preset.trim();
        let clean_preset = if preset_trimmed.is_empty() {
            proto.clone()
        } else if preset_trimmed.len() > 128 {
            return Err((
                StatusCode::BAD_REQUEST,
                "MODEL_INVALID_PRESET",
                "provider_preset must be at most 128 characters".to_string(),
            ));
        } else {
            preset_trimmed.to_string()
        };

        let normalized_url = match base_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => match proto.as_str() {
                "openai_compatible" => {
                    let norm = normalize_openai_compatible_endpoint(raw);
                    OutboundNetPolicy::for_openai_compatible()
                        .validate_url(&norm)
                        .map_err(|e| {
                            (StatusCode::BAD_REQUEST, "MODEL_INVALID_URL", e.to_string())
                        })?;
                    Some(norm)
                }
                "anthropic_compatible" => {
                    let norm = normalize_anthropic_endpoint(raw);
                    OutboundNetPolicy::for_openai_compatible()
                        .validate_url(&norm)
                        .map_err(|e| {
                            (StatusCode::BAD_REQUEST, "MODEL_INVALID_URL", e.to_string())
                        })?;
                    Some(norm)
                }
                "ollama" => {
                    OutboundNetPolicy::for_local_ollama()
                        .validate_url(raw)
                        .map_err(|e| {
                            (StatusCode::BAD_REQUEST, "MODEL_INVALID_URL", e.to_string())
                        })?;
                    Some(raw.to_string())
                }
                _ => {
                    OutboundNetPolicy::for_openai_compatible()
                        .validate_url(raw)
                        .map_err(|e| {
                            (StatusCode::BAD_REQUEST, "MODEL_INVALID_URL", e.to_string())
                        })?;
                    Some(raw.to_string())
                }
            },
            None => None,
        };

        let profile_id = match id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(explicit) => {
                if explicit.len() > 128
                    || !explicit
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "MODEL_INVALID_PROFILE_ID",
                        "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters"
                            .to_string(),
                    ));
                }
                explicit.to_string()
            }
            None => {
                let seq = self.model_id_counter.fetch_add(1, Ordering::Relaxed) + 1;
                format!("model_{}_{}", unix_now_millis(), seq)
            }
        };

        let mut guard = self.session_models.write().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "MODEL_STORE_LOCK",
                "session model store lock poisoned".to_string(),
            )
        })?;

        if let Some(raw_key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
            self.session_secrets
                .set_secret(
                    &SecretKey::session_model_profile_api_key(&profile_id),
                    &SecretString::new(raw_key),
                )
                .map_err(|e| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "MODEL_SECRET_ERROR",
                        e.to_string(),
                    )
                })?;
        }

        let profile = SessionModelProfile {
            id: profile_id.clone(),
            provider_preset: clean_preset,
            protocol: proto,
            model_id: clean_model.to_string(),
            base_url: normalized_url,
        };

        if let Some(existing) = guard.iter_mut().find(|p| p.id == profile_id) {
            *existing = profile.clone();
        } else {
            guard.push(profile.clone());
        }

        let saved_dto = self.profile_to_dto(&profile);
        let all_dtos = guard.iter().map(|p| self.profile_to_dto(p)).collect();
        Ok((saved_dto, all_dtos))
    }

    /// Removes a RAM-only session model profile AND deletes its RAM secret.
    pub fn delete_session_model(
        &self,
        id: &str,
    ) -> Result<Vec<SessionModelProfileDto>, (StatusCode, &'static str, String)> {
        let trimmed = id.trim();
        let mut guard = self.session_models.write().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "MODEL_STORE_LOCK",
                "session model store lock poisoned".to_string(),
            )
        })?;
        let Some(pos) = guard.iter().position(|p| p.id == trimmed) else {
            return Err((
                StatusCode::NOT_FOUND,
                "MODEL_NOT_FOUND",
                format!("session model profile '{trimmed}' not found"),
            ));
        };
        guard.remove(pos);
        let _ = self
            .session_secrets
            .delete_secret(&SecretKey::session_model_profile_api_key(trimmed));
        let remaining = guard.iter().map(|p| self.profile_to_dto(p)).collect();
        Ok(remaining)
    }

    /// Resolves the `AiProviderPort` and effective model ID for AI propose/generate requests,
    /// supporting both `model_profile_id` (scoped RAM secret) and legacy `provider`/`model`.
    pub fn resolve_ai_provider_for_request(
        &self,
        model_profile_id: Option<&str>,
        provider: Option<&str>,
        model: Option<String>,
    ) -> Result<ResolvedAiProvider, ApiError> {
        if let Some(pid) = model_profile_id.map(str::trim).filter(|s| !s.is_empty()) {
            let Some(profile) = self.get_session_model(pid) else {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "MODEL_NOT_FOUND",
                    format!("session model profile '{pid}' not found"),
                    false,
                ));
            };
            let profile_secret = self.get_session_model_secret(&profile.id);
            let scoped_store =
                self.build_scoped_secret_store(&profile.protocol, profile_secret, true);
            let effective_model = model
                .filter(|m| !m.trim().is_empty())
                .or_else(|| Some(profile.model_id.clone()));
            let (ollama_endpoint, custom_base_url) = if profile.protocol == "ollama" {
                (profile.base_url.clone(), None)
            } else {
                (None, profile.base_url.clone())
            };
            let ai_provider = build_ai_provider_extended(
                &profile.protocol,
                effective_model.clone(),
                ollama_endpoint,
                custom_base_url,
                None,
                scoped_store,
            )
            .map_err(|err| {
                let retryable = err.is_retryable();
                ApiError::new(StatusCode::BAD_REQUEST, err.code, err.message, retryable)
            })?;
            return Ok((ai_provider, effective_model));
        }

        let provider_name = provider.unwrap_or("mock");
        let ai_provider = build_ai_provider_extended(
            provider_name,
            model.clone(),
            None,
            self.openai_compatible_base_url(),
            None,
            self.effective_secret_store(),
        )
        .map_err(|err| {
            let retryable = err.is_retryable();
            ApiError::new(StatusCode::BAD_REQUEST, err.code, err.message, retryable)
        })?;
        Ok((ai_provider, model))
    }

    /// Rotates the active session token with a fresh TTL while keeping the previous token
    /// valid briefly during in-flight requests (`refactor.md` §4 R8).
    pub fn rotate_session_token(&self, new_token: String, ttl_secs: u64) {
        if let Ok(mut guard) = self.token_state.write() {
            guard.previous_token = Some(guard.active_token.clone());
            guard.active_token = new_token;
            guard.expires_at_epoch_secs = unix_now_secs().saturating_add(ttl_secs.max(60));
        }
    }

    /// Verifies a supplied `X-P2A-Token` header value in constant time against expiry/rotation state.
    pub fn verify_session_token(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.token_state
            .read()
            .map(|guard| guard.verify(provided, now_epoch_secs))
            .unwrap_or(false)
    }

    /// Expires the current session token immediately (useful for session teardown and security tests).
    pub fn expire_session_token_now(&self) {
        if let Ok(mut guard) = self.token_state.write() {
            guard.expires_at_epoch_secs = 0;
        }
    }

    pub fn emit_event(&self, event_type: &str, payload: serde_json::Value) {
        let envelope = serde_json::json!({
            "schema_version": 1,
            "event": event_type,
            "data": payload
        });
        let _ = self.events_tx.send(envelope.to_string());
    }

    pub fn catalog(&self) -> Arc<CatalogRegistry> {
        self.live_catalog
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::clone(&self.wiring.catalog))
    }

    pub fn reload_catalog(&self, registry: CatalogRegistry, root: PathBuf) {
        if let Ok(mut g) = self.live_catalog.write() {
            *g = Arc::new(registry);
        }
        if let Ok(mut r) = self.live_catalog_root.write() {
            *r = Some(root);
        }
    }

    pub fn icon_provider(&self) -> ServerIconAssetProvider {
        let root = self
            .live_catalog_root
            .read()
            .ok()
            .and_then(|g| g.clone())
            .or_else(|| self.wiring.catalog_root.clone());
        ServerIconAssetProvider { catalog_root: root }
    }
}

/// Path-safe local catalog SVG reader for `ExportArchitectureService` inside the server.
#[derive(Debug, Clone)]
pub struct ServerIconAssetProvider {
    catalog_root: Option<PathBuf>,
}

impl IconAssetProvider for ServerIconAssetProvider {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        let root = self.catalog_root.as_ref()?;
        let normalized = validate_archive_entry_path(relative_asset_path).ok()?;
        let canonical_root = fs::canonicalize(root).ok()?;
        let candidate = fs::canonicalize(canonical_root.join(&normalized)).ok()?;
        if !candidate.starts_with(&canonical_root) {
            return None;
        }
        fs::read(&candidate).ok()
    }
}
