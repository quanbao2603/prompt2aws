//! Process-scoped bearer token state for isolated `WebUser` (`X-P2A-Token`) and
//! `McpAgent` (`mcp_http_token`) credentials (`P0-4`, `F-R17-10`, `ADR-020` §1.3).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::AuthModelFacade;
use p2a_ports::ClockPort;
use serde::Serialize;
use zeroize::Zeroize;

use super::crypto::{constant_time_eq, generate_token_256_from_auth};
pub use super::token_file::{
    load_mcp_http_token_from_env, load_mcp_http_token_from_file, validate_canonical_mcp_token,
    MAX_MCP_TOKEN_FILE_BYTES,
};

pub const DEFAULT_SESSION_TOKEN_TTL_SECS: u64 = 12 * 3600;
pub const DEFAULT_MCP_HTTP_TOKEN_TTL_SECS: u64 = 12 * 3600;
/// Window before token expiry during which an authenticated `WebUser` request triggers CSPRNG rotation (`F-R17-10`).
pub const ROTATE_WINDOW_SECS: u64 = 1800;
/// Grace window (5 minutes) during which a rotated `previous_token` remains accepted (`P0-4`).
pub const ROTATED_TOKEN_GRACE_SECS: u64 = 300;

/// System Unix wall-clock adapter for server auth states (`ClockPort`).
#[derive(Debug, Default)]
pub(crate) struct SystemUnixClock;

impl ClockPort for SystemUnixClock {
    fn now_monotonic_ms(&self) -> u64 {
        0
    }

    fn now_unix_secs(&self) -> u64 {
        unix_now_secs()
    }
}

/// Provenance of the active `mcp_http_token` (`M-P0-3`, `W-P0-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTokenSource {
    Generated,
    Env,
    File,
}

impl McpTokenSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Env => "env",
            Self::File => "file",
        }
    }
}

/// Non-logged RAM-only snapshot returned strictly to authenticated `WebUser` endpoints (`W-P0-8`).
#[derive(Clone)]
pub struct McpTokenSnapshot {
    pub token: String,
    pub expires_at_epoch_secs: u64,
    pub grace_expires_at_epoch_secs: Option<u64>,
    pub source: McpTokenSource,
}

impl fmt::Debug for McpTokenSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpTokenSnapshot")
            .field("token", &"[REDACTED]")
            .field("expires_at_epoch_secs", &self.expires_at_epoch_secs)
            .field(
                "grace_expires_at_epoch_secs",
                &self.grace_expires_at_epoch_secs,
            )
            .field("source", &self.source)
            .finish()
    }
}

/// Result of verifying a client-supplied `X-P2A-Token` against `SessionTokenState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTokenCheck {
    Invalid,
    Active { near_expiry: bool },
    Grace { active_token: String },
}

/// Process/session-scoped `WebUser` bearer token state supporting expiry and bounded 5-minute rotation (`P0-4`).
#[derive(Clone)]
pub struct SessionTokenState {
    pub active_token: String,
    pub previous_token: Option<String>,
    pub previous_token_expires_at_epoch_secs: Option<u64>,
    pub expires_at_epoch_secs: u64,
}

impl fmt::Debug for SessionTokenState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTokenState")
            .field("active_token", &"[REDACTED]")
            .field("has_previous_token", &self.previous_token.is_some())
            .field(
                "previous_token_expires_at_epoch_secs",
                &self.previous_token_expires_at_epoch_secs,
            )
            .field("expires_at_epoch_secs", &self.expires_at_epoch_secs)
            .finish()
    }
}

impl SessionTokenState {
    pub fn new(token: String, ttl_secs: u64) -> Self {
        Self::new_at(token, ttl_secs, unix_now_secs())
    }

    pub fn new_at(token: String, ttl_secs: u64, now_epoch_secs: u64) -> Self {
        Self {
            active_token: token,
            previous_token: None,
            previous_token_expires_at_epoch_secs: None,
            expires_at_epoch_secs: now_epoch_secs.saturating_add(ttl_secs.max(60)),
        }
    }

    pub fn check(&self, provided: &str, now_epoch_secs: u64) -> SessionTokenCheck {
        if provided.is_empty() || now_epoch_secs >= self.expires_at_epoch_secs {
            return SessionTokenCheck::Invalid;
        }
        if constant_time_eq(provided.as_bytes(), self.active_token.as_bytes()) {
            let near_expiry = now_epoch_secs
                >= self
                    .expires_at_epoch_secs
                    .saturating_sub(ROTATE_WINDOW_SECS);
            return SessionTokenCheck::Active { near_expiry };
        }
        match (
            self.previous_token.as_deref(),
            self.previous_token_expires_at_epoch_secs,
        ) {
            (Some(prev), Some(prev_exp)) if now_epoch_secs < prev_exp => {
                if constant_time_eq(provided.as_bytes(), prev.as_bytes()) {
                    SessionTokenCheck::Grace {
                        active_token: self.active_token.clone(),
                    }
                } else {
                    SessionTokenCheck::Invalid
                }
            }
            _ => SessionTokenCheck::Invalid,
        }
    }

