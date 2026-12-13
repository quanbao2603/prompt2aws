//! Process-scoped bearer token state for isolated `WebUser` (`X-P2A-Token`) and
//! `McpAgent` (`mcp_http_token`) credentials (`P0-4`, `F-R17-10`, `ADR-020` §1.3).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::middleware::{constant_time_eq, generate_session_token};

pub const DEFAULT_SESSION_TOKEN_TTL_SECS: u64 = 12 * 3600;
pub const DEFAULT_MCP_HTTP_TOKEN_TTL_SECS: u64 = 12 * 3600;
/// Window before token expiry during which an authenticated `WebUser` request triggers CSPRNG rotation (`F-R17-10`).
pub const ROTATE_WINDOW_SECS: u64 = 1800;
/// Grace window (5 minutes) during which a rotated `previous_token` remains accepted (`P0-4`).
pub const ROTATED_TOKEN_GRACE_SECS: u64 = 300;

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
            .field(
                "has_previous_token",
                &self.previous_token.as_ref().is_some(),
            )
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
        let now = unix_now_secs();
        Self {
            active_token: token,
            previous_token: None,
            previous_token_expires_at_epoch_secs: None,
            expires_at_epoch_secs: now.saturating_add(ttl_secs.max(60)),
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
        self.previous_token = Some(self.active_token.clone());
        self.previous_token_expires_at_epoch_secs = Some(grace_exp);
        self.active_token = new_token;
        self.expires_at_epoch_secs = new_exp;
    }

    pub fn maybe_rotate_near_expiry(
        &mut self,
        provided: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<String>, String> {
        if now_epoch_secs >= self.expires_at_epoch_secs {
            return Ok(None);
        }
        if now_epoch_secs
            >= self
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            let new_token = generate_session_token()?;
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

    pub fn ensure_bootstrap(&mut self, now_epoch_secs: u64) -> Result<String, String> {
        if now_epoch_secs
            < self
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            return Ok(self.active_token.clone());
        }
        let new_token = generate_session_token()?;
        let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
        if now_epoch_secs < self.expires_at_epoch_secs {
            let grace_exp = now_epoch_secs
                .saturating_add(ROTATED_TOKEN_GRACE_SECS)
                .min(new_exp);
            self.previous_token = Some(self.active_token.clone());
            self.previous_token_expires_at_epoch_secs = Some(grace_exp);
        } else {
            self.previous_token = None;
            self.previous_token_expires_at_epoch_secs = None;
        }
        self.active_token = new_token.clone();
        self.expires_at_epoch_secs = new_exp;
        Ok(new_token)
    }

    pub fn expire_now(&mut self) {
        self.expires_at_epoch_secs = 0;
        self.previous_token = None;
        self.previous_token_expires_at_epoch_secs = Some(0);
    }
}

/// Isolated `mcp-http` audience credential state (`ADR-020` §1.3).
///
/// Strictly separated from `WebUser` `SessionTokenState`; never rotated via `X-P2A-Session-Rotated`.
#[derive(Clone)]
pub struct McpHttpTokenState {
    inner: SessionTokenState,
}

impl fmt::Debug for McpHttpTokenState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpHttpTokenState")
            .field("audience", &"mcp-http")
            .field("expires_at_epoch_secs", &self.inner.expires_at_epoch_secs)
            .finish()
    }
}

impl McpHttpTokenState {
    pub fn new(token: String, ttl_secs: u64) -> Self {
        Self {
            inner: SessionTokenState::new(token, ttl_secs),
        }
    }

    pub fn verify(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.inner.verify(provided, now_epoch_secs)
    }

    pub fn rotate_at(&mut self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        self.inner.rotate_at(new_token, ttl_secs, now_epoch_secs);
    }

    pub fn expire_now(&mut self) {
        self.inner.expire_now();
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
