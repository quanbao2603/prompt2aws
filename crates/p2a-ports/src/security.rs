//! Approval policy, semantically-bound approval tokens, and zeroizing secret store ports (AGENTS.md §7.3, §8, §15, §16.0).

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::error::PortError;
/// Strongly typed proposal identifier (`Refactor R5`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProposalId(pub String);

impl ProposalId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Actor requesting an action (distinguishes `cli`, `web`, `canvas`, `ai`, `mcp-agent:<client>` per `AGENTS.md` Â§10 & Refactor R5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalActor {
    CliUser,
    WebUser,
    CanvasUser,
    AiAssistant,
    McpAgent { client: String },
    System,
}

impl ApprovalActor {
    pub fn audit_label(&self) -> String {
        match self {
            Self::CliUser => "cli-user".to_string(),
            Self::WebUser => "web-user".to_string(),
            Self::CanvasUser => "canvas-user".to_string(),
            Self::AiAssistant => "ai-assistant".to_string(),
            Self::McpAgent { client } => format!("mcp-agent:{client}"),
            Self::System => "system".to_string(),
        }
    }
}

/// Structured action evaluated by `PolicyPort` before execution or commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProposedAction {
    CommitAiProposal {
        has_destructive_deletes: bool,
        affected_elements: usize,
        summary: String,
    },
    DeleteContainerWithChildren {
        container_id: String,
        descendant_count: usize,
    },
    DeleteNodeWithEdges {
        node_id: String,
        edge_count: usize,
    },
    ImportOverwrite {
        target_id: String,
    },
    OverwriteFile {
        path_display: String,
    },
    SyncCatalog {
        source: String,
    },
    RestoreVersion {
        document_id: String,
        target_version: u64,
    },
    DeleteDocument {
        document_id: String,
    },
    CloudDeploy {
        target: String,
    },
    CloudDestroy {
        target: String,
    },
    ExternalWrite {
        target: String,
    },
    DriftSyncApply {
        direction: String,
        target: String,
    },
}

/// Action kind bound to an `ApprovalToken` and verified by `ApprovalTokenVerifierPort` (`P0-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAction {
    CommitAiProposal,
    DeleteContainerWithChildren,
    DeleteNodeWithEdges,
    ImportOverwrite,
    OverwriteFile,
    SyncCatalog,
    RestoreVersion,
    DeleteDocument,
    CloudDeploy,
    CloudDestroy,
    ExternalWrite,
    DriftSyncApply,
}

impl ApprovalAction {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::CommitAiProposal => "commit_ai_proposal",
            Self::DeleteContainerWithChildren => "delete_container_with_children",
            Self::DeleteNodeWithEdges => "delete_node_with_edges",
            Self::ImportOverwrite => "import_overwrite",
            Self::OverwriteFile => "overwrite_file",
            Self::SyncCatalog => "sync_catalog",
            Self::RestoreVersion => "restore_version",
            Self::DeleteDocument => "delete_document",
            Self::CloudDeploy => "cloud_deploy",
            Self::CloudDestroy => "cloud_destroy",
            Self::ExternalWrite => "external_write",
            Self::DriftSyncApply => "drift_sync_apply",
        }
    }
}

impl ProposedAction {
    pub const fn approval_action(&self) -> ApprovalAction {
        match self {
            Self::CommitAiProposal { .. } => ApprovalAction::CommitAiProposal,
            Self::DeleteContainerWithChildren { .. } => ApprovalAction::DeleteContainerWithChildren,
            Self::DeleteNodeWithEdges { .. } => ApprovalAction::DeleteNodeWithEdges,
            Self::ImportOverwrite { .. } => ApprovalAction::ImportOverwrite,
            Self::OverwriteFile { .. } => ApprovalAction::OverwriteFile,
            Self::SyncCatalog { .. } => ApprovalAction::SyncCatalog,
            Self::RestoreVersion { .. } => ApprovalAction::RestoreVersion,
            Self::DeleteDocument { .. } => ApprovalAction::DeleteDocument,
            Self::CloudDeploy { .. } => ApprovalAction::CloudDeploy,
            Self::CloudDestroy { .. } => ApprovalAction::CloudDestroy,
            Self::ExternalWrite { .. } => ApprovalAction::ExternalWrite,
            Self::DriftSyncApply { .. } => ApprovalAction::DriftSyncApply,
        }
    }

