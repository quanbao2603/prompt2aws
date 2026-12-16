//! Canvas atomic edit & topology patch approval methods on [`DocumentCommands`] (`S2-2`).

use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, CancellationCheck};
use p2a_schema::patch::{TopologyOperation, TopologyPatch};
use p2a_schema::{fingerprint_topology, ArchitecturePage, LayoutPatch};

use super::document_commands::DocumentCommands;
use super::requests::ApplyTopologyPatchWithApprovalRequest;
use crate::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::workspace_service::{
    count_container_descendants, AddElementRequest, AddElementResult, ApplyLayoutCommandResult,
    ApplyTopologyCommandRequest, ApplyTopologyCommandResult, AutoLayoutRequest, AutoLayoutResult,
    CanvasEditService, DuplicateElementsRequest, DuplicateElementsResult, MoveNodeParentRequest,
    MoveNodeParentResult,
};
use crate::ApplicationError;

impl<'a> DocumentCommands<'a> {
    pub fn add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AddElementResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).add_element_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AutoLayoutResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).auto_layout_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<MoveNodeParentResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).move_node_parent_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn duplicate_elements_atomic(
        &self,
        document_id: &str,
        req: &DuplicateElementsRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<DuplicateElementsResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).duplicate_elements_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn apply_layout_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyLayoutCommandResult, ApplicationError> {
        CanvasEditService::new(self.lifecycle()).apply_layout_command(
            document_id,
            expected_revision,
            patch,
            actor,
            now_epoch_secs,
        )
    }

    pub fn apply_topology_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).apply_topology_command(
            ApplyTopologyCommandRequest {
                document_id,
                expected_revision,
                patch,
                catalog: &snap,
                actor,
                approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs,
            },
        )
    }

    pub fn apply_topology_patch_with_approval(
        &self,
        req: ApplyTopologyPatchWithApprovalRequest<'_>,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let is_non_human = matches!(
            req.actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        );
        let resolved_token = match req.approval_token {
            Some(tok) => Some(tok.clone()),
            None if !is_non_human => self.mint_topology_patch_token(
                req.document_id,
                req.expected_revision,
                req.patch,
                req.actor,
                req.approve_destructive,
                req.now_epoch_secs,
            )?,
            None => None,
        };
        self.apply_topology_command(
            req.document_id,
            req.expected_revision,
            req.patch,
            req.actor,
            resolved_token.as_ref(),
            req.now_epoch_secs,
        )
    }

    fn mint_topology_patch_token(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approve_destructive: bool,
        now_epoch_secs: u64,
    ) -> Result<Option<ApprovalToken>, ApplicationError> {
        let Some(live_doc) = self.doc_reads.get_document(document_id)? else {
            return Ok(None);
        };
        let Some(page) = live_doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
            return Ok(None);
        };
        let Some(action) = confirmed_destructive_delete_action(page, patch, approve_destructive)
        else {
            return Ok(None);
        };
        let live_fp = fingerprint_topology(&live_doc)?;
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: &patch.source.request_id,
                action,
                actor: actor.clone(),
                document_id,
                expected_revision,
                topology_fingerprint: &live_fp,
                now_epoch_secs,
                ttl_secs: 300,
                nonce,
            },
            self.approval_verifier,
        )
        .map(Some)
    }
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
                if count_container_descendants(&page.topology, id) > 0 =>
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
