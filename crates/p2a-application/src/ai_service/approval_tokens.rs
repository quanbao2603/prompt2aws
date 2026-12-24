//! Cross-cutting HMAC-signed `ApprovalToken` minting service (`S2-3`).
//!
//! Extracted from `workspace_service/commands/mod.rs` so approval token signing is owned by a
//! dedicated application service rather than coupled to canvas layout commands.

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, EntropySourcePort,
};
use sha2::{Digest, Sha256};

use crate::ai_service::AiProposalPreview;
use crate::ApplicationError;

/// Structured input for minting and signing an `ApprovalToken` with an auto-generated CSPRNG nonce.
#[derive(Debug, Clone)]
pub struct IssueForActionRequest<'a> {
    pub proposal_id: &'a str,
    pub action: ApprovalAction,
    pub actor: ApprovalActor,
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub topology_fingerprint: &'a str,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
}

/// Structured input for minting a signed one-time `ApprovalToken`.
#[derive(Debug, Clone)]
pub struct IssueActionTokenRequest<'a> {
    pub proposal_id: &'a str,
    pub action: ApprovalAction,
    pub actor: ApprovalActor,
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub topology_fingerprint: &'a str,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub nonce: String,
}

/// Application service owning one-time HMAC `ApprovalToken` issuance across document, page,
/// AI, restore, delete, and drift workflows.
pub struct ApprovalTokenService {
    verifier: Arc<dyn ApprovalTokenVerifierPort>,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for ApprovalTokenService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalTokenService").finish()
    }
}

impl ApprovalTokenService {
    pub fn new(
        verifier: Arc<dyn ApprovalTokenVerifierPort>,
        entropy: Arc<dyn EntropySourcePort>,
    ) -> Self {
        Self { verifier, entropy }
    }

    /// Mints and cryptographically signs an `ApprovalToken` with a CSPRNG nonce from `EntropySourcePort`.
    pub fn issue_for_action(
        &self,
        req: IssueForActionRequest<'_>,
    ) -> Result<ApprovalToken, ApplicationError> {
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        Self::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: req.proposal_id,
                action: req.action,
                actor: req.actor,
                document_id: req.document_id,
                expected_revision: req.expected_revision,
                topology_fingerprint: req.topology_fingerprint,
                now_epoch_secs: req.now_epoch_secs,
                ttl_secs: req.ttl_secs,
                nonce,
            },
            self.verifier.as_ref(),
        )
    }

    /// Mints and signs an `ApprovalToken` bound to an `AiProposalPreview`.
    pub fn issue_for_ai_preview(
        &self,
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        crate::ai_service::AiArchitectureService::issue_signed_approval_token(
            preview,
            actor,
            self.verifier.as_ref(),
        )
    }

    /// Mints and signs an `ApprovalToken` from an explicit structured request and verifier.
    pub fn issue_signed_action_token_req(
        req: IssueActionTokenRequest<'_>,
        verifier: &dyn ApprovalTokenVerifierPort,
    ) -> Result<ApprovalToken, ApplicationError> {
        let mut h = Sha256::new();
        h.update(b"tok|");
        h.update(req.proposal_id.as_bytes());
        h.update(b"|");
        h.update(req.action.as_str().as_bytes());
        h.update(b"|");
        h.update(req.actor.audit_label().as_bytes());
        h.update(b"|");
        h.update(req.nonce.as_bytes());
        let short: String = hex::encode(h.finalize()).chars().take(16).collect();
        let ttl = req.ttl_secs.clamp(60, 86_400);
        let mut token = ApprovalToken {
            token_id: format!("tok_{short}"),
            proposal_id: req.proposal_id.to_string(),
            action: req.action.as_str().to_string(),
            actor: req.actor,
            document_id: req.document_id.to_string(),
            expected_revision: req.expected_revision,
            topology_fingerprint: req.topology_fingerprint.to_string(),
            expires_at_epoch_secs: req.now_epoch_secs.saturating_add(ttl),
            nonce: req.nonce,
            signature: None,
        };
        verifier.sign_token(&mut token)?;
        Ok(token)
    }
}