    pub fn action_name(&self) -> &'static str {
        self.approval_action().as_str()
    }
}

/// Decision returned by `PolicyPort`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allowed,
    RequiresApproval { reason: String, summary: String },
    Denied { reason: String },
}

impl ApprovalDecision {
    pub fn requires_approval(&self) -> bool {
        matches!(self, Self::RequiresApproval { .. })
    }

    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Denied { .. })
    }
}

/// Semantically-bound one-time approval token (`AGENTS.md` Â§16.0).
///
/// Binds `proposal_id`, `action`, `actor`, `document_id`, `expected_revision`,
/// `topology_fingerprint`, `expires_at_epoch_secs`, and a unique `nonce` so tokens
/// cannot be replayed or applied to a mutated document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalToken {
    pub token_id: String,
    pub proposal_id: String,
    pub action: String,
    pub actor: ApprovalActor,
    pub document_id: String,
    pub expected_revision: u64,
    pub topology_fingerprint: String,
    pub expires_at_epoch_secs: u64,
    pub nonce: String,
    /// Optional keyed HMAC-SHA256 tag generated and verified by `p2a-security-core::ApprovalTokenGuard`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// Request parameters for [`ApprovalToken::verify_binding`].
#[derive(Debug, Clone, Copy)]
pub struct VerifyTokenBindingRequest<'a> {
    pub proposal_id: &'a str,
    pub action: &'a str,
    pub actor: &'a ApprovalActor,
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub topology_fingerprint: &'a str,
    pub now_epoch_secs: u64,
}

/// Request parameters for [`ApprovalTokenVerifierPort::verify_and_consume`].
#[derive(Debug, Clone, Copy)]
pub struct VerifyApprovalTokenRequest<'a> {
    pub token: &'a ApprovalToken,
    pub expected_proposal_id: &'a str,
    pub expected_action: ApprovalAction,
    pub expected_actor: &'a ApprovalActor,
    pub expected_doc_id: &'a str,
    pub expected_revision: u64,
    pub expected_fingerprint: &'a str,
    pub now_epoch_secs: u64,
}

impl ApprovalToken {
    /// Deterministic canonical signing string over all security-bound fields of this token.
    pub fn canonical_signing_payload(&self) -> String {
        format!(
            "v1|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.token_id,
            self.proposal_id,
            self.action,
            self.actor.audit_label(),
            self.document_id,
            self.expected_revision,
            self.topology_fingerprint,
            self.expires_at_epoch_secs,
            self.nonce
        )
    }

    /// Verifies that this token matches the exact proposal, document revision,
    /// topology fingerprint, action, actor, and has not expired.
    pub fn verify_binding(&self, req: &VerifyTokenBindingRequest<'_>) -> Result<(), PortError> {
        if self.proposal_id.trim().is_empty() || self.proposal_id != req.proposal_id {
            return Err(PortError::policy_denied(format!(
                "approval token proposal_id mismatch (expected '{}')",
                req.proposal_id
            )));
        }
        if self.action != req.action {
            return Err(PortError::policy_denied(format!(
                "approval token action mismatch (expected '{}')",
                req.action
            )));
        }
        if &self.actor != req.actor {
            return Err(PortError::policy_denied("approval token actor mismatch"));
        }
        if self.document_id != req.document_id {
            return Err(PortError::policy_denied(
                "approval token document_id mismatch",
            ));
        }
        if self.expected_revision != req.expected_revision {
            return Err(PortError::policy_denied(format!(
                "approval token expected_revision mismatch (expected {}, got {})",
                req.expected_revision, self.expected_revision
            )));
        }
        if self.topology_fingerprint != req.topology_fingerprint {
            return Err(PortError::policy_denied(
                "approval token topology_fingerprint mismatch",
            ));
        }
        if self.nonce.trim().is_empty() {
            return Err(PortError::policy_denied(
                "approval token nonce must not be empty",
            ));
        }
        if req.now_epoch_secs >= self.expires_at_epoch_secs {
            return Err(PortError::policy_denied("approval token has expired"));
        }
        Ok(())
    }
}

