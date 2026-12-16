//! Multi-page CRUD use cases (`add_page`, `rename_page`, `delete_page`) for `PageService`.
//!
//! All mutations enforce optimistic CAS `expected_revision` and commit atomically with a
//! version snapshot + redacted audit record. Deleting a non-empty page enforces `PolicyPort` +
//! cryptographic `ApprovalTokenVerifierPort` (`ApprovalAction::DeleteContainerWithChildren`),
//! while deleting the sole remaining page is always rejected (`APP_CANNOT_DELETE_LAST_PAGE`).

use std::collections::BTreeSet;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    DocumentSummary, DocumentVersionSummary, PortError, ProposedAction, VerifyApprovalTokenRequest,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::PageProjections;
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_topology, ArchitectureDocument,
    ArchitecturePage, DocumentLimits, FlowDirection, Topology,
};

use super::{AtomicCommitSpec, DeletePageRequest, DocumentLifecycleService};
use crate::ApplicationError;

struct PageMutationCommit<'a> {
    expected_revision: u64,
    next_doc: ArchitectureDocument,
    page_id: String,
    actor: &'a ApprovalActor,
    summary_text: &'a str,
    audit_action: &'a str,
    audit_details: serde_json::Value,
    now_epoch_secs: u64,
}

struct NonEmptyPageDeleteCheck<'a> {
    document_id: &'a str,
    expected_revision: u64,
    current_topo_fp: &'a str,
    page_id: &'a str,
    element_count: usize,
    actor: &'a ApprovalActor,
    approval_token: Option<&'a ApprovalToken>,
    verifier: &'a dyn ApprovalTokenVerifierPort,
    now_epoch_secs: u64,
}

/// Result of adding, renaming, or deleting a page in an `ArchitectureDocument`.
#[derive(Debug, Clone)]
pub struct PageMutationResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub page_id: String,
}

/// Canonical `proposal_id` bound into `ApprovalToken`s for deleting a non-empty page.
pub fn delete_page_proposal_id(page_id: &str) -> String {
    format!("delete_page:{page_id}")
}

/// Narrow single-responsibility application service owning document page CRUD & validation (`S2-3`, `S2-7`).
#[derive(Clone)]
pub struct PageService<'a> {
    lifecycle: DocumentLifecycleService<'a>,
}

impl std::fmt::Debug for PageService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageService").finish()
    }
}

impl<'a> PageService<'a> {
    pub fn new(lifecycle: DocumentLifecycleService<'a>) -> Self {
        Self { lifecycle }
    }

