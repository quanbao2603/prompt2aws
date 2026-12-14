//! Process-scoped bearer token state for isolated `WebUser` (`X-P2A-Token`) and
//! `McpAgent` (`mcp_http_token`) credentials (`P0-4`, `F-R17-10`, `ADR-020` §1.3).

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use zeroize::Zeroize;

use crate::middleware::{constant_time_eq, generate_session_token};
use crate::runtime_descriptor::is_reparse_or_symlink;

pub const DEFAULT_SESSION_TOKEN_TTL_SECS: u64 = 12 * 3600;
pub const DEFAULT_MCP_HTTP_TOKEN_TTL_SECS: u64 = 12 * 3600;
/// Window before token expiry during which an authenticated `WebUser` request triggers CSPRNG rotation (`F-R17-10`).
pub const ROTATE_WINDOW_SECS: u64 = 1800;
/// Grace window (5 minutes) during which a rotated `previous_token` remains accepted (`P0-4`).
pub const ROTATED_TOKEN_GRACE_SECS: u64 = 300;
/// Maximum byte size allowed for `--mcp-http-token-file` (`M-P0-3`).
pub const MAX_MCP_TOKEN_FILE_BYTES: usize = 128;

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
        Self {
            inner: SessionTokenState::new(token, ttl_secs),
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

/// Validates canonical 64-char lowercase hex representing a 32-byte secret (`M-P0-3`).
/// Rejects whitespace, control characters, uppercase hex, or non-hex bytes without leaking input.
pub fn validate_canonical_mcp_token(raw: &str) -> Result<String, String> {
    if raw.len() != 64 || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(
            "MCP HTTP token must be exactly 64 lowercase hexadecimal characters (32 bytes, no whitespace or control characters)"
                .to_string(),
        );
    }
    let mut decoded = hex::decode(raw).map_err(|_| {
        "MCP HTTP token must decode cleanly as 32 lowercase hexadecimal bytes".to_string()
    })?;
    let len_ok = decoded.len() == 32;
    decoded.zeroize();
    if !len_ok {
        return Err("MCP HTTP token must decode to exactly 32 bytes".to_string());
    }
    Ok(raw.to_string())
}

/// Loads and validates `mcp_http_token` from an environment variable name (`M-P0-3`).
pub fn load_mcp_http_token_from_env(var_name: &str) -> Result<String, String> {
    let trimmed_var = var_name.trim();
    if trimmed_var.is_empty()
        || trimmed_var.contains('=')
        || trimmed_var.chars().any(char::is_control)
    {
        return Err("Invalid --mcp-http-token-env variable name".to_string());
    }
    let mut val = std::env::var(trimmed_var).map_err(|_| {
        format!("Environment variable '{trimmed_var}' for --mcp-http-token-env is unset or not valid UTF-8")
    })?;
    let res = validate_canonical_mcp_token(&val);
    val.zeroize();
    res
}

/// Loads and validates `mcp_http_token` from a bounded, non-symlink/reparse single-line file (`M-P0-3`).
pub fn load_mcp_http_token_from_file(path: &Path) -> Result<String, String> {
    let path_str = path.to_string_lossy();
    if path_str.is_empty() || path_str.contains('\0') {
        return Err("Invalid --mcp-http-token-file path".to_string());
    }
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(ancestor) {
            if is_reparse_or_symlink(&meta) {
                return Err(format!(
                    "MCP HTTP token file ancestor '{}' cannot be a symlink or reparse point",
                    ancestor.display()
                ));
            }
        }
    }
    let link_meta = fs::symlink_metadata(path).map_err(|err| {
        format!(
            "Failed to inspect MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err(format!(
            "MCP HTTP token file '{}' must be a regular non-symlink file",
            path.display()
        ));
    }
    if link_meta.len() > MAX_MCP_TOKEN_FILE_BYTES as u64 {
        return Err(format!(
            "MCP HTTP token file '{}' exceeds {} bytes",
            path.display(),
            MAX_MCP_TOKEN_FILE_BYTES
        ));
    }
    let file = File::open(path).map_err(|err| {
        format!(
            "Failed to open MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    let handle_meta = file.metadata().map_err(|err| {
        format!(
            "Failed to read metadata for MCP HTTP token file '{}': {err}",
            path.display()
        )
    })?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(format!(
            "MCP HTTP token file '{}' changed to non-regular or symlink file",
            path.display()
        ));
    }
    verify_token_file_permissions(path, &handle_meta)?;

    let mut raw_bytes = Vec::with_capacity(MAX_MCP_TOKEN_FILE_BYTES + 1);
    file.take((MAX_MCP_TOKEN_FILE_BYTES + 1) as u64)
        .read_to_end(&mut raw_bytes)
        .map_err(|err| {
            format!(
                "Failed to read MCP HTTP token file '{}': {err}",
                path.display()
            )
        })?;
    if raw_bytes.len() > MAX_MCP_TOKEN_FILE_BYTES {
        raw_bytes.zeroize();
        return Err(format!(
            "MCP HTTP token file '{}' exceeds {} bytes",
            path.display(),
            MAX_MCP_TOKEN_FILE_BYTES
        ));
    }
    let mut text = match String::from_utf8(raw_bytes) {
        Ok(s) => s,
        Err(err) => {
            let mut bytes = err.into_bytes();
            bytes.zeroize();
            return Err("MCP HTTP token file must be valid UTF-8".to_string());
        }
    };
    let line = strip_single_trailing_newline(&text);
    let res = validate_canonical_mcp_token(line);
    text.zeroize();
    res
}

fn strip_single_trailing_newline(s: &str) -> &str {
    if let Some(without_lf) = s.strip_suffix('\n') {
        without_lf.strip_suffix('\r').unwrap_or(without_lf)
    } else {
        s
    }
}

#[cfg(unix)]
fn verify_token_file_permissions(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode() & 0o777;
    if (mode & 0o077) != 0 {
        return Err(format!(
            "MCP HTTP token file '{}' permissions ({:03o}) are too permissive; require owner-only 0600",
            path.display(),
            mode
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_token_file_permissions(_path: &Path, _meta: &fs::Metadata) -> Result<(), String> {
    // Windows: symlink/reparse & regular-file checks above run fail-closed without unsafe Win32 FFI
    // (Gate 3 forbids unsafe) or spawning icacls.exe (Gate 5 forbids Command::new outside iac_sandbox).
    Ok(())
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