/// Pure cryptographic approval-token signer, verifier, and one-time replay port (`P0-2`).
///
/// Implemented by `p2a-security-core::ApprovalTokenGuard` so `p2a-application` enforces
/// HMAC authenticity, semantic binding, expiry, and replay protection without depending
/// on OS, network, or runtime primitives (pure core).
pub trait ApprovalTokenVerifierPort: Send + Sync {
    /// Signs `token` in-place with the active workspace/session cryptographic signing key.
    fn sign_token(&self, token: &mut ApprovalToken) -> Result<(), PortError>;

    /// Verifies cryptographic signature, semantic bindings, expiry, and atomically consumes
    /// the token nonce so replay attempts are rejected.
    fn verify_and_consume(&self, req: &VerifyApprovalTokenRequest<'_>) -> Result<(), PortError>;
}

/// Port evaluating whether an action may proceed or requires explicit human approval.
pub trait PolicyPort: Send + Sync {
    fn evaluate_approval(&self, actor: &ApprovalActor, action: &ProposedAction)
        -> ApprovalDecision;
}

/// Secret wrapper that zeroizes memory on drop, never implements `Serialize`,
/// and always renders `[REDACTED]` in `Debug` and `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Explicit opt-in accessor for outbound adapters that need to build an auth header.
    pub fn expose_secret(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Logical key identifying a BYOK provider or integration credential.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SecretKey {
    pub service: String,
    pub account: String,
}

impl SecretKey {
    /// Constructs an arbitrary secret key (`service`, `account`).
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    /// Canonical key for a named provider API credential (`ADR-023`).
    pub fn provider_api_key(provider_id: &str) -> Self {
        let normalized: String = provider_id
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|ch| if ch == '-' { '_' } else { ch })
            .collect();
        Self::new("prompt2aws", format!("{normalized}_api_key"))
    }

    /// Canonical key for a session model profile secret (`ADR-017`).
    pub fn session_model_profile_api_key(profile_id: &str) -> Self {
        Self::new("prompt2aws", format!("p2a.ai.model.{profile_id}"))
    }
}

/// Read-only secret lookup contract (`EnvSecretStore`, `ScopedSingleKeySecretStore`).
pub trait SecretReader: Send + Sync {
    /// Retrieves a secret by key, returning `Ok(None)` when absent.
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError>;
}

/// Writable secret mutation contract (`InMemorySecretStore`, `KeyringSecretStore`).
pub trait SecretWriter: Send + Sync {
    /// Persists or updates a secret by key.
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError>;

    /// Deletes a secret by key (idempotent when absent).
    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError>;
}

/// Outbound port for reading and storing BYOK secrets safely (`SecretReader + SecretWriter`).
pub trait SecretStore: SecretReader + SecretWriter {}

impl<T: SecretReader + SecretWriter + ?Sized> SecretStore for T {}

impl<T: SecretReader + ?Sized> SecretReader for std::sync::Arc<T> {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        (**self).get_secret(key)
    }
}

impl<T: SecretWriter + ?Sized> SecretWriter for std::sync::Arc<T> {
    fn set_secret(&self, key: &SecretKey, value: &SecretString) -> Result<(), PortError> {
        (**self).set_secret(key, value)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<(), PortError> {
        (**self).delete_secret(key)
    }
}

/// Pure outbound port for cryptographically strong random bytes (`ADR-016`).
///
/// Outer adapters (e.g. `OsEntropySource` in `p2a-security`) delegate to the OS CSPRNG
/// and MUST return a typed `PortError` (`CSPRNG_UNAVAILABLE`) on failure â€” zero fallback.
pub trait EntropySourcePort: Send + Sync {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError>;
    fn random_nonce_128(&self) -> Result<[u8; 16], PortError>;
}

impl<T: EntropySourcePort + ?Sized> EntropySourcePort for std::sync::Arc<T> {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        (**self).fill_bytes(dest)
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        (**self).random_nonce_128()
    }
}