    pub fn verify(&self, provided: &str, now_epoch_secs: u64) -> bool {
        !matches!(
            self.check(provided, now_epoch_secs),
            SessionTokenCheck::Invalid
        )
    }

    pub fn rotate_at(&mut self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        let new_exp = now_epoch_secs.saturating_add(ttl_secs.max(60));
        let grace_exp = now_epoch_secs
            .saturating_add(ROTATED_TOKEN_GRACE_SECS)
            .min(new_exp);
        if let Some(mut stale) = self.previous_token.take() {
            stale.zeroize();
        }
        self.previous_token = Some(self.active_token.clone());
        self.previous_token_expires_at_epoch_secs = Some(grace_exp);
        self.active_token.zeroize();
        self.active_token = new_token;
        self.expires_at_epoch_secs = new_exp;
    }

    pub fn maybe_rotate_near_expiry(
        &mut self,
        provided: &str,
        now_epoch_secs: u64,
        auth: &AuthModelFacade<'_>,
    ) -> Result<Option<String>, String> {
        if now_epoch_secs >= self.expires_at_epoch_secs {
            return Ok(None);
        }
        if now_epoch_secs
            >= self
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            let new_token = generate_token_256_from_auth(auth)?;
            self.rotate_at(
                new_token.clone(),
                DEFAULT_SESSION_TOKEN_TTL_SECS,
                now_epoch_secs,
            );
            return Ok(Some(new_token));
        }
        if !constant_time_eq(provided.as_bytes(), self.active_token.as_bytes()) {
            return Ok(Some(self.active_token.clone()));
        }
        Ok(None)
    }

    pub fn ensure_bootstrap(
        &mut self,
        now_epoch_secs: u64,
        auth: &AuthModelFacade<'_>,
    ) -> Result<String, String> {
        if now_epoch_secs
            < self
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            return Ok(self.active_token.clone());
        }
        let new_token = generate_token_256_from_auth(auth)?;
        let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
        if let Some(mut stale) = self.previous_token.take() {
            stale.zeroize();
        }
        if now_epoch_secs < self.expires_at_epoch_secs {
            let grace_exp = now_epoch_secs
                .saturating_add(ROTATED_TOKEN_GRACE_SECS)
                .min(new_exp);
            self.previous_token = Some(self.active_token.clone());
            self.previous_token_expires_at_epoch_secs = Some(grace_exp);
        } else {
            self.previous_token_expires_at_epoch_secs = None;
        }
        self.active_token.zeroize();
        self.active_token = new_token.clone();
        self.expires_at_epoch_secs = new_exp;
        Ok(new_token)
    }

    pub fn expire_now(&mut self) {
        self.expires_at_epoch_secs = 0;
        if let Some(mut stale) = self.previous_token.take() {
            stale.zeroize();
        }
        self.previous_token_expires_at_epoch_secs = Some(0);
    }
}

/// Isolated `mcp-http` audience credential state (`ADR-020` §1.3).
///
/// Strictly separated from `WebUser` `SessionTokenState`; never rotated via `X-P2A-Session-Rotated`.
#[derive(Clone)]
pub struct McpHttpTokenState {
    inner: SessionTokenState,
    source: McpTokenSource,
}

impl fmt::Debug for McpHttpTokenState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpHttpTokenState")
            .field("audience", &"mcp-http")
            .field("source", &self.source)
            .field("expires_at_epoch_secs", &self.inner.expires_at_epoch_secs)
            .finish()
    }
}

impl McpHttpTokenState {
    pub fn new(token: String, ttl_secs: u64) -> Self {
        Self::new_with_source(token, ttl_secs, McpTokenSource::Generated)
    }

    pub fn new_with_source(token: String, ttl_secs: u64, source: McpTokenSource) -> Self {
        Self::new_with_source_at(token, ttl_secs, source, unix_now_secs())
    }

    pub fn new_with_source_at(
        token: String,
        ttl_secs: u64,
        source: McpTokenSource,
        now_epoch_secs: u64,
    ) -> Self {
        Self {
            inner: SessionTokenState::new_at(token, ttl_secs, now_epoch_secs),
            source,
        }
    }

    pub fn verify(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.inner.verify(provided, now_epoch_secs)
    }

    pub fn rotate_at(&mut self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        self.inner.rotate_at(new_token, ttl_secs, now_epoch_secs);
        self.source = McpTokenSource::Generated;
    }

    pub fn expire_now(&mut self) {
        self.inner.expire_now();
    }

    pub fn snapshot(&self, now_epoch_secs: u64) -> McpTokenSnapshot {
        let grace = self
            .inner
            .previous_token_expires_at_epoch_secs
            .filter(|exp| self.inner.previous_token.is_some() && now_epoch_secs < *exp);
        McpTokenSnapshot {
            token: self.inner.active_token.clone(),
            expires_at_epoch_secs: self.inner.expires_at_epoch_secs,
            grace_expires_at_epoch_secs: grace,
            source: self.source,
        }
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
