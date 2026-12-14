//! `ServerState` methods managing `WebUser` session tokens (`X-P2A-Token`) and isolated
//! `McpAgent` HTTP tokens (`mcp_http_token`, `ADR-020` §1.3, `M-P0-3`, `W-P0-8`).

use std::sync::atomic::Ordering;
#[cfg(feature = "mcp-http")]
use std::sync::Arc;

use crate::state::ServerState;
pub use crate::token_state::{
    unix_now_secs, McpHttpTokenState, McpTokenSnapshot, McpTokenSource, SessionTokenCheck,
    SessionTokenState, DEFAULT_MCP_HTTP_TOKEN_TTL_SECS, DEFAULT_SESSION_TOKEN_TTL_SECS,
    ROTATED_TOKEN_GRACE_SECS, ROTATE_WINDOW_SECS,
};

impl ServerState {
    /// Enables the opt-in Streamable HTTP `/mcp` bridge and binds its dedicated `mcp_http_token`.
    #[cfg(feature = "mcp-http")]
    pub fn enable_mcp_http(
        &self,
        bridge: Arc<prompt2aws_mcp::McpHttpBridge>,
        mcp_http_token: String,
    ) {
        self.enable_mcp_http_with_source(bridge, mcp_http_token, McpTokenSource::Generated, false);
    }

    /// Enables `/mcp` with explicit token provenance and MCP Apps flag (`M-P0-3`, `W-P0-8`).
    #[cfg(feature = "mcp-http")]
    pub fn enable_mcp_http_with_source(
        &self,
        bridge: Arc<prompt2aws_mcp::McpHttpBridge>,
        mcp_http_token: String,
        source: McpTokenSource,
        mcp_apps_enabled: bool,
    ) {
        if let Ok(mut guard) = self.mcp_bridge.write() {
            *guard = Some(bridge);
        }
        self.set_mcp_apps_enabled(mcp_apps_enabled);
        self.set_mcp_http_token_with_source(mcp_http_token, source);
    }

    /// Configures an isolated `mcp_http_token` in state (audience `mcp-http`).
    pub fn set_mcp_http_token(&self, mcp_http_token: String) {
        self.set_mcp_http_token_with_source(mcp_http_token, McpTokenSource::Generated);
    }

    /// Configures an isolated `mcp_http_token` with explicit provenance (`Generated`, `Env`, or `File`).
    pub fn set_mcp_http_token_with_source(&self, mcp_http_token: String, source: McpTokenSource) {
        if let Ok(mut guard) = self.mcp_token_state.write() {
            *guard = Some(McpHttpTokenState::new_with_source(
                mcp_http_token,
                DEFAULT_MCP_HTTP_TOKEN_TTL_SECS,
                source,
            ));
        }
    }

    #[cfg(feature = "mcp-http")]
    pub fn mcp_bridge(&self) -> Option<Arc<prompt2aws_mcp::McpHttpBridge>> {
        self.mcp_bridge.read().ok().and_then(|g| g.clone())
    }

    /// Returns `true` only when `mcp-http` feature is compiled AND both bridge + token are configured.
    pub fn is_mcp_http_enabled(&self) -> bool {
        #[cfg(feature = "mcp-http")]
        {
            self.mcp_bridge().is_some()
                && self
                    .mcp_token_state
                    .read()
                    .ok()
                    .is_some_and(|g| g.is_some())
        }
        #[cfg(not(feature = "mcp-http"))]
        {
            false
        }
    }

