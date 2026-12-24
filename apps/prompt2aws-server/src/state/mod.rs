//! Segregated Axum `FromRef` server state (`S4-1`) composed of 5 narrow sub-states:
//! - [`AppFacadeState`]: `Arc<AppServices>` facades, static web dir, and workspace policy tracker
//! - [`SessionAuthState`]: `WebUser` bearer token rotation & CSPRNG entropy handle
//! - [`McpBridgeState`]: isolated `McpAgent` HTTP token, `McpHttpBridge`, and bound port
//! - [`ProposalCacheState`]: bounded FIFO AI/autofix proposal preview cache & replay tombstones
//! - [`SseEventHub`]: bounded SSE broadcast channel, active stream counter, and self-echo suppression

pub mod app_facade;
pub(crate) mod crypto;
pub mod mcp_bridge;
mod policy;
pub mod proposal_cache;
pub mod session_auth;
pub mod sse_hub;
pub mod token_file;
pub mod token_state;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::FromRef;
use p2a_application::{AppServices, AuthModelFacade};

pub use app_facade::AppFacadeState;
pub use mcp_bridge::McpBridgeState;
pub use proposal_cache::{CachedProposal, PendingChatMetadata, ProposalCacheState};
pub use session_auth::SessionAuthState;
pub use sse_hub::{SseEventHub, MAX_CONCURRENT_SSE_STREAMS};

pub use crate::state::token_state::{
    unix_now_secs, McpHttpTokenState, McpTokenSnapshot, McpTokenSource, SessionTokenCheck,
    SessionTokenState, DEFAULT_MCP_HTTP_TOKEN_TTL_SECS, DEFAULT_SESSION_TOKEN_TTL_SECS,
    ROTATED_TOKEN_GRACE_SECS, ROTATE_WINDOW_SECS,
};

#[derive(Clone)]
pub(crate) struct AuthEntropyHandle(Arc<AppServices>);

impl std::fmt::Debug for AuthEntropyHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AuthEntropyHandle")
            .field(&"auth_model")
            .finish()
    }
}

impl AuthEntropyHandle {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self(services)
    }

    pub(crate) fn auth_model(&self) -> AuthModelFacade<'_> {
        self.0.auth_model()
    }

    pub(crate) fn generate_token_256(&self) -> Result<String, String> {
        crate::state::crypto::generate_token_256_from_auth(&self.0.auth_model())
    }
}

/// Top-level Axum router state composed of 5 narrow `FromRef` sub-states (`S4-1`).
#[derive(Debug, Clone)]
pub struct ServerState {
    pub app: AppFacadeState,
    pub session_auth: SessionAuthState,
    pub mcp_bridge: McpBridgeState,
    pub proposal_cache: ProposalCacheState,
    pub sse_hub: SseEventHub,
}

macro_rules! impl_from_ref_server_state {
    ($($sub:ty => $field:ident),+ $(,)?) => {
        $(
            impl FromRef<ServerState> for $sub {
                fn from_ref(state: &ServerState) -> Self {
                    state.$field.clone()
                }
            }
        )+
    };
}

impl_from_ref_server_state!(
    AppFacadeState => app,
    SessionAuthState => session_auth,
    McpBridgeState => mcp_bridge,
    ProposalCacheState => proposal_cache,
    SseEventHub => sse_hub,
);

impl From<Arc<ServerState>> for ServerState {
    fn from(state: Arc<ServerState>) -> Self {
        (*state).clone()
    }
}

impl ServerState {
    /// Builds a `ServerState` directly by value for Axum `Router::with_state`.
    pub fn build(
        services: Arc<AppServices>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
    ) -> Self {
        let auth_handle = AuthEntropyHandle::new(Arc::clone(&services));
        Self {
            app: AppFacadeState::new(services, static_web_dir),
            session_auth: SessionAuthState::new_with_auth_handle(
                session_token,
                auth_handle.clone(),
            ),
            mcp_bridge: McpBridgeState::new_with_auth_handle(auth_handle),
            proposal_cache: ProposalCacheState::new(),
            sse_hub: SseEventHub::new(),
        }
    }

