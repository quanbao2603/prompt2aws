//! Isolated Streamable HTTP `/mcp` bridge & `McpAgent` token sub-state (`S4-1`).

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, RwLock};

use p2a_application::AppServices;
use p2a_ports::ClockPort;

use super::token_state::{
    McpHttpTokenState, McpTokenSnapshot, McpTokenSource, SystemUnixClock,
    DEFAULT_MCP_HTTP_TOKEN_TTL_SECS,
};
use super::AuthEntropyHandle;

struct McpBridgeInner {
    mcp_token_state: RwLock<Option<McpHttpTokenState>>,
    #[cfg(feature = "mcp-http")]
    mcp_bridge: RwLock<Option<Arc<prompt2aws_mcp::McpHttpBridge>>>,
    mcp_apps_enabled: AtomicBool,
    bound_port: AtomicU16,
    auth_handle: AuthEntropyHandle,
    clock: Arc<dyn ClockPort>,
}

impl std::fmt::Debug for McpBridgeInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpBridgeState")
            .field("mcp_token_state", &self.mcp_token_state)
            .field(
                "mcp_apps_enabled",
                &self.mcp_apps_enabled.load(Ordering::Relaxed),
            )
            .field("bound_port", &self.bound_port.load(Ordering::Relaxed))
            .finish()
    }
}

/// Narrow Axum `FromRef` sub-state isolating `mcp_http_token`, `McpHttpBridge`, MCP Apps flag,
/// and bound loopback port from `WebUser` session credentials (`ADR-020` §1.3).
#[derive(Debug, Clone)]
pub struct McpBridgeState {
    inner: Arc<McpBridgeInner>,
}

impl McpBridgeState {
    pub fn new(services: Arc<AppServices>) -> Self {
        Self::new_with_auth_handle(AuthEntropyHandle::new(services))
    }

    pub(crate) fn new_with_auth_handle(auth_handle: AuthEntropyHandle) -> Self {
        Self::new_with_clock(auth_handle, Arc::new(SystemUnixClock))
    }

    pub(crate) fn new_with_clock(
        auth_handle: AuthEntropyHandle,
        clock: Arc<dyn ClockPort>,
    ) -> Self {
        Self {
            inner: Arc::new(McpBridgeInner {
                mcp_token_state: RwLock::new(None),
                #[cfg(feature = "mcp-http")]
                mcp_bridge: RwLock::new(None),
                mcp_apps_enabled: AtomicBool::new(false),
                bound_port: AtomicU16::new(47831),
                auth_handle,
                clock,
            }),
        }
    }

    pub fn now_epoch_secs(&self) -> u64 {
        self.inner.clock.now_unix_secs()
    }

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
        if let Ok(mut guard) = self.inner.mcp_bridge.write() {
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
        let now = self.now_epoch_secs();
        if let Ok(mut guard) = self.inner.mcp_token_state.write() {
            *guard = Some(McpHttpTokenState::new_with_source_at(
                mcp_http_token,
                DEFAULT_MCP_HTTP_TOKEN_TTL_SECS,
                source,
                now,
            ));
        }
    }

    #[cfg(feature = "mcp-http")]
    pub fn mcp_bridge(&self) -> Option<Arc<prompt2aws_mcp::McpHttpBridge>> {
        self.inner.mcp_bridge.read().ok().and_then(|g| g.clone())
    }

    /// Returns `true` only when `mcp-http` feature is compiled AND both bridge + token are configured.
    pub fn is_mcp_http_enabled(&self) -> bool {
        #[cfg(feature = "mcp-http")]
        {
            self.mcp_bridge().is_some()
                && self
                    .inner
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
        self.inner
            .mcp_apps_enabled
            .store(enabled, Ordering::Relaxed);
    }

    pub fn is_mcp_apps_enabled(&self) -> bool {
        self.inner.mcp_apps_enabled.load(Ordering::Relaxed)
    }

    pub fn set_bound_port(&self, port: u16) {
        self.inner.bound_port.store(port, Ordering::Relaxed);
    }

    pub fn bound_port(&self) -> u16 {
        self.inner.bound_port.load(Ordering::Relaxed)
    }

    /// Verifies an incoming `mcp_http_token` in constant time against expiry/grace state.
    pub fn verify_mcp_http_token(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.inner
            .mcp_token_state
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.verify(provided, now_epoch_secs)))
            .unwrap_or(false)
    }

    /// Rotates `mcp_http_token` independently with a 300s grace window (`ADR-020` §1.3).
    pub fn rotate_mcp_http_token_at(&self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        if let Ok(mut guard) = self.inner.mcp_token_state.write() {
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
        let new_token = self.inner.auth_handle.generate_token_256()?;
        let mut guard = self
            .inner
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
        self.inner
            .mcp_token_state
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.snapshot(now_epoch_secs)))
    }

    /// Expires the active `mcp_http_token` (and grace window) immediately.
    pub fn expire_mcp_http_token_now(&self) {
        if let Ok(mut guard) = self.inner.mcp_token_state.write() {
            if let Some(st) = guard.as_mut() {
                st.expire_now();
            }
        }
    }
}