    /// Returns all pages on `doc` (`S2-7`).
    pub fn list_pages<'d>(&self, doc: &'d ArchitectureDocument) -> &'d [ArchitecturePage] {
        &doc.pages
    }

    /// Resolves `page_id` cleanly on `doc`, returning `PageNotFound` when absent (`S2-7`).
    pub fn get_page<'d>(
        &self,
        doc: &'d ArchitectureDocument,
        page_id: &str,
    ) -> Result<&'d ArchitecturePage, ApplicationError> {
        doc.pages
            .iter()
            .find(|p| p.id == page_id)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: page_id.to_string(),
            })
    }

    /// Appends a new empty page with a collision-free `page_N` ID and commits atomically via CAS.
    pub fn add_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        name: &str,
        direction: Option<FlowDirection>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let trimmed_name = require_non_empty_page_name(name)?;
        let current = self.load_page_mutation_doc(document_id, expected_revision)?;
        let existing_ids: BTreeSet<&str> = current.pages.iter().map(|p| p.id.as_str()).collect();
        let mut idx = current.pages.len().saturating_add(1).max(1);
        let new_page_id = loop {
            let candidate = format!("page_{idx}");
            if !existing_ids.contains(candidate.as_str()) {
                break candidate;
            }
            idx = idx.saturating_add(1);
        };

        let profiles = current
            .pages
            .first()
            .map(|p| p.profiles.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| vec!["aws".to_string()]);
        let dir = direction.unwrap_or(FlowDirection::Lr);

        let mut next_doc = current.clone();
        next_doc.pages.push(ArchitecturePage {
            id: new_page_id.clone(),
            name: trimmed_name.to_string(),
            direction: dir,
            profiles,
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        });
        let summary_text = format!("Add page '{trimmed_name}' ({new_page_id})");
        let details = serde_json::json!({
            "page_id": new_page_id,
            "page_name": trimmed_name,
            "direction": dir,
        });
        self.commit_page_mutation(PageMutationCommit {
            expected_revision,
            next_doc,
            page_id: new_page_id,
            actor,
            summary_text: &summary_text,
            audit_action: "add_page",
            audit_details: details,
            now_epoch_secs,
        })
    }

    /// Renames an existing page and commits atomically via CAS `expected_revision`.
    pub fn rename_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        name: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let trimmed_name = require_non_empty_page_name(name)?;
        let current = self.load_page_mutation_doc(document_id, expected_revision)?;
        let Some(page_idx) = current.pages.iter().position(|p| p.id == page_id) else {
            return Err(ApplicationError::PageNotFound {
                page_id: page_id.to_string(),
            });
        };

        let previous_name = current.pages[page_idx].name.clone();
        let mut next_doc = current;
        next_doc.pages[page_idx].name = trimmed_name.to_string();
        let summary_text = format!("Rename page '{page_id}' to '{trimmed_name}'");
        let details = serde_json::json!({
            "page_id": page_id,
            "previous_name": previous_name,
            "page_name": trimmed_name,
        });
        self.commit_page_mutation(PageMutationCommit {
            expected_revision,
            next_doc,
            page_id: page_id.to_string(),
            actor,
            summary_text: &summary_text,
            audit_action: "rename_page",
            audit_details: details,
            now_epoch_secs,
        })
    }

    /// Deletes a page atomically via CAS `expected_revision`.
    ///
    /// - Always rejects deleting the sole remaining page (`doc.pages.len() <= 1`).
    /// - If the target page contains any containers, nodes, or edges, enforces `PolicyPort` +
    ///   one-time HMAC `ApprovalTokenVerifierPort` (`ApprovalAction::DeleteContainerWithChildren`).
    pub fn delete_page(
        &self,
        req: DeletePageRequest<'_>,
    ) -> Result<PageMutationResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let current = self.load_page_mutation_doc(req.document_id, req.expected_revision)?;
        let Some(page_idx) = current.pages.iter().position(|p| p.id == req.page_id) else {
            return Err(ApplicationError::PageNotFound {
                page_id: req.page_id.to_string(),
            });
        };
        if current.pages.len() <= 1 {
            return Err(ApplicationError::InvalidInput {
                code: "APP_CANNOT_DELETE_LAST_PAGE",
                message: "cannot delete the sole remaining page of a document".to_string(),
            });
        }

        let target_page = &current.pages[page_idx];
        let element_count = target_page
            .topology
            .containers
            .len()
            .saturating_add(target_page.topology.nodes.len())
            .saturating_add(target_page.topology.edges.len());

        let _has_approval_token = if element_count > 0 {
            let current_topo_fp = fingerprint_topology(&current)?;
            self.enforce_non_empty_page_delete_approval(NonEmptyPageDeleteCheck {
                document_id: req.document_id,
                expected_revision: req.expected_revision,
                current_topo_fp: &current_topo_fp,
                page_id: req.page_id,
                element_count,
                actor: req.actor,
                approval_token: req.approval_token,
                verifier: req.verifier,
                now_epoch_secs: req.now_epoch_secs,
            })?;
            true
        } else {
            false
        };

        let removed_name = target_page.name.clone();
        let mut next_doc = current;
        next_doc.pages.remove(page_idx);
        let summary_text = format!("Delete page '{removed_name}' ({})", req.page_id);
        let details = serde_json::json!({
            "page_id": req.page_id,
            "page_name": removed_name,
            "element_count": element_count,
        });
        self.commit_page_mutation(PageMutationCommit {
            expected_revision: req.expected_revision,
            next_doc,
            page_id: req.page_id.to_string(),
            actor: req.actor,
            summary_text: &summary_text,
            audit_action: "delete_page",
            audit_details: details,
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    fn commit_page_mutation(
        &self,
        mut commit: PageMutationCommit<'_>,
    ) -> Result<PageMutationResult, ApplicationError> {
        commit.next_doc.document_revision = commit.expected_revision.saturating_add(1);
        let next_doc = canonicalize_document(&commit.next_doc);
        check_document_limits(&next_doc, DocumentLimits::default())?;
        let next_topo_fp = fingerprint_topology(&next_doc)?;
        if let Some(obj) = commit.audit_details.as_object_mut() {
            obj.insert(
                "document_revision".to_string(),
                serde_json::json!(next_doc.document_revision),
            );
            obj.insert(
                "topology_fingerprint".to_string(),
                serde_json::json!(next_topo_fp),
            );
        }
        let parent_ver = self.lifecycle.latest_version_id(&next_doc.meta.id);
        let (summary, version) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
                    expected_revision: Some(commit.expected_revision),
                    document: &next_doc,
                    actor: commit.actor,
                    summary: commit.summary_text,
                    parent_version_id: parent_ver,
                    audit_action: commit.audit_action,
                    audit_details: commit.audit_details,
                    run_cas: None,
                    now_epoch_secs: commit.now_epoch_secs,
                })?;
        Ok(PageMutationResult {
            document: next_doc,
            summary,
            version,
            page_id: commit.page_id,
        })
    }

    fn load_page_mutation_doc(
        &self,
        document_id: &str,
        expected_revision: u64,
    ) -> Result<ArchitectureDocument, ApplicationError> {
        let Some(current) = self
            .lifecycle
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };
        let current_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: current_topo_fp.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }
        Ok(current)
    }

    fn enforce_non_empty_page_delete_approval(
        &self,
        check: NonEmptyPageDeleteCheck<'_>,
    ) -> Result<Option<String>, ApplicationError> {
        let proposed = ProposedAction::DeleteContainerWithChildren {
            container_id: check.page_id.to_string(),
            descendant_count: check.element_count,
        };
        match self
            .lifecycle
            .policy
            .evaluate_approval(check.actor, &proposed)
        {
            ApprovalDecision::Denied { reason } => {
                self.lifecycle.record_audit(
                    Some(check.document_id),
                    check.actor,
                    ApprovalAction::DeleteContainerWithChildren.as_str(),
                    "denied",
                    serde_json::json!({ "page_id": check.page_id, "reason": reason }),
                    check.now_epoch_secs,
                )?;
                Err(ApplicationError::ApprovalRejected { reason })
            }
            ApprovalDecision::Allowed => Ok(None),
            ApprovalDecision::RequiresApproval { summary, .. } => {
                let Some(token) = check.approval_token else {
                    let reason = format!(
                        "deleting non-empty page '{}' requires cryptographic approval ({summary})",
                        check.page_id
                    );
                    self.lifecycle.record_audit(
                        Some(check.document_id),
                        check.actor,
                        ApprovalAction::DeleteContainerWithChildren.as_str(),
                        "requires_approval",
                        serde_json::json!({
                            "page_id": check.page_id,
                            "element_count": check.element_count
                        }),
                        check.now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected { reason });
                };
                if let Err(err) = check
                    .verifier
                    .verify_and_consume(&VerifyApprovalTokenRequest {
                        token,
                        expected_proposal_id: &delete_page_proposal_id(check.page_id),
                        expected_action: ApprovalAction::DeleteContainerWithChildren,
                        expected_actor: check.actor,
                        expected_doc_id: check.document_id,
                        expected_revision: check.expected_revision,
                        expected_fingerprint: check.current_topo_fp,
                        now_epoch_secs: check.now_epoch_secs,
                    })
                {
                    self.lifecycle.record_audit(
                        Some(check.document_id),
                        check.actor,
                        ApprovalAction::DeleteContainerWithChildren.as_str(),
                        "approval_rejected",
                        serde_json::json!({
                            "page_id": check.page_id,
                            "reason": err.message
                        }),
                        check.now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected {
                        reason: err.message,
                    });
                }
                Ok(Some(token.nonce.clone()))
            }
        }
    }
}

fn require_non_empty_page_name(name: &str) -> Result<&str, ApplicationError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "APP_INVALID_PAGE_NAME",
            message: "page name must not be empty".to_string(),
        });
    }
    Ok(trimmed)
}
