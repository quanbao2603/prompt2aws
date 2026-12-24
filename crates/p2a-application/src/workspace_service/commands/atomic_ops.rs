use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    PortError, VerifyApprovalTokenRequest,
};
use p2a_schema::{
    apply_topology_patch, canonicalize_document, fingerprint_topology, ArchitectureDocument,
    PatchApplyOutcome, TopologyPatch,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::patch_ops::{collect_destructive_delete_actions, enforce_no_duplicate_edge_on_update};
use crate::workspace_service::{
    ApplyTopologyCommandRequest, ApplyTopologyCommandResult, AtomicCommitSpec, CanvasEditService,
};
use crate::ApplicationError;

struct DestructiveDeleteCheck<'a> {
    document_id: &'a str,
    expected_revision: u64,
    current_topo_fp: &'a str,
    patch: &'a TopologyPatch,
    actor: &'a ApprovalActor,
    approval_token: Option<&'a ApprovalToken>,
    verifier: &'a dyn ApprovalTokenVerifierPort,
    now_epoch_secs: u64,
}

impl<'a> CanvasEditService<'a> {
    /// Applies a manual semantic `TopologyPatch` (e.g., from Web Properties Panel or Catalog Palette)
    /// enforcing optimistic CAS `expected_revision`, `PolicyPort` + cryptographic `ApprovalTokenVerifierPort`
    /// verification on destructive deletes (`DeleteContainerWithChildren`, `DeleteNodeWithEdges`),
    /// full 4-layer `p2a-validator`, and preservation of unrelated pinned `layout_overrides`
    /// (`AGENTS.md` §3.3, §5, §8, `P0-2`).
    pub fn apply_topology_command(
        &self,
        req: ApplyTopologyCommandRequest<'_>,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let Some(current) = self
            .lifecycle
            .doc_reads
            .get_document(req.document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{}' not found",
                req.document_id
            ))));
        };

        let current_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != req.expected_revision
            || req.patch.base_topology_fingerprint != current_topo_fp
        {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: req.expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: req.patch.base_topology_fingerprint.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }

        let approved_destructive_action = self.enforce_destructive_delete_policy(
            &current,
            &DestructiveDeleteCheck {
                document_id: req.document_id,
                expected_revision: req.expected_revision,
                current_topo_fp: &current_topo_fp,
                patch: req.patch,
                actor: req.actor,
                approval_token: req.approval_token,
                verifier: req.verifier,
                now_epoch_secs: req.now_epoch_secs,
            },
        )?;

        enforce_no_duplicate_edge_on_update(&current, req.patch)?;

        let mut next_doc = match apply_topology_patch(&current, req.patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision: req.expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: req.patch.base_topology_fingerprint.clone(),
                    actual_fingerprint: format!("{current_topo_fp} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Schema(err));
            }
        };

        let validator = ArchitectureValidator::new(req.catalog);
        let validation = validator.validate(&next_doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let summary_text = if req.patch.summary.trim().is_empty() {
            "Topology update"
        } else {
            req.patch.summary.as_str()
        };
        let parent_ver = self.lifecycle.latest_version_id(&next_doc.meta.id);
        let next_topo_fp = fingerprint_topology(&next_doc)?;
        let (audit_action, audit_details) = build_topology_command_audit(
            approved_destructive_action,
            &req.patch.source.request_id,
            next_doc.document_revision,
            &next_topo_fp,
            summary_text,
        );
        let (summary, version) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
                    expected_revision: Some(req.expected_revision),
                    document: &next_doc,
                    actor: req.actor,
                    summary: summary_text,
                    parent_version_id: parent_ver,
                    audit_action,
                    audit_details,
                    run_cas: None,
                    now_epoch_secs: req.now_epoch_secs,
                })?;
        Ok(ApplyTopologyCommandResult {
            document: next_doc,
            summary,
            version,
            validation,
        })
    }

    fn enforce_destructive_delete_policy(
        &self,
        current: &ArchitectureDocument,
        ctx: &DestructiveDeleteCheck<'_>,
    ) -> Result<Option<(ApprovalAction, String)>, ApplicationError> {
        let Some(target_page) = current
            .pages
            .iter()
            .find(|p| p.id == ctx.patch.target_page_id)
        else {
            return Ok(None);
        };
        let destructive_actions = collect_destructive_delete_actions(target_page, ctx.patch);
        if destructive_actions.is_empty() {
            return Ok(None);
        }

        let mut required_actions: Vec<ApprovalAction> = Vec::new();
        let mut summaries: Vec<String> = Vec::new();
        for proposed in &destructive_actions {
            match self.lifecycle.policy.evaluate_approval(ctx.actor, proposed) {
                ApprovalDecision::Denied { reason } => {
                    self.lifecycle.record_audit(
                        Some(ctx.document_id),
                        ctx.actor,
                        proposed.action_name(),
                        "denied",
                        serde_json::json!({ "request_id": ctx.patch.source.request_id, "reason": reason }),
                        ctx.now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected { reason });
                }
                ApprovalDecision::RequiresApproval { summary, .. } => {
                    required_actions.push(proposed.approval_action());
                    summaries.push(summary);
                }
                ApprovalDecision::Allowed => {}
            }
        }

        if required_actions.is_empty() {
            return Ok(None);
        }

        let required_action =
            if required_actions.contains(&ApprovalAction::DeleteContainerWithChildren) {
                ApprovalAction::DeleteContainerWithChildren
            } else {
                ApprovalAction::DeleteNodeWithEdges
            };

        let Some(token) = ctx.approval_token else {
            let reason = format!(
                "destructive topology delete requires cryptographic approval ({})",
                summaries.join("; ")
            );
            self.lifecycle.record_audit(
                Some(ctx.document_id),
                ctx.actor,
                required_action.as_str(),
                "requires_approval",
                serde_json::json!({ "request_id": ctx.patch.source.request_id, "summaries": summaries }),
                ctx.now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected { reason });
        };

        if let Err(err) = ctx
            .verifier
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token,
                expected_proposal_id: &ctx.patch.source.request_id,
                expected_action: required_action,
                expected_actor: ctx.actor,
                expected_doc_id: ctx.document_id,
                expected_revision: ctx.expected_revision,
                expected_fingerprint: ctx.current_topo_fp,
                now_epoch_secs: ctx.now_epoch_secs,
            })
        {
            self.lifecycle.record_audit(
                Some(ctx.document_id),
                ctx.actor,
                required_action.as_str(),
                "approval_rejected",
                serde_json::json!({ "request_id": ctx.patch.source.request_id, "reason": err.message }),
                ctx.now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected {
                reason: err.message,
            });
        }

        Ok(Some((required_action, token.token_id.clone())))
    }
}

fn build_topology_command_audit(
    approved_destructive_action: Option<(ApprovalAction, String)>,
    request_id: &str,
    new_revision: u64,
    next_topo_fp: &str,
    summary_text: &str,
) -> (&'static str, serde_json::Value) {
    match approved_destructive_action {
        Some((action, token_id)) => (
            action.as_str(),
            serde_json::json!({
                "request_id": request_id,
                "new_revision": new_revision,
                "topology_fingerprint": next_topo_fp,
                "summary": summary_text,
                "token_id": token_id
            }),
        ),
        None => (
            "save_document",
            serde_json::json!({
                "request_id": request_id,
                "document_revision": new_revision,
                "topology_fingerprint": next_topo_fp,
                "summary": summary_text
            }),
        ),
    }
}
