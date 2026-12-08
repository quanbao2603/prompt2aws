//! Shared server state holding injected `Arc<AppServices>`, in-memory AI proposal cache,
//! session token rotation state, and bounded SSE broadcaster (`AGENTS.md` §10, §15 & §16.0).
//!
//! Zero `p2a-infrastructure` or outbound adapter imports: all persistence, live catalog,
//! SVG icon resolution, BYOK/model profile management, and AI provider construction live
//! strictly behind `Arc<AppServices>`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use p2a_ai::SemanticHealStatus;
use p2a_application::{AiProposalPreview, AppServices};
use p2a_ports::{ApprovalActor, ApprovalToken};
use tokio::sync::{broadcast, Notify};

use crate::middleware::constant_time_eq;

pub const MAX_CONCURRENT_SSE_STREAMS: usize = 16;
pub const DEFAULT_SESSION_TOKEN_TTL_SECS: u64 = 12 * 3600;
/// Window before token expiry during which an authenticated request triggers CSPRNG rotation (`F-R17-10`).
pub const ROTATE_WINDOW_SECS: u64 = 1800;
/// Grace window (5 minutes) during which a rotated `previous_token` remains accepted (`P0-4`).
pub const ROTATED_TOKEN_GRACE_SECS: u64 = 300;
const MAX_CACHED_PROPOSALS: usize = 64;
const MAX_COMMITTED_PROPOSAL_IDS: usize = 256;
const MAX_INTERNAL_DOC_REVISIONS: usize = 512;
const INTERNAL_REVISION_SUPPRESS_TTL: Duration = Duration::from_secs(10);

/// Result of verifying a client-supplied `X-P2A-Token` against `SessionTokenState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTokenCheck {
    Invalid,
    Active { near_expiry: bool },
    Grace { active_token: String },
}

