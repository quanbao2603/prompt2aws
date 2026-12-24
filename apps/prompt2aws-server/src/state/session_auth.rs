//! `WebUser` session token (`X-P2A-Token`) rotation & verification sub-state (`S4-1`).

use std::sync::{Arc, RwLock};

use p2a_application::AppServices;
use p2a_ports::ClockPort;

use super::token_state::{
    SessionTokenCheck, SessionTokenState, SystemUnixClock, DEFAULT_SESSION_TOKEN_TTL_SECS,
    ROTATE_WINDOW_SECS,
};
use super::AuthEntropyHandle;
use crate::dto::ApiError;

struct SessionAuthInner {
    session_token: String,
    token_state: RwLock<SessionTokenState>,
    auth_handle: AuthEntropyHandle,
    clock: Arc<dyn ClockPort>,
}

impl std::fmt::Debug for SessionAuthInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionAuthState")
            .field("session_token", &"[REDACTED]")
            .field("token_state", &self.token_state)
            .field("auth_handle", &self.auth_handle)
            .field("clock", &"ClockPort")
            .finish()
    }
}

/// Narrow Axum `FromRef` sub-state managing `WebUser` session tokens, 300s rotation grace windows,
/// and CSPRNG token/nonce generation via `AuthModelFacade`.
#[derive(Debug, Clone)]
pub struct SessionAuthState {
    inner: Arc<SessionAuthInner>,
}

impl SessionAuthState {
    pub fn new(session_token: String, services: Arc<AppServices>) -> Self {
        Self::new_with_auth_handle(session_token, AuthEntropyHandle::new(services))
    }

    pub(crate) fn new_with_auth_handle(
        session_token: String,
        auth_handle: AuthEntropyHandle,
    ) -> Self {
        Self::new_with_clock(session_token, auth_handle, Arc::new(SystemUnixClock))
    }

    pub(crate) fn new_with_clock(
        session_token: String,
        auth_handle: AuthEntropyHandle,
        clock: Arc<dyn ClockPort>,
    ) -> Self {
        let token_state = SessionTokenState::new_at(
            session_token.clone(),
            DEFAULT_SESSION_TOKEN_TTL_SECS,
            clock.now_unix_secs(),
        );
        Self {
            inner: Arc::new(SessionAuthInner {
                session_token,
                token_state: RwLock::new(token_state),
                auth_handle,
                clock,
            }),
        }
    }

    pub fn now_epoch_secs(&self) -> u64 {
        self.inner.clock.now_unix_secs()
    }

    /// Generates a 128-bit CSPRNG hex nonce (e.g. for CSP script nonces).
    pub fn random_nonce_hex(&self) -> Result<String, ApiError> {
        self.inner
            .auth_handle
            .auth_model()
            .random_nonce_hex()
            .map_err(ApiError::from_app)
    }

    /// Returns the currently active (possibly rotated) session token for bootstrap injection (`P0-4`).
    pub fn active_session_token(&self) -> String {
        self.inner
            .token_state
            .read()
            .map(|guard| guard.active_token.clone())
            .unwrap_or_else(|_| self.inner.session_token.clone())
    }

    /// Rotates the active session token with a fresh TTL while keeping the previous token
    /// valid for at most 5 minutes (`ROTATED_TOKEN_GRACE_SECS = 300`, `P0-4`).
    pub fn rotate_session_token(&self, new_token: String, ttl_secs: u64) {
        self.rotate_session_token_at(new_token, ttl_secs, self.now_epoch_secs());
    }

    /// Deterministic rotation helper accepting an explicit `now_epoch_secs` timestamp.
    pub fn rotate_session_token_at(&self, new_token: String, ttl_secs: u64, now_epoch_secs: u64) {
        if let Ok(mut guard) = self.inner.token_state.write() {
            guard.rotate_at(new_token, ttl_secs, now_epoch_secs);
        }
    }

    /// Verifies a supplied `X-P2A-Token` header value in constant time against expiry/rotation state.
    pub fn verify_session_token(&self, provided: &str, now_epoch_secs: u64) -> bool {
        self.inner
            .token_state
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
        self.inner
            .token_state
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
        let new_token = self.inner.auth_handle.generate_token_256()?;
        let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
        let mut guard = self
            .inner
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
            .inner
            .token_state
            .write()
            .map_err(|_| "session token state lock poisoned".to_string())?;
        guard.maybe_rotate_near_expiry(
            provided,
            now_epoch_secs,
            &self.inner.auth_handle.auth_model(),
        )
    }

    /// Returns the active session token for HTML bootstrap injection, rotating via CSPRNG if the
    /// current token is already expired or within `ROTATE_WINDOW_SECS` of expiry (`F-R17-10`).
    pub fn ensure_bootstrap_session_token(&self, now_epoch_secs: u64) -> Result<String, String> {
        if let Ok(guard) = self.inner.token_state.read() {
            if now_epoch_secs
                < guard
                    .expires_at_epoch_secs
                    .saturating_sub(ROTATE_WINDOW_SECS)
            {
                return Ok(guard.active_token.clone());
            }
        }
        let mut guard = self
            .inner
            .token_state
            .write()
            .map_err(|_| "session token state lock poisoned".to_string())?;
        guard.ensure_bootstrap(now_epoch_secs, &self.inner.auth_handle.auth_model())
    }

    /// Expires the current session token (and any rotated grace token) immediately.
    pub fn expire_session_token_now(&self) {
        if let Ok(mut guard) = self.inner.token_state.write() {
            guard.expire_now();
        }
    }
}
