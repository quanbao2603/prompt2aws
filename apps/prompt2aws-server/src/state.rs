//! Shared server state holding injected `Arc<AppServices>`, in-memory AI proposal cache,
//! isolated session/MCP token states, optional `McpHttpBridge`, and bounded SSE broadcaster
//! (`AGENTS.md` §10, §15 & §16.0).
//!
//! Zero `p2a-infrastructure` or outbound adapter imports: all persistence, live catalog,
//! SVG icon resolution, BYOK/model profile management, and AI provider construction live
//! strictly behind `Arc<AppServices>`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use p2a_ai::SemanticHealStatus;
use p2a_application::{AiProposalPreview, AppServices, PolicyWaiver};
use p2a_ports::{ApprovalActor, ApprovalToken};
use tokio::sync::{broadcast, Notify};

use crate::dto::ApiError;
use crate::state_policy::{WorkspacePolicyOutcome, WorkspacePolicyTracker};
use crate::state_waivers::{read_bounded_waivers, write_waivers_atomic, WorkspaceWaiversSnapshot};
pub use crate::token_state::{
    unix_now_secs, McpHttpTokenState, McpTokenSnapshot, McpTokenSource, SessionTokenCheck,
    SessionTokenState, DEFAULT_MCP_HTTP_TOKEN_TTL_SECS, DEFAULT_SESSION_TOKEN_TTL_SECS,
    ROTATED_TOKEN_GRACE_SECS, ROTATE_WINDOW_SECS,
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
    pub(crate) mcp_bridge: RwLock<Option<Arc<prompt2aws_mcp::McpHttpBridge>>>,
    pub(crate) mcp_apps_enabled: AtomicBool,
    pub(crate) bound_port: AtomicU16,
    proposal_seq_counter: AtomicU64,
    pub static_web_dir: Option<PathBuf>,
    pub proposals: RwLock<BTreeMap<String, CachedProposal>>,
    committed_proposals: RwLock<VecDeque<String>>,
    pub events_tx: broadcast::Sender<String>,
    pub active_sse_streams: AtomicUsize,
    pub sse_notify: Notify,
    internal_doc_revisions: RwLock<BTreeMap<(String, u64), Instant>>,
    workspace_revision_digest: RwLock<Option<String>>,
    policy_tracker: RwLock<WorkspacePolicyTracker>,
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
            mcp_apps_enabled: AtomicBool::new(false),
            bound_port: AtomicU16::new(47831),
            proposal_seq_counter: AtomicU64::new(0),
            static_web_dir,
            proposals: RwLock::new(BTreeMap::new()),
            committed_proposals: RwLock::new(VecDeque::new()),
            events_tx,
            active_sse_streams: AtomicUsize::new(0),
            sse_notify: Notify::new(),
            internal_doc_revisions: RwLock::new(BTreeMap::new()),
            workspace_revision_digest: RwLock::new(None),
            policy_tracker: RwLock::new(WorkspacePolicyTracker::default()),
        })
    }

    pub fn set_workspace_root(&self, root: PathBuf) {
        if let Ok(mut guard) = self.policy_tracker.write() {
            guard.set_workspace_root(root);
        }
    }

    /// Resolves the active workspace policy `governance.monthly_budget_usd` ceiling using a
    /// single atomic snapshot per call; fails closed (`403`) on invalid/symlink/deleted policy.
    pub fn resolve_policy_budget_usd(&self) -> Result<Option<f64>, ApiError> {
        let mut guard = self.policy_tracker.write().map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "POLICY_LOCK_POISONED",
                "workspace policy lock unavailable",
                false,
            )
        })?;
        match guard.refresh_and_resolve()? {
            WorkspacePolicyOutcome::Absent => Ok(None),
            WorkspacePolicyOutcome::Loaded { spec } => Ok(spec.governance.monthly_budget_usd),
            WorkspacePolicyOutcome::FailedClosed { code, message } => Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                code,
                message,
                false,
            )),
        }
    }

    /// Loads workspace policy `governance.default_waivers_file` and any configured waivers (`W-P2-1`).
    pub fn load_workspace_waivers_snapshot(&self) -> Result<WorkspaceWaiversSnapshot, ApiError> {
        let mut guard = self.policy_tracker.write().map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "POLICY_LOCK_POISONED",
                "workspace policy lock unavailable",
                false,
            )
        })?;
        let (root_opt, outcome) = guard.resolve_snapshot()?;
        let rel_opt = match outcome {
            WorkspacePolicyOutcome::Absent => None,
            WorkspacePolicyOutcome::Loaded { spec } => spec.governance.default_waivers_file,
            WorkspacePolicyOutcome::FailedClosed { code, message } => {
                return Err(ApiError::new(
                    axum::http::StatusCode::FORBIDDEN,
                    code,
                    message,
                    false,
                ));
            }
        };
        let (Some(root), Some(rel_path)) = (root_opt, rel_opt) else {
            return Ok(WorkspaceWaiversSnapshot {
                configured: false,
                default_waivers_file: None,
                file_exists: false,
                waivers: Vec::new(),
            });
        };
        let (file_exists, waivers) = read_bounded_waivers(&root, &rel_path)?;
        Ok(WorkspaceWaiversSnapshot {
            configured: true,
            default_waivers_file: Some(rel_path),
            file_exists,
            waivers,
        })
    }

    /// Atomically updates `governance.default_waivers_file` under `WorkspaceLeasePort` (`W-P2-1`).
    pub fn mutate_workspace_waivers<F>(
        &self,
        now_epoch_secs: u64,
        nonce: &str,
        mutate_fn: F,
    ) -> Result<(String, Vec<PolicyWaiver>), ApiError>
    where
        F: FnOnce(&mut Vec<PolicyWaiver>) -> Result<(), ApiError>,
    {
        let _lease = self
            .services
            .acquire_workspace_write_lease("web-waivers", now_epoch_secs, 15)
            .map_err(ApiError::from_app)?;
        let mut guard = self.policy_tracker.write().map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "POLICY_LOCK_POISONED",
                "workspace policy lock unavailable",
                false,
            )
        })?;
        let (root_opt, outcome) = guard.resolve_snapshot()?;
        let rel_opt = match outcome {
            WorkspacePolicyOutcome::Absent => None,
            WorkspacePolicyOutcome::Loaded { spec } => spec.governance.default_waivers_file,
            WorkspacePolicyOutcome::FailedClosed { code, message } => {
                return Err(ApiError::new(
                    axum::http::StatusCode::FORBIDDEN,
                    code,
                    message,
                    false,
                ));
            }
        };
        let (Some(root), Some(rel_path)) = (root_opt, rel_opt) else {
            return Err(ApiError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "WAIVERS_NOT_CONFIGURED",
                "governance.default_waivers_file is not configured in .prompt2aws/mcp-policy.yaml",
                false,
            ));
        };
        let (_, mut waivers) = read_bounded_waivers(&root, &rel_path)?;
        mutate_fn(&mut waivers)?;
        let saved = write_waivers_atomic(&root, &rel_path, waivers, nonce)?;
        Ok((rel_path, saved))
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

    pub fn set_workspace_revision_digest(&self, digest: String) {
        if let Ok(mut guard) = self.workspace_revision_digest.write() {
            *guard = Some(digest);
        }
    }

    pub fn workspace_revision_digest(&self) -> Option<String> {
        self.workspace_revision_digest
            .read()
            .ok()
            .and_then(|g| g.clone())
    }
}