    pub fn set_mcp_apps_enabled(&self, enabled: bool) {
        self.mcp_apps_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn is_mcp_apps_enabled(&self) -> bool {
        self.mcp_apps_enabled.load(Ordering::Relaxed)
    }

    pub fn set_bound_port(&self, port: u16) {
        self.bound_port.store(port, Ordering::Relaxed);
    }

    pub fn bound_port(&self) -> u16 {
        self.bound_port.load(Ordering::Relaxed)
    }

    /// Verifies an incoming `mcp_http_token` in constant time against expiry/grace state.
    pub fn verify_mcp_http_token(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.mcp_token_state
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.verify(provided, now_epoch_secs)))
            .unwrap_or(false)
    }

    /// Rotates `mcp_http_token` independently with a 300s grace window (`ADR-020` §1.3).
    pub fn rotate_mcp_http_token_at(&self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        if let Ok(mut guard) = self.mcp_token_state.write() {
            if let Some(st) = guard.as_mut() {
                st.rotate_at(new_token, ttl_secs, now_epoch_secs);
            }
        }
    }

    /// Generates a fresh 256-bit CSPRNG `mcp_http_token` in RAM (never persisted across restarts).
    pub fn rotate_mcp_http_token_csprng(
        &self,
        now_epoch_secs: u64,
    ) -> Result<McpTokenSnapshot, String> {
        let new_token = crate::middleware::generate_mcp_http_token()?;
        let mut guard = self
            .mcp_token_state
            .write()
            .map_err(|_| "mcp token state lock poisoned".to_string())?;
        let Some(st) = guard.as_mut() else {
            return Err("Streamable HTTP MCP is not enabled".to_string());
        };
        st.rotate_at(new_token, DEFAULT_MCP_HTTP_TOKEN_TTL_SECS, now_epoch_secs);
        Ok(st.snapshot(now_epoch_secs))
    }

    /// Returns a non-logged snapshot for `WebUser`-authenticated UI onboarding (`W-P0-8`).
    pub fn mcp_http_token_snapshot(&self, now_epoch_secs: u64) -> Option<McpTokenSnapshot> {
        if !self.is_mcp_http_enabled() {
            return None;
        }
        self.mcp_token_state
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.snapshot(now_epoch_secs)))
    }

    /// Expires the active `mcp_http_token` (and grace window) immediately.
    pub fn expire_mcp_http_token_now(&self) {
        if let Ok(mut guard) = self.mcp_token_state.write() {
            if let Some(st) = guard.as_mut() {
                st.expire_now();
            }
        }
    }

    /// Returns the currently active (possibly rotated) session token for bootstrap injection (`P0-4`).
    pub fn active_session_token(&self) -> String {
        self.token_state
            .read()
            .map(|guard| guard.active_token.clone())
            .unwrap_or_else(|_| self.session_token.clone())
    }

    /// Rotates the active session token with a fresh TTL while keeping the previous token
    /// valid for at most 5 minutes (`ROTATED_TOKEN_GRACE_SECS = 300`, `P0-4`).
    pub fn rotate_session_token(&self, new_token: String, ttl_secs: u64) {
        self.rotate_session_token_at(new_token, ttl_secs, unix_now_secs());
    }

    /// Deterministic rotation helper accepting an explicit `now_epoch_secs` timestamp.
    pub fn rotate_session_token_at(&self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        if let Ok(mut guard) = self.token_state.write() {
            guard.rotate_at(new_token, ttl_secs, now_epoch_secs);
        }
    }

    /// Verifies a supplied `X-P2A-Token` header value in constant time against expiry/rotation state.
    pub fn verify_session_token(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.token_state
            .read()
            .map(|guard| guard.verify(provided, now_epoch_secs))
            .unwrap_or(false)
    }

    /// Classifies a supplied `X-P2A-Token` as `Invalid`, `Active { near_expiry }`, or `Grace`.
    pub fn verify_session_token_with_kind(
        &self,
        provided: &str,
        now_epoch_secs: u64,
    ) -> SessionTokenCheck {
        self.token_state
            .read()
            .map(|guard| guard.check(provided, now_epoch_secs))
            .unwrap_or(SessionTokenCheck::Invalid)
    }

    /// Generates a fresh 256-bit CSPRNG token and rotates the active session token while keeping
    /// the previous token valid for `ROTATED_TOKEN_GRACE_SECS = 300` (`F-R17-10`).
    pub fn rotate_session_token_csprng(
        &self,
        now_epoch_secs: u64,
    ) -> Result<(String, u64), String> {
        let new_token = crate::middleware::generate_session_token()?;
        let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
        let mut guard = self
            .token_state
            .write()
            .map_err(|_| "session token state lock poisoned".to_string())?;
        guard.rotate_at(
            new_token.clone(),
            DEFAULT_SESSION_TOKEN_TTL_SECS,
            now_epoch_secs,
        );
        Ok((new_token, new_exp))
    }

    /// Rotates the active session token via CSPRNG if it is currently within `ROTATE_WINDOW_SECS`
    /// of expiry, returning `Some(active_token)` whenever the caller should receive `X-P2A-Session-Rotated`.
    pub fn maybe_rotate_near_expiry(
        &self,
        provided: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<String>, String> {
        let mut guard = self
            .token_state
            .write()
            .map_err(|_| "session token state lock poisoned".to_string())?;
        guard.maybe_rotate_near_expiry(provided, now_epoch_secs)
    }

    /// Returns the active session token for HTML bootstrap injection, rotating via CSPRNG if the
    /// current token is already expired or within `ROTATE_WINDOW_SECS` of expiry (`F-R17-10`).
    pub fn ensure_bootstrap_session_token(&self, now_epoch_secs: u64) -> Result<String, String> {
        if let Ok(guard) = self.token_state.read() {
            if now_epoch_secs
                < guard
                    .expires_at_epoch_secs
                    .saturating_sub(ROTATE_WINDOW_SECS)
            {
                return Ok(guard.active_token.clone());
            }
        }
        let mut guard = self
            .token_state
            .write()
            .map_err(|_| "session token state lock poisoned".to_string())?;
        guard.ensure_bootstrap(now_epoch_secs)
    }

    /// Expires the current session token (and any rotated grace token) immediately.
    pub fn expire_session_token_now(&self) {
        if let Ok(mut guard) = self.token_state.write() {
            guard.expire_now();
        }
    }
}