/// Process/session-scoped bearer token state supporting expiry and bounded 5-minute rotation (`P0-4`).
#[derive(Debug, Clone)]
pub struct SessionTokenState {
    pub active_token: String,
    pub previous_token: Option<String>,
    pub previous_token_expires_at_epoch_secs: Option<u64>,
    pub expires_at_epoch_secs: u64,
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
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct PendingChatMetadata {
    pub user_prompt_redacted: String,
    pub assistant_summary_redacted: String,
    pub model_id: Option<String>,
    pub user_created_at: u64,
}

#[derive(Debug, Clone)]
pub struct CachedProposal {
    pub preview: AiProposalPreview,
    pub token: Option<ApprovalToken>,
    pub created_at_epoch_secs: u64,
    pub sequence: u64,
    pub pending_chat: Option<PendingChatMetadata>,
}

/// Thread-safe server application state shared across Axum routes.
pub struct ServerState {
    pub services: Arc<AppServices>,
    pub session_token: String,
    pub token_state: RwLock<SessionTokenState>,
    proposal_seq_counter: AtomicU64,
    pub static_web_dir: Option<PathBuf>,
    pub proposals: RwLock<BTreeMap<String, CachedProposal>>,
    committed_proposals: RwLock<VecDeque<String>>,
    pub events_tx: broadcast::Sender<String>,
    pub active_sse_streams: AtomicUsize,
    pub sse_notify: Notify,
    internal_doc_revisions: RwLock<BTreeMap<(String, u64), Instant>>,
}

impl std::fmt::Debug for ServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerState")
            .field("services", &self.services)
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
        services: Arc<AppServices>,
        session_token: String,
        static_web_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(64);
        let token_state =
            SessionTokenState::new(session_token.clone(), DEFAULT_SESSION_TOKEN_TTL_SECS);
        Arc::new(Self {
            services,
            session_token,
            token_state: RwLock::new(token_state),
            proposal_seq_counter: AtomicU64::new(0),
            static_web_dir,
            proposals: RwLock::new(BTreeMap::new()),
            committed_proposals: RwLock::new(VecDeque::new()),
            events_tx,
            active_sse_streams: AtomicUsize::new(0),
            sse_notify: Notify::new(),
            internal_doc_revisions: RwLock::new(BTreeMap::new()),
        })
    }

    /// Inserts a proposal into the bounded in-memory cache using FIFO eviction ordered by
    /// `(created_at_epoch_secs, sequence)` instead of lexicographic proposal ID (`P0-2`).
    pub fn insert_proposal(
        &self,
        proposal_id: String,
        preview: AiProposalPreview,
        token: Option<ApprovalToken>,
        created_at_epoch_secs: u64,
    ) {
        self.insert_proposal_with_chat(proposal_id, preview, token, created_at_epoch_secs, None);
    }

    /// Inserts a proposal paired with optional deferred chat metadata (used by `/documents/generate`
    /// so `ai_chat_messages.document_id` FK rows are only written once `/ai/commit` saves the document).
    pub fn insert_proposal_with_chat(
        &self,
        proposal_id: String,
        preview: AiProposalPreview,
        token: Option<ApprovalToken>,
        created_at_epoch_secs: u64,
        pending_chat: Option<PendingChatMetadata>,
    ) {
        let sequence = self.proposal_seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut map) = self.proposals.write() {
            while map.len() >= MAX_CACHED_PROPOSALS && !map.contains_key(&proposal_id) {
                let oldest_key = map
                    .iter()
                    .min_by_key(|(_, v)| (v.created_at_epoch_secs, v.sequence))
                    .map(|(k, _)| k.clone());
                let Some(evict_id) = oldest_key else {
                    break;
                };
                map.remove(&evict_id);
            }
            map.insert(
                proposal_id,
                CachedProposal {
                    preview,
                    token,
                    created_at_epoch_secs,
                    sequence,
                    pending_chat,
                },
            );
        }
    }

    pub fn cache_and_sign_proposal(
        &self,
        preview: AiProposalPreview,
        now: u64,
        pending_chat: Option<PendingChatMetadata>,
    ) -> String {
        let token = if preview.status == SemanticHealStatus::ReadyForApproval {
            self.services
                .issue_signed_ai_token(&preview, ApprovalActor::WebUser)
                .ok()
        } else {
            None
        };
        let proposal_id = preview.provenance.proposal_id.clone();
        self.insert_proposal_with_chat(proposal_id.clone(), preview, token, now, pending_chat);
        proposal_id
    }

    /// Clones a pending proposal without removing it (so failed commits / 409 conflicts never burn it).
    pub fn get_proposal(&self, proposal_id: &str) -> Option<CachedProposal> {
        self.proposals
            .read()
            .ok()
            .and_then(|map| map.get(proposal_id).cloned())
    }

    /// Returns true if `proposal_id` was already committed in this session (replay detection).
    pub fn is_proposal_committed(&self, proposal_id: &str) -> bool {
        self.committed_proposals
            .read()
            .ok()
            .is_some_and(|q| q.iter().any(|id| id == proposal_id))
    }

    /// Removes a committed proposal from the pending cache and records its ID for replay rejection.
    pub fn mark_proposal_committed(&self, proposal_id: &str) {
        if let Ok(mut map) = self.proposals.write() {
            map.remove(proposal_id);
        }
        if let Ok(mut committed) = self.committed_proposals.write() {
            if !committed.iter().any(|id| id == proposal_id) {
                while committed.len() >= MAX_COMMITTED_PROPOSAL_IDS {
                    committed.pop_front();
                }
                committed.push_back(proposal_id.to_string());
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
            let new_exp = now_epoch_secs.saturating_add(ttl_secs.max(60));
            let grace_exp = now_epoch_secs
                .saturating_add(ROTATED_TOKEN_GRACE_SECS)
                .min(new_exp);
            guard.previous_token = Some(guard.active_token.clone());
            guard.previous_token_expires_at_epoch_secs = Some(grace_exp);
            guard.active_token = new_token;
            guard.expires_at_epoch_secs = new_exp;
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
        let grace_exp = now_epoch_secs
            .saturating_add(ROTATED_TOKEN_GRACE_SECS)
            .min(new_exp);
        guard.previous_token = Some(guard.active_token.clone());
        guard.previous_token_expires_at_epoch_secs = Some(grace_exp);
        guard.active_token = new_token.clone();
        guard.expires_at_epoch_secs = new_exp;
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
        if now_epoch_secs >= guard.expires_at_epoch_secs {
            return Ok(None);
        }
        if now_epoch_secs
            >= guard
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            let new_token = crate::middleware::generate_session_token()?;
            let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
            let grace_exp = now_epoch_secs
                .saturating_add(ROTATED_TOKEN_GRACE_SECS)
                .min(new_exp);
            guard.previous_token = Some(guard.active_token.clone());
            guard.previous_token_expires_at_epoch_secs = Some(grace_exp);
            guard.active_token = new_token.clone();
            guard.expires_at_epoch_secs = new_exp;
            return Ok(Some(new_token));
        }
        if !constant_time_eq(provided.as_bytes(), guard.active_token.as_bytes()) {
            return Ok(Some(guard.active_token.clone()));
        }
        Ok(None)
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
        if now_epoch_secs
            < guard
                .expires_at_epoch_secs
                .saturating_sub(ROTATE_WINDOW_SECS)
        {
            return Ok(guard.active_token.clone());
        }
        let new_token = crate::middleware::generate_session_token()?;
        let new_exp = now_epoch_secs.saturating_add(DEFAULT_SESSION_TOKEN_TTL_SECS);
        if now_epoch_secs < guard.expires_at_epoch_secs {
            let grace_exp = now_epoch_secs
                .saturating_add(ROTATED_TOKEN_GRACE_SECS)
                .min(new_exp);
            guard.previous_token = Some(guard.active_token.clone());
            guard.previous_token_expires_at_epoch_secs = Some(grace_exp);
        } else {
            guard.previous_token = None;
            guard.previous_token_expires_at_epoch_secs = None;
        }
        guard.active_token = new_token.clone();
        guard.expires_at_epoch_secs = new_exp;
        Ok(new_token)
    }

    /// Expires the current session token (and any rotated grace token) immediately.
    pub fn expire_session_token_now(&self) {
        if let Ok(mut guard) = self.token_state.write() {
            guard.expires_at_epoch_secs = 0;
            guard.previous_token = None;
            guard.previous_token_expires_at_epoch_secs = Some(0);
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

    /// Records a `(document_id, revision)` mutated internally by this HTTP server so `wal_watcher`
    /// suppresses self-echo for ~10 seconds (`WLP-3`).
    pub fn record_internal_doc_revision(&self, doc_id: &str, revision: u64) {
        let now = Instant::now();
        if let Ok(mut guard) = self.internal_doc_revisions.write() {
            guard.retain(|_, ts| {
                now.saturating_duration_since(*ts) <= INTERNAL_REVISION_SUPPRESS_TTL
            });
            while guard.len() >= MAX_INTERNAL_DOC_REVISIONS {
                let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, ts)| *ts)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                guard.remove(&oldest);
            }
            guard.insert((doc_id.to_string(), revision), now);
        }
    }

    /// Returns `true` if `(doc_id, revision)` was recently mutated by this HTTP server.
    pub fn is_recent_internal_revision(&self, doc_id: &str, revision: u64) -> bool {
        let now = Instant::now();
        self.internal_doc_revisions
            .read()
            .ok()
            .and_then(|guard| guard.get(&(doc_id.to_string(), revision)).copied())
            .is_some_and(|ts| now.saturating_duration_since(ts) <= INTERNAL_REVISION_SUPPRESS_TTL)
    }
}
