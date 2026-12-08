//! In-process versioned desktop IPC command bridge (`apps/prompt2aws-desktop`, `phase-9` §2).
//!
//! Architectural & security invariants:
//! - Calls `p2a_application::AppServices` in-process without opening any TCP port by default.
//! - Confines all file exports strictly to the allowlisted workspace root with atomic writes.
//! - Keeps AI/autofix `ApprovalToken`s strictly in-process behind a CSPRNG `ApprovalTokenGuard`.
//! - Versioned IPC envelope (`ipc_version = "v1"`) with strict error mapping.

mod commands_ai_gov;
mod commands_docs;
mod commands_history;
mod commands_mcp;
mod commands_pages;
mod commands_workbench;
mod workspace_fs;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ai::SemanticHealStatus;
use p2a_application::{
    AiArchitectureService, AiProposalPreview, AppServices, ApplicationError,
    WorkspaceDocumentService,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalActor, NetworkState, PortError};
use p2a_schema::AiSelection;
use p2a_security_core::ApprovalTokenGuard;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use commands_workbench::{DesktopDriftSyncApplyRequest, DesktopSaveSessionModelRequest};
pub use p2a_ports::ApprovalToken;

pub const DESKTOP_IPC_VERSION: &str = "v1";
pub const API_CONTRACT_VERSION: &str = "v1";
const MAX_CACHED_PROPOSALS: usize = 64;
const MAX_COMMITTED_PROPOSAL_IDS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopIpcResponse {
    pub ipc_version: String,
    pub ok: bool,
    pub network_state: NetworkState,
    pub data: Option<Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl DesktopIpcResponse {
    pub(crate) fn ok(data: Value) -> Self {
        Self {
            ipc_version: DESKTOP_IPC_VERSION.to_string(),
            ok: true,
            network_state: NetworkState::LocalOnly,
            data: Some(data),
            error_code: None,
            error_message: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ipc_version: DESKTOP_IPC_VERSION.to_string(),
            ok: false,
            network_state: NetworkState::LocalOnly,
            data: None,
            error_code: Some(code.into()),
            error_message: Some(message.into()),
        }
    }

    pub(crate) fn from_app(err: ApplicationError) -> Self {
        Self::err(err.error_code(), err.to_string())
    }

    pub(crate) fn from_app_approval(err: ApplicationError) -> Self {
        match &err {
            ApplicationError::ApprovalRejected { reason } => {
                let lower = reason.to_ascii_lowercase();
                if !lower.contains("signature")
                    && !lower.contains("mismatch")
                    && !lower.contains("expired")
                    && !lower.contains("nonce")
                    && !lower.contains("denied")
                    && !lower.contains("replay")
                    && !lower.contains("already been consumed")
                    && !lower.contains("invalid approval token")
                {
                    Self::err("APP_APPROVAL_REQUIRED", err.to_string())
                } else {
                    Self::from_app(err)
                }
            }
            _ => Self::from_app(err),
        }
    }

    pub(crate) fn from_res(res: Result<Value, Self>) -> Self {
        match res {
            Ok(v) => Self::ok(v),
            Err(r) => r,
        }
    }
}

impl From<ApplicationError> for DesktopIpcResponse {
    fn from(err: ApplicationError) -> Self {
        Self::from_app(err)
    }
}

impl From<PortError> for DesktopIpcResponse {
    fn from(err: PortError) -> Self {
        Self::from_app(ApplicationError::Port(err))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DesktopAiSelectionDto {
    #[serde(default, alias = "selected_containers")]
    pub container_ids: Vec<String>,
    #[serde(default, alias = "selected_nodes")]
    pub node_ids: Vec<String>,
    #[serde(default, alias = "selected_edges")]
    pub edge_ids: Vec<String>,
}

impl From<DesktopAiSelectionDto> for AiSelection {
    fn from(d: DesktopAiSelectionDto) -> Self {
        Self {
            container_ids: d.container_ids,
            node_ids: d.node_ids,
            edge_ids: d.edge_ids,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopAiImageDto {
    pub mime_type: String,
    pub base64_data: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DesktopAiProposeRequest {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub document_title: Option<String>,
    #[serde(default)]
    pub is_generate: Option<bool>,
    #[serde(default)]
    pub page_id: Option<String>,
    pub prompt: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub selection: DesktopAiSelectionDto,
    #[serde(default)]
    pub max_heal_rounds: Option<u8>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub image: Option<DesktopAiImageDto>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingChatMetadata {
    pub user_prompt_redacted: String,
    pub assistant_summary_redacted: String,
    pub model_id: Option<String>,
    pub user_created_at: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedDesktopProposal {
    pub preview: AiProposalPreview,
    pub guard_token: Option<ApprovalToken>,
    pub service_token: Option<ApprovalToken>,
    pub created_at_epoch_secs: u64,
    pub sequence: u64,
    pub pending_chat: Option<PendingChatMetadata>,
}

/// Stateful in-process desktop command dispatcher backed strictly by `Arc<AppServices>`,
/// an OS-CSPRNG `ApprovalTokenGuard`, and a confined workspace directory allowlist.
#[derive(Debug)]
pub struct DesktopIpcBridge {
    services: Arc<AppServices>,
    workspace_dir: PathBuf,
    approval_guard: Result<ApprovalTokenGuard, String>,
    proposal_seq_counter: AtomicU64,
    proposals: Mutex<HashMap<String, CachedDesktopProposal>>,
    committed_proposals: Mutex<HashMap<String, u64>>,
}

impl DesktopIpcBridge {
    pub fn new(services: Arc<AppServices>, workspace_dir: PathBuf) -> Self {
        let approval_guard = services
            .create_ephemeral_approval_guard()
            .map_err(|err| err.to_string());
        Self {
            services,
            workspace_dir,
            approval_guard,
            proposal_seq_counter: AtomicU64::new(0),
            proposals: Mutex::new(HashMap::new()),
            committed_proposals: Mutex::new(HashMap::new()),
        }
    }

    pub fn from_container(container: &AppContainer) -> Self {
        Self::new(container.services(), container.config.workspace_dir.clone())
    }

    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    pub(crate) fn ws(&self) -> WorkspaceDocumentService<'_> {
        self.services.workspace()
    }

    pub(crate) fn workspace_dir(&self) -> &PathBuf {
        &self.workspace_dir
    }

    pub fn cmd_health(&self) -> DesktopIpcResponse {
        let catalog = self.services.catalog.snapshot();
        DesktopIpcResponse::ok(json!({
            "api_version": API_CONTRACT_VERSION,
            "status": "ok",
            "mode": "desktop-ipc",
            "network_state": NetworkState::LocalOnly,
            "catalog_asset_mode": catalog.asset_mode().as_str(),
            "catalog_total_icons": catalog.catalog().icons.len(),
            "catalog_release_date": catalog.catalog().source.release_date,
        }))
    }

    pub(crate) fn cache_and_sign_proposal(
        &self,
        preview: AiProposalPreview,
        now: u64,
        pending_chat: Option<PendingChatMetadata>,
    ) -> Result<String, DesktopIpcResponse> {
        let (guard_token, service_token) = if preview.status == SemanticHealStatus::ReadyForApproval
        {
            let guard = self
                .approval_guard
                .as_ref()
                .map_err(|e| DesktopIpcResponse::err("SECURITY_RNG_ERROR", e.clone()))?;
            let g_tok = AiArchitectureService::issue_signed_approval_token(
                &preview,
                ApprovalActor::WebUser,
                guard,
            )?;
            let s_tok = self
                .services
                .issue_signed_ai_token(&preview, ApprovalActor::WebUser)?;
            (Some(g_tok), Some(s_tok))
        } else {
            (None, None)
        };
        let proposal_id = preview.provenance.proposal_id.clone();
        let sequence = self.proposal_seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let Ok(mut map) = self.proposals.lock() else {
            return Err(DesktopIpcResponse::err(
                "DESKTOP_LOCK_POISONED",
                "proposal cache lock poisoned",
            ));
        };
        while map.len() >= MAX_CACHED_PROPOSALS && !map.contains_key(&proposal_id) {
            let Some(evict) = map
                .iter()
                .min_by_key(|(_, v)| (v.created_at_epoch_secs, v.sequence))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            map.remove(&evict);
        }
        map.insert(
            proposal_id.clone(),
            CachedDesktopProposal {
                preview,
                guard_token,
                service_token,
                created_at_epoch_secs: now,
                sequence,
                pending_chat,
            },
        );
        Ok(proposal_id)
    }

    pub(crate) fn get_proposal(&self, proposal_id: &str) -> Option<CachedDesktopProposal> {
        self.proposals
            .lock()
            .ok()
            .and_then(|map| map.get(proposal_id).cloned())
    }

    pub(crate) fn is_proposal_committed(&self, proposal_id: &str) -> bool {
        self.committed_proposals
            .lock()
            .ok()
            .is_some_and(|map| map.contains_key(proposal_id))
    }

    pub(crate) fn mark_proposal_committed(&self, proposal_id: &str) {
        if let Ok(mut map) = self.proposals.lock() {
            map.remove(proposal_id);
        }
        let seq = self.proposal_seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut committed) = self.committed_proposals.lock() {
            while committed.len() >= MAX_COMMITTED_PROPOSAL_IDS
                && !committed.contains_key(proposal_id)
            {
                let Some(evict) = committed
                    .iter()
                    .min_by_key(|(_, s)| *s)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                committed.remove(&evict);
            }
            committed.insert(proposal_id.to_string(), seq);
        }
    }

    pub(crate) fn verify_and_consume_guard_token(
        &self,
        token: Option<&ApprovalToken>,
        proposal_id: &str,
        document_id: &str,
        expected_revision: u64,
        expected_topology_fingerprint: &str,
        now: u64,
    ) -> Result<(), DesktopIpcResponse> {
        let guard = self
            .approval_guard
            .as_ref()
            .map_err(|e| DesktopIpcResponse::err("SECURITY_RNG_ERROR", e.clone()))?;
        let Some(tok) = token else {
            return Err(DesktopIpcResponse::err(
                "APP_APPROVAL_REJECTED",
                "in-process ApprovalToken is missing for proposal",
            ));
        };
        guard
            .verify_and_consume(
                tok,
                proposal_id,
                "commit_ai_proposal",
                &ApprovalActor::WebUser,
                document_id,
                expected_revision,
                expected_topology_fingerprint,
                now,
            )
            .map_err(|err| DesktopIpcResponse::err("APP_APPROVAL_REJECTED", err.to_string()))
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub(crate) fn next_random_nonce() -> Result<String, DesktopIpcResponse> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| {
        DesktopIpcResponse::err(
            "SECURITY_RNG_ERROR",
            format!("OS CSPRNG failed while generating nonce: {err}"),
        )
    })?;
    Ok(hex::encode(bytes))
}
