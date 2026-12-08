//! Layout & semantic topology mutation commands and approval-token signing for `WorkspaceDocumentService`.

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    PortError, ProposedAction,
};
use p2a_schema::{
    apply_layout_patch, apply_topology_patch, canonicalize_document, fingerprint_full,
    fingerprint_topology, ArchitectureDocument, ArchitecturePage, LayoutPatch, PatchApplyOutcome,
    Topology, TopologyOperation, TopologyPatch,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use sha2::{Digest, Sha256};

use super::{
    ApplyLayoutCommandResult, ApplyTopologyCommandResult, AtomicCommitSpec,
    WorkspaceDocumentService,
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

    /// Applies a manual semantic `TopologyPatch` (e.g., from Web Properties Panel or Catalog Palette)
    /// enforcing optimistic CAS `expected_revision`, `PolicyPort` + cryptographic `ApprovalTokenVerifierPort`
    /// verification on destructive deletes (`DeleteContainerWithChildren`, `DeleteNodeWithEdges`),
    /// full 4-layer `p2a-validator`, and preservation of unrelated pinned `layout_overrides`
    /// (`AGENTS.md` §3.3, §5, §8, `P0-2`).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_topology_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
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

        let current_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision
            || patch.base_topology_fingerprint != current_topo_fp
        {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: patch.base_topology_fingerprint.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }

        let approved_destructive_action = self.enforce_destructive_delete_policy(
            &current,
            &DestructiveDeleteCheck {
                document_id,
                expected_revision,
                current_topo_fp: &current_topo_fp,
                patch,
                actor,
                approval_token,
                verifier,
                now_epoch_secs,
            },
        )?;

        enforce_no_duplicate_edge_on_update(&current, patch)?;

        let mut next_doc = match apply_topology_patch(&current, patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: patch.base_topology_fingerprint.clone(),
                    actual_fingerprint: format!("{current_topo_fp} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Schema(err));
            }
        };

        let validator = ArchitectureValidator::new(catalog);
        let validation = validator.validate(&next_doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let summary_text = if patch.summary.trim().is_empty() {
            "Topology update"
        } else {
            patch.summary.as_str()
        };
        let parent_ver = self.latest_version_id(&next_doc.meta.id);
        let next_topo_fp = fingerprint_topology(&next_doc)?;
        let (audit_action, audit_details) = build_topology_command_audit(
            approved_destructive_action,
            &patch.source.request_id,
            next_doc.document_revision,
            &next_topo_fp,
            summary_text,
        );
        let (summary, version) = self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision: Some(expected_revision),
            document: &next_doc,
            actor,
            summary: summary_text,
            parent_version_id: parent_ver,
            audit_action,
            audit_details,
            run_cas: None,
            now_epoch_secs,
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
            match self.policy.evaluate_approval(ctx.actor, proposed) {
                ApprovalDecision::Denied { reason } => {
                    self.record_audit(Some(ctx.document_id), ctx.actor, proposed.action_name(), "denied", serde_json::json!({ "request_id": ctx.patch.source.request_id, "reason": reason }), ctx.now_epoch_secs)?;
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
            self.record_audit(Some(ctx.document_id), ctx.actor, required_action.as_str(), "requires_approval", serde_json::json!({ "request_id": ctx.patch.source.request_id, "summaries": summaries }), ctx.now_epoch_secs)?;
            return Err(ApplicationError::ApprovalRejected { reason });
        };

        if let Err(err) = ctx.verifier.verify_and_consume(
            token,
            &ctx.patch.source.request_id,
            required_action,
            ctx.actor,
            ctx.document_id,
            ctx.expected_revision,
            ctx.current_topo_fp,
            ctx.now_epoch_secs,
        ) {
            self.record_audit(Some(ctx.document_id), ctx.actor, required_action.as_str(), "approval_rejected", serde_json::json!({ "request_id": ctx.patch.source.request_id, "reason": err.message }), ctx.now_epoch_secs)?;
            return Err(ApplicationError::ApprovalRejected {
                reason: err.message,
            });
        }

        Ok(Some((required_action, token.nonce.clone())))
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
        Some((action, token_nonce)) => (
            action.as_str(),
            serde_json::json!({
                "request_id": request_id,
                "new_revision": new_revision,
                "topology_fingerprint": next_topo_fp,
                "summary": summary_text,
                "token_nonce": token_nonce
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

/// Inspects `patch.operations` against `page.topology` and returns all destructive delete
/// actions requiring `PolicyPort` evaluation (`DeleteContainerWithChildren`, `DeleteNodeWithEdges`).
fn collect_destructive_delete_actions(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
) -> Vec<ProposedAction> {
    let mut actions = Vec::new();
    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, .. } => {
                let descendant_count = count_container_descendants(&page.topology, id);
                if descendant_count > 0 {
                    actions.push(ProposedAction::DeleteContainerWithChildren {
                        container_id: id.clone(),
                        descendant_count,
                    });
                }
            }
            TopologyOperation::DeleteNode { id, .. } => {
                let edge_count = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| e.from == *id || e.to == *id)
                    .count();
                if edge_count > 0 {
                    actions.push(ProposedAction::DeleteNodeWithEdges {
                        node_id: id.clone(),
                        edge_count,
                    });
                }
            }
            _ => {}
        }
    }
    actions
}

/// Counts all direct and transitive child containers and nodes nested under `root_container_id`.
pub(super) fn count_container_descendants(topology: &Topology, root_container_id: &str) -> usize {
    let mut visited_containers: BTreeSet<&str> = BTreeSet::new();
    let mut queue: Vec<&str> = vec![root_container_id];
    visited_containers.insert(root_container_id);

    let mut descendant_containers = 0usize;
    let mut descendant_nodes = 0usize;

    while let Some(current_id) = queue.pop() {
        for container in &topology.containers {
            if container.parent.as_deref() == Some(current_id)
                && visited_containers.insert(container.id.as_str())
            {
                descendant_containers = descendant_containers.saturating_add(1);
                queue.push(container.id.as_str());
            }
        }
        for node in &topology.nodes {
            if node.parent.as_deref() == Some(current_id) {
                descendant_nodes = descendant_nodes.saturating_add(1);
            }
        }
    }

    descendant_containers.saturating_add(descendant_nodes)
}

fn norm_edge_label(label: Option<&str>) -> &str {
    label.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("")
}

fn enforce_no_duplicate_edge_on_update(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
) -> Result<(), ApplicationError> {
    let Some(page) = doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
        return Ok(());
    };
    for op in &patch.operations {
        let TopologyOperation::UpdateEdge { id, changes } = op else {
            continue;
        };
        let Some(target) = (changes.from.is_some() || changes.to.is_some())
            .then(|| page.topology.edges.iter().find(|e| e.id == *id))
            .flatten()
        else {
            continue;
        };
        let next_from = changes.from.as_deref().unwrap_or(target.from.as_str());
        let next_to = changes.to.as_deref().unwrap_or(target.to.as_str());
        if next_from == target.from && next_to == target.to {
            continue;
        }
        let next_rel = changes.relation.unwrap_or(target.relation);
        let next_lbl = norm_edge_label(
            changes
                .label
                .as_ref()
                .map_or(target.label.as_deref(), |o| o.as_deref()),
        );
        let dup = page.topology.edges.iter().any(|other| {
            other.id != *id
                && other.from == next_from
                && other.to == next_to
                && other.relation == next_rel
                && norm_edge_label(other.label.as_deref()) == next_lbl
        });
        if dup {
            return Err(ApplicationError::Conflict {
                code: "APP_DUPLICATE_EDGE",
                message: format!("edge ({next_from} -> {next_to}) with the same relation and label already exists on page '{}'", page.id),
            });
        }
    }
    Ok(())
}
