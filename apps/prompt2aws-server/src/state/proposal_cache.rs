//! Bounded in-memory AI/autofix proposal preview cache and replay tombstones (`S4-1`).

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use p2a_ai::SemanticHealStatus;
use p2a_application::facades::AiArchitectFacade;
use p2a_application::AiProposalPreview;
use p2a_ports::{ApprovalActor, ApprovalToken};

const MAX_CACHED_PROPOSALS: usize = 64;
const MAX_COMMITTED_PROPOSAL_IDS: usize = 256;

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

#[derive(Debug, Default)]
struct ProposalCacheInner {
    proposal_seq_counter: AtomicU64,
    proposals: RwLock<BTreeMap<String, CachedProposal>>,
    committed_proposals: RwLock<VecDeque<String>>,
}

/// Narrow Axum `FromRef` sub-state managing bounded FIFO AI proposal previews and committed replay tombstones.
#[derive(Debug, Clone, Default)]
pub struct ProposalCacheState {
    inner: Arc<ProposalCacheInner>,
}

impl ProposalCacheState {
    pub fn new() -> Self {
        Self::default()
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
        let sequence = self
            .inner
            .proposal_seq_counter
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        if let Ok(mut map) = self.inner.proposals.write() {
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

    /// Issues an approval token when `preview.status == ReadyForApproval` and caches the proposal.
    pub fn cache_and_sign_proposal(
        &self,
        ai: &AiArchitectFacade<'_>,
        preview: AiProposalPreview,
        now: u64,
        pending_chat: Option<PendingChatMetadata>,
    ) -> String {
        let token = if preview.status == SemanticHealStatus::ReadyForApproval {
            ai.issue_signed_ai_token(&preview, ApprovalActor::WebUser)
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
        self.inner
            .proposals
            .read()
            .ok()
            .and_then(|map| map.get(proposal_id).cloned())
    }

    /// Returns true if `proposal_id` was already committed in this session (replay detection).
    pub fn is_proposal_committed(&self, proposal_id: &str) -> bool {
        self.inner
            .committed_proposals
            .read()
            .ok()
            .is_some_and(|q| q.iter().any(|id| id == proposal_id))
    }

    /// Removes a committed proposal from the pending cache and records its ID for replay rejection.
    pub fn mark_proposal_committed(&self, proposal_id: &str) {
        if let Ok(mut map) = self.inner.proposals.write() {
            map.remove(proposal_id);
        }
        if let Ok(mut committed) = self.inner.committed_proposals.write() {
            if !committed.iter().any(|id| id == proposal_id) {
                while committed.len() >= MAX_COMMITTED_PROPOSAL_IDS {
                    committed.pop_front();
                }
                committed.push_back(proposal_id.to_string());
            }
        }
    }
}