    /// Builds a `ServerState` with an injected [`p2a_ports::ClockPort`] for deterministic tests.
    pub fn build_with_clock(
        services: Arc<AppServices>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
        clock: Arc<dyn p2a_ports::ClockPort>,
    ) -> Self {
        let auth_handle = AuthEntropyHandle::new(Arc::clone(&services));
        Self {
            app: AppFacadeState::new(services, static_web_dir),
            session_auth: SessionAuthState::new_with_clock(
                session_token,
                auth_handle.clone(),
                Arc::clone(&clock),
            ),
            mcp_bridge: McpBridgeState::new_with_clock(auth_handle, clock),
            proposal_cache: ProposalCacheState::new(),
            sse_hub: SseEventHub::new(),
        }
    }

    /// Builds an `Arc<ServerState>` (preserved for existing test harnesses and shared handle callers).
    pub fn new(
        services: Arc<AppServices>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self::build(services, session_token, static_web_dir))
    }

    /// Builds an `Arc<ServerState>` with an injected [`p2a_ports::ClockPort`] for deterministic tests.
    pub fn with_clock(
        services: Arc<AppServices>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
        clock: Arc<dyn p2a_ports::ClockPort>,
    ) -> Arc<Self> {
        Arc::new(Self::build_with_clock(
            services,
            session_token,
            static_web_dir,
            clock,
        ))
    }
}

#[cfg(test)]
mod tests {
    use axum::extract::FromRef;
    use p2a_infrastructure::AppContainer;
    use serde_json::json;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn from_ref_extracts_all_five_shared_arc_substates_with_token_isolation() -> TestResult {
        let dir = std::env::temp_dir().join(format!("p2a_state_ut_{}", std::process::id()));
        let container = AppContainer::in_memory_with_workspace(&dir)?;
        let state = ServerState::build(container.services(), "initial-web-token".to_string(), None);

        let app = AppFacadeState::from_ref(&state);
        let session = SessionAuthState::from_ref(&state);
        let mcp = McpBridgeState::from_ref(&state);
        let cache = ProposalCacheState::from_ref(&state);
        let hub = SseEventHub::from_ref(&state);

        assert!(Arc::ptr_eq(app.services(), state.app.services()));

        let now = crate::state::token_state::unix_now_secs();
        assert!(state
            .session_auth
            .verify_session_token("initial-web-token", now));
        session.rotate_session_token_at("rotated-web-token".to_string(), 3600, now);
        assert_eq!(
            state.session_auth.active_session_token(),
            "rotated-web-token"
        );
        assert!(state
            .session_auth
            .verify_session_token("rotated-web-token", now));
        assert!(state
            .session_auth
            .verify_session_token("initial-web-token", now));

        mcp.set_bound_port(48991);
        mcp.set_mcp_http_token("isolated-mcp-token".to_string());
        assert_eq!(state.mcp_bridge.bound_port(), 48991);
        assert!(state
            .mcp_bridge
            .verify_mcp_http_token("isolated-mcp-token", now));
        assert!(!state
            .session_auth
            .verify_session_token("isolated-mcp-token", now));
        assert!(!state
            .mcp_bridge
            .verify_mcp_http_token("rotated-web-token", now));

        cache.mark_proposal_committed("prop-s4-from-ref");
        assert!(state
            .proposal_cache
            .is_proposal_committed("prop-s4-from-ref"));

        let mut rx = state.sse_hub.subscribe();
        hub.emit_event("topology.updated", json!({ "ok": true }));
        let msg = rx.try_recv()?;
        let parsed: serde_json::Value = serde_json::from_str(&msg)?;
        assert_eq!(parsed["event"], json!("topology.updated"));
        hub.record_internal_doc_revision("doc-s4", 7);
        assert!(state.sse_hub.is_recent_internal_revision("doc-s4", 7));
        Ok(())
    }
}
