//! Shared server state holding injected `Arc<AppServices>`, in-memory AI proposal cache,
//! isolated session/MCP token states, optional `McpHttpBridge`, and bounded SSE broadcaster
//! (`AGENTS.md` §10, §15 & §16.0).
//!
//! Zero `p2a-infrastructure` or outbound adapter imports: all persistence, live catalog,
//! SVG icon resolution, BYOK/model profile management, and AI provider construction live
//! strictly behind `Arc<AppServices>`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use p2a_ai::SemanticHealStatus;
use p2a_application::{AiProposalPreview, AppServices};
use p2a_ports::{ApprovalActor, ApprovalToken};
use tokio::sync::{broadcast, Notify};

pub use crate::token_state::{
    unix_now_secs, McpHttpTokenState, SessionTokenCheck, SessionTokenState,
    DEFAULT_MCP_HTTP_TOKEN_TTL_SECS, DEFAULT_SESSION_TOKEN_TTL_SECS, ROTATED_TOKEN_GRACE_SECS,
    ROTATE_WINDOW_SECS,
};

pub const MAX_CONCURRENT_SSE_STREAMS: usize = 16;
const MAX_CACHED_PROPOSALS: usize = 64;
const MAX_COMMITTED_PROPOSAL_IDS: usize = 256;
const MAX_INTERNAL_DOC_REVISIONS: usize = 512;
const INTERNAL_REVISION_SUPPRESS_TTL: Duration = Duration::from_secs(10);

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
    pub(crate) mcp_token_state: RwLock<Option<McpHttpTokenState>>,
    #[cfg(feature = "mcp-http")]
    mcp_bridge: RwLock<Option<Arc<prompt2aws_mcp::McpHttpBridge>>>,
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
            .field("mcp_http_enabled", &self.is_mcp_http_enabled())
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
            mcp_token_state: RwLock::new(None),
            #[cfg(feature = "mcp-http")]
            mcp_bridge: RwLock::new(None),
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

    /// Enables the opt-in Streamable HTTP `/mcp` bridge and binds its dedicated `mcp_http_token`.
    #[cfg(feature = "mcp-http")]
    pub fn enable_mcp_http(
        &self,
        bridge: Arc<prompt2aws_mcp::McpHttpBridge>,
        mcp_http_token: String,
    ) {
        if let Ok(mut guard) = self.mcp_bridge.write() {
            *guard = Some(bridge);
        }
        self.set_mcp_http_token(mcp_http_token);
    }

    /// Configures an isolated `mcp_http_token` in state (audience `mcp-http`).
    pub fn set_mcp_http_token(&self, mcp_http_token: String) {
        if let Ok(mut guard) = self.mcp_token_state.write() {
            *guard = Some(McpHttpTokenState::new(
                mcp_http_token,
                DEFAULT_MCP_HTTP_TOKEN_TTL_SECS,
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

    /// Expires the active `mcp_http_token` (and grace window) immediately.
    pub fn expire_mcp_http_token_now(&self) {
        if let Ok(mut guard) = self.mcp_token_state.write() {
            if let Some(st) = guard.as_mut() {
                st.expire_now();
            }
        }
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
