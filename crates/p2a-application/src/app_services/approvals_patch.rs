//! Approval-gated page deletion and topology patch facades on `AppServices` (`F-R17-08`).

use std::collections::BTreeSet;

use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken};
use p2a_schema::{
    fingerprint_topology, ArchitecturePage, Topology, TopologyOperation, TopologyPatch,
};

use super::approvals::is_non_human_actor;
use super::AppServices;
use crate::workspace_service::{
    delete_page_proposal_id, ApplyTopologyCommandResult, PageMutationResult,
    WorkspaceDocumentService,
};
use crate::ApplicationError;

fn container_has_descendants(topology: &Topology, root_id: &str) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::from([root_id]);
    let mut queue: Vec<&str> = vec![root_id];
    while let Some(cur) = queue.pop() {
        if topology
            .containers
            .iter()
            .any(|c| c.parent.as_deref() == Some(cur) && visited.insert(c.id.as_str()))
            || topology
                .nodes
                .iter()
                .any(|n| n.parent.as_deref() == Some(cur))
        {
            return true;
        }
    }
    false
}

fn confirmed_destructive_delete_action(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
    approve_destructive: bool,
) -> Option<ApprovalAction> {
    let (mut need_container, mut need_node, mut all_confirmed) = (false, false, true);
    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, cascade }
                if container_has_descendants(&page.topology, id) =>
            {
                need_container = true;
                all_confirmed &= *cascade || approve_destructive;
            }
            TopologyOperation::DeleteNode { id, cascade }
                if page
                    .topology
                    .edges
                    .iter()
                    .any(|e| e.from == *id || e.to == *id) =>
            {
                need_node = true;
                all_confirmed &= *cascade || approve_destructive;
            }
            _ => {}
        }
    }
    if !all_confirmed {
        None
    } else if need_container {
        Some(ApprovalAction::DeleteContainerWithChildren)
    } else if need_node {
        Some(ApprovalAction::DeleteNodeWithEdges)
    } else {
        None
    }
}

impl AppServices {
    /// Deletes a page atomically via CAS, minting a one-time token for human-approved non-empty pages.
    #[allow(clippy::too_many_arguments)]
    pub fn delete_page_with_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        actor: &ApprovalActor,
        approve_non_empty: bool,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        let ws = self.workspace();
        let resolved_token = match approval_token {
            Some(tok) => Some(tok.clone()),
            None if approve_non_empty && !is_non_human_actor(actor) => self
                .mint_delete_page_token(
                    &ws,
                    document_id,
                    expected_revision,
                    page_id,
                    actor,
                    now_epoch_secs,
                )?,
            None => None,
        };
        ws.delete_page(
            document_id,
            expected_revision,
            page_id,
            actor,
            resolved_token.as_ref(),
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Applies a manual semantic `TopologyPatch` with CAS, 4-layer validation, and destructive approval.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_topology_patch_with_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approve_destructive: bool,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let ws = self.workspace();
        let resolved_token = match approval_token {
            Some(tok) => Some(tok.clone()),
            None if !is_non_human_actor(actor) => self.mint_topology_patch_token(
                &ws,
                document_id,
                expected_revision,
                patch,
                actor,
                approve_destructive,
                now_epoch_secs,
            )?,
            None => None,
        };
        let snap = self.catalog.snapshot();
        ws.apply_topology_command(
            document_id,
            expected_revision,
            patch,
            &snap,
            actor,
            resolved_token.as_ref(),
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    fn mint_delete_page_token(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<Option<ApprovalToken>, ApplicationError> {
        let Some(live_doc) = ws.open_document(document_id)? else {
            return Ok(None);
        };
        if live_doc.document_revision != expected_revision || live_doc.pages.len() <= 1 {
            return Ok(None);
        }
        let Some(page) = live_doc.pages.iter().find(|p| p.id == page_id) else {
            return Ok(None);
        };
        let non_empty = !page.topology.containers.is_empty()
            || !page.topology.nodes.is_empty()
            || !page.topology.edges.is_empty();
        if !non_empty {
            return Ok(None);
        }
        let live_fp = fingerprint_topology(&live_doc)?;
        let nonce = self.random_nonce_hex()?;
        WorkspaceDocumentService::issue_signed_action_token(
            &delete_page_proposal_id(page_id),
            ApprovalAction::DeleteContainerWithChildren,
            actor.clone(),
            document_id,
            expected_revision,
            &live_fp,
            now_epoch_secs,
            300,
            nonce,
            self.approval_verifier.as_ref(),
        )
        .map(Some)
    }

    #[allow(clippy::too_many_arguments)]
    fn mint_topology_patch_token(
        &self,
        ws: &WorkspaceDocumentService<'_>,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approve_destructive: bool,
        now_epoch_secs: u64,
    ) -> Result<Option<ApprovalToken>, ApplicationError> {
        let Some(live_doc) = ws.open_document(document_id)? else {
            return Ok(None);
        };
        let Some(page) = live_doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
            return Ok(None);
        };
        let Some(action) = confirmed_destructive_delete_action(page, patch, approve_destructive)
        else {
            return Ok(None);
        };
        let nonce = self.random_nonce_hex()?;
        WorkspaceDocumentService::issue_signed_action_token(
            &patch.source.request_id,
            action,
            actor.clone(),
            document_id,
            expected_revision,
            &patch.base_topology_fingerprint,
            now_epoch_secs,
            300,
            nonce,
            self.approval_verifier.as_ref(),
        )
        .map(Some)
    }
}
