//! Layout & semantic topology mutation commands and approval-token signing for `WorkspaceDocumentService`.

mod atomic_ops;
mod patch_ops;

pub(super) use patch_ops::count_container_descendants;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, PortError,
};
use p2a_schema::{
    apply_layout_patch, canonicalize_document, fingerprint_full, fingerprint_topology, LayoutPatch,
    PatchApplyOutcome,
};
use sha2::{Digest, Sha256};

use super::{ApplyLayoutCommandResult, WorkspaceDocumentService};
use crate::ApplicationError;

impl<'a> WorkspaceDocumentService<'a> {
    /// Applies a `LayoutPatch` to a stored document using optimistic concurrency.
    /// Guarantees `topology_fingerprint` never changes (`AGENTS.md` §5.2).
    pub fn apply_layout_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyLayoutCommandResult, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let Some(current) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let before_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: before_topo_fp.clone(),
                actual_fingerprint: before_topo_fp,
            });
        }

        let mut next_doc = match apply_layout_patch(&current, patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                let actual_full = fingerprint_full(&current).unwrap_or_default();
                return Err(ApplicationError::EditGateConflict {
                    expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: patch.base_full_fingerprint.clone(),
                    actual_fingerprint: format!("{actual_full} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Schema(err));
            }
        };

        // Invariant check: layout command MUST NOT mutate topology_fingerprint.
        let after_topo_fp = fingerprint_topology(&next_doc)?;
        if after_topo_fp != before_topo_fp {
            return Err(ApplicationError::ApprovalRejected {
                reason: "layout command unexpectedly altered topology_fingerprint".to_string(),
            });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = self.commit_validated_document_internal(
            Some(expected_revision),
            &next_doc,
            actor,
            "Layout override update",
            "save_document",
            None,
            now_epoch_secs,
        )?;
        Ok(ApplyLayoutCommandResult {
            document: next_doc,
            summary,
            version,
        })
    }

    /// Mints and cryptographically signs an `ApprovalToken` for an arbitrary gated workspace action
    /// (e.g., `RestoreVersion`, `DeleteContainerWithChildren`, `DeleteNodeWithEdges`).
    #[allow(clippy::too_many_arguments)]
    pub fn issue_signed_action_token(
        proposal_id: &str,
        action: ApprovalAction,
        actor: ApprovalActor,
        document_id: &str,
        expected_revision: u64,
        topology_fingerprint: &str,
        now_epoch_secs: u64,
        ttl_secs: u64,
        nonce: String,
        verifier: &dyn ApprovalTokenVerifierPort,
    ) -> Result<ApprovalToken, ApplicationError> {
        let mut h = Sha256::new();
        h.update(b"tok|");
        h.update(proposal_id.as_bytes());
        h.update(b"|");
        h.update(action.as_str().as_bytes());
        h.update(b"|");
        h.update(actor.audit_label().as_bytes());
        h.update(b"|");
        h.update(nonce.as_bytes());
        let short: String = hex::encode(h.finalize()).chars().take(16).collect();
        let ttl = ttl_secs.clamp(60, 86_400);
        let mut token = ApprovalToken {
            token_id: format!("tok_{short}"),
            proposal_id: proposal_id.to_string(),
            action: action.as_str().to_string(),
            actor,
            document_id: document_id.to_string(),
            expected_revision,
            topology_fingerprint: topology_fingerprint.to_string(),
            expires_at_epoch_secs: now_epoch_secs.saturating_add(ttl),
            nonce,
            signature: None,
        };
        verifier.sign_token(&mut token)?;
        Ok(token)
    }
}
