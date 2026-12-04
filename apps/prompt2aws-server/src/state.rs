//! Shared server state holding wired persistence, catalog, in-memory proposal cache,
//! session token, and bounded SSE broadcaster (`AGENTS.md` §10 & §15).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::AiProposalPreview;
use p2a_catalog::{validate_archive_entry_path, CatalogRegistry};
use p2a_export::IconAssetProvider;
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::{ApprovalToken, SecretKey, SecretStore, SecretString};
use p2a_security::{constant_time_eq, InMemorySecretStore, LayeredSecretStore, OutboundNetPolicy};
use tokio::sync::broadcast;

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
        serde_json::json!({
            "openai": openai,
            "gemini": gemini,
            "bedrock": bedrock,
            "openai_compatible": openai_compatible,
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
            other => {
                return Err(format!(
                    "unsupported BYOK provider '{other}'; expected openai | gemini | bedrock | openai_compatible"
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
