//! Shared server state holding wired persistence, catalog, in-memory proposal cache,
//! session token, and bounded SSE broadcaster (`AGENTS.md` §10 & §15).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::AiProposalPreview;
use p2a_catalog::validate_archive_entry_path;
use p2a_export::IconAssetProvider;
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::ApprovalToken;
use p2a_security::constant_time_eq;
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
    pub session_token: String,
    pub token_state: RwLock<SessionTokenState>,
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

impl ServerState {
    pub fn new(
        wiring: Arc<RuntimeWiring>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(64);
        let token_state =
            SessionTokenState::new(session_token.clone(), DEFAULT_SESSION_TOKEN_TTL_SECS);
        Arc::new(Self {
            wiring,
            session_token,
            token_state: RwLock::new(token_state),
            static_web_dir,
            proposals: RwLock::new(BTreeMap::new()),
            events_tx,
            active_sse_streams: AtomicUsize::new(0),
        })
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

    pub fn icon_provider(&self) -> ServerIconAssetProvider {
        ServerIconAssetProvider {
            catalog_root: self.wiring.catalog_root.clone(),
        }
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
