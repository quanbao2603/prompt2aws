//! Document CRUD, samples, YAML/Draw.io import, canvas mutations, and version history IPC.

use std::collections::BTreeSet;

use p2a_application::{
    AddElementRequest, AutoLayoutRequest, CreateFromSampleRequest, DrawioImportOptions,
    ImportYamlOrJsonRequest, RenderArchitectureRequest, SampleDocumentOutcome,
    WorkspaceDocumentService,
};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::{
    fingerprint_full, fingerprint_topology, ArchitectureDocument, ArchitecturePage, LayoutPatch,
    Topology, TopologyOperation, TopologyPatch,
};
use serde_json::json;

use crate::{
    next_random_nonce, unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION,
};

impl DesktopIpcBridge {
    pub(crate) fn open_doc(&self, id: &str) -> Result<ArchitectureDocument, DesktopIpcResponse> {
        self.ws()
            .open_document(id)?
            .ok_or_else(|| DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"))
    }

    pub fn cmd_list_documents(&self) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let docs = self.ws().list_documents()?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "documents": docs }))
        })())
    }

    pub fn cmd_get_document(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "document": doc }))
        })())
    }

    pub fn cmd_save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        summary: &str,
    ) -> DesktopIpcResponse {
        self.cmd_save_document_with_approval(expected_revision, doc, summary, false, None)
    }

    pub fn cmd_save_document_with_approval(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        summary: &str,
        approve_destructive: bool,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let now = unix_now();
            let ws = self.ws();
            let snap = self.services.catalog.snapshot();
            let resolved_token = if let Some(tok) = approval_token {
                Some(tok.clone())
            } else if approve_destructive && expected_revision.is_some() {
                let nonce = next_random_nonce()?;
                let preview = ws.preview_replace_document(
                    expected_revision,
                    doc,
                    &snap,
                    &ApprovalActor::WebUser,
                    Some(nonce),
                    self.services.approval_verifier.as_ref(),
                    now,
                )?;
                if let Some(reason) = preview.approval_denied_reason {
                    return Err(DesktopIpcResponse::err("APP_APPROVAL_REJECTED", reason));
                }
                preview.approval_token
            } else {
                None
            };
            let (sum, ver) = ws
                .save_document(
                    expected_revision,
                    doc,
                    &snap,
                    &ApprovalActor::WebUser,
                    summary,
                    resolved_token.as_ref(),
                    self.services.approval_verifier.as_ref(),
                    now,
                )
                .map_err(|err| match &err {
                    p2a_application::ApplicationError::ApprovalRejected { reason }
                        if !reason.to_ascii_lowercase().contains("signature")
                            && !reason.to_ascii_lowercase().contains("mismatch")
                            && !reason.to_ascii_lowercase().contains("expired")
                            && !reason.to_ascii_lowercase().contains("nonce")
                            && !reason.to_ascii_lowercase().contains("denied")
                            && !reason.to_ascii_lowercase().contains("replay")
                            && !reason
                                .to_ascii_lowercase()
                                .contains("invalid approval token") =>
                    {
                        DesktopIpcResponse::err("APP_APPROVAL_REQUIRED", err.to_string())
                    }
                    _ => DesktopIpcResponse::from_app(err),
                })?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "document": sum, "version": ver }))
        })())
    }

    pub fn cmd_preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        issue_approval_token: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let now = unix_now();
            let nonce = if issue_approval_token {
                Some(next_random_nonce()?)
            } else {
                None
            };
            let snap = self.services.catalog.snapshot();
            let preview = self.ws().preview_replace_document(
                expected_revision,
                doc,
                &snap,
                &ApprovalActor::WebUser,
                nonce,
                self.services.approval_verifier.as_ref(),
                now,
            )?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "preview": preview }))
        })())
    }

    pub fn cmd_commit_replace_document(
        &self,
        document_id: &str,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        summary: &str,
        approve_destructive: bool,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        if doc.meta.id != document_id {
            return DesktopIpcResponse::err(
                "INVALID_INPUT",
                format!(
                    "document_id '{document_id}' does not match payload document.meta.id '{}'",
                    doc.meta.id
                ),
            );
        }
        self.cmd_save_document_with_approval(
            expected_revision,
            doc,
            summary,
            approve_destructive,
            approval_token,
        )
    }

    pub fn cmd_create_from_sample(
        &self,
        sample_id: &str,
        document_id: Option<String>,
        title: Option<String>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let ws = self.ws();
            let req = CreateFromSampleRequest {
                sample_id: sample_id.to_string(),
                document_id,
                title,
            };
            let out = self.services.samples.create_from_sample(
                &ws,
                req,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(sample_outcome_value(out, false))
        })())
    }

    pub fn cmd_reset_sample(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let ws = self.ws();
            let out = self.services.samples.reset_example_document(
                &ws,
                document_id,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(sample_outcome_value(out, true))
        })())
    }

    pub fn cmd_save_copy(&self, document_id: &str, title: Option<String>) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let ws = self.ws();
            let out = self.services.samples.save_document_copy(
                &ws,
                document_id,
                title.as_deref(),
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(sample_outcome_value(out, false))
        })())
    }

    pub fn p2a_save_copy(&self, document_id: &str, title: Option<String>) -> DesktopIpcResponse {
        self.cmd_save_copy(document_id, title)
    }

    pub fn p2a_request_delete_approval(
        &self,
        document_id: &str,
        expected_document_revision: u64,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let nonce = next_random_nonce()?;
            let challenge = self.ws().request_delete_document_approval(
                document_id,
                expected_document_revision,
                ApprovalActor::WebUser,
                nonce,
                self.services.approval_verifier.as_ref(),
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "proposal_id": challenge.proposal_id,
                "approval_token": challenge.approval_token,
                "topology_fingerprint": challenge.topology_fingerprint,
                "expires_at_epoch_secs": challenge.expires_at_epoch_secs
            }))
        })())
    }

    pub fn p2a_delete_document(
        &self,
        document_id: &str,
        expected_document_revision: u64,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        if approval_token.is_none() {
            return DesktopIpcResponse::err(
                "APP_APPROVAL_REQUIRED",
                "explicit approval token is required to delete document",
            );
        }
        DesktopIpcResponse::from_res((|| {
            let deleted = self.ws().delete_document_approved(
                expected_document_revision,
                document_id,
                &ApprovalActor::WebUser,
                approval_token,
                self.services.approval_verifier.as_ref(),
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "deleted": deleted
            }))
        })())
    }

    pub fn cmd_import_yaml(
        &self,
        content: &str,
        format: Option<String>,
        document_id_override: Option<String>,
        save: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let ws = self.ws();
            let req = ImportYamlOrJsonRequest {
                content: content.to_string(),
                format,
                document_id_override,
                save,
            };
            let out = self.services.samples.import_yaml_or_json(
                Some(&ws),
                req,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": out.document, "migration": out.migration,
                "validation": out.validation, "summary": out.summary, "version": out.version,
                "saved": out.summary.is_some()
            }))
        })())
    }

    pub fn cmd_import_drawio(
        &self,
        xml: &str,
        document_id: Option<String>,
        page_name: Option<String>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let opts = DrawioImportOptions {
                document_id: document_id.unwrap_or_else(|| "imported-drawio".to_string()),
                page_name: page_name.unwrap_or_else(|| "Page-1".to_string()),
                ..DrawioImportOptions::default()
            };
            let imp =
                self.services
                    .import_drawio_preview(xml.as_bytes(), &opts, Default::default())?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "requires_approval": imp.import.requires_approval,
                "fidelity": imp.import.fidelity, "summary": imp.import.summary,
                "warnings": imp.import.warnings, "validation": imp.validation, "document": imp.import.document
            }))
        })())
    }

    pub fn cmd_layout_document(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let res = self.services.render_architecture(
                &doc,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "document_revision": doc.document_revision,
                "topology_fingerprint": fingerprint_topology(&doc).unwrap_or_default(),
                "full_fingerprint": fingerprint_full(&doc).unwrap_or_default(),
                "document": doc, "validation": res.validation, "layouts": res.layouts
            }))
        })())
    }

    pub fn cmd_apply_layout_patch(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.ws().apply_layout_command(
                document_id,
                expected_revision,
                patch,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            let req = RenderArchitectureRequest {
                page_id: Some(patch.target_page_id.clone()),
                ..Default::default()
            };
            let layout = self
                .services
                .render_architecture(&res.document, &req, &NeverCancelled)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": res.document,
                "topology_fingerprint": fingerprint_topology(&res.document).unwrap_or_default(),
                "full_fingerprint": fingerprint_full(&res.document).unwrap_or_default(),
                "summary": res.summary, "version": res.version, "layouts": layout.layouts
            }))
        })())
    }

    pub fn cmd_apply_topology_patch(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        approve_destructive: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let now = unix_now();
            let ws = self.ws();
            let token = resolve_topology_approval_token(
                self,
                &ws,
                document_id,
                expected_revision,
                patch,
                approve_destructive,
                now,
            )?;
            let snap = self.services.catalog.snapshot();
            let res = ws.apply_topology_command(
                document_id,
                expected_revision,
                patch,
                &snap,
                &ApprovalActor::CanvasUser,
                token.as_ref(),
                self.services.approval_verifier.as_ref(),
                now,
            )?;
            let layout = self.services.render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": res.document,
                "topology_fingerprint": fingerprint_topology(&res.document).unwrap_or_default(),
                "full_fingerprint": fingerprint_full(&res.document).unwrap_or_default(),
                "summary": res.summary, "version": res.version,
                "validation": res.validation, "layouts": layout.layouts
            }))
        })())
    }

    pub fn cmd_add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.services.add_element_atomic(
                document_id,
                req,
                &ApprovalActor::CanvasUser,
                unix_now(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": res.document, "summary": res.summary,
                "version": res.version, "validation": res.validation,
                "topology_fingerprint": res.topology_fingerprint, "full_fingerprint": res.full_fingerprint,
                "layouts": res.layouts, "added_id": res.added_id, "added_type": res.added_type,
                "added_edge_id": res.added_edge_id
            }))
        })())
    }

    pub fn cmd_auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.services.auto_layout_atomic(
                document_id,
                req,
                &ApprovalActor::CanvasUser,
                unix_now(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": res.document, "summary": res.summary,
                "version": res.version, "validation": res.validation,
                "topology_fingerprint": res.topology_fingerprint, "full_fingerprint": res.full_fingerprint,
                "layouts": res.layouts, "adopted_count": res.adopted_count
            }))
        })())
    }
}

fn sample_outcome_value(outcome: SampleDocumentOutcome, is_reset: bool) -> serde_json::Value {
    let mut obj = json!({
        "api_version": API_CONTRACT_VERSION, "document": outcome.document,
        "topology_fingerprint": fingerprint_topology(&outcome.document).unwrap_or_default(),
        "full_fingerprint": fingerprint_full(&outcome.document).unwrap_or_default(),
        "summary": outcome.summary, "version": outcome.version,
        "validation": outcome.rendered.validation, "layouts": outcome.rendered.layouts,
        "is_example": outcome.is_example
    });
    if is_reset {
        obj["reset"] = json!(true);
    }
    obj
}

fn resolve_topology_approval_token(
    bridge: &DesktopIpcBridge,
    ws: &WorkspaceDocumentService<'_>,
    doc_id: &str,
    expected_revision: u64,
    patch: &TopologyPatch,
    approve_destructive: bool,
    now: u64,
) -> Result<Option<ApprovalToken>, DesktopIpcResponse> {
    let Ok(Some(live_doc)) = ws.open_document(doc_id) else {
        return Ok(None);
    };
    let Some(page) = live_doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
        return Ok(None);
    };
    let Some(action) = confirmed_destructive_delete_action(page, patch, approve_destructive) else {
        return Ok(None);
    };
    let nonce = next_random_nonce()?;
    Ok(Some(WorkspaceDocumentService::issue_signed_action_token(
        &patch.source.request_id,
        action,
        ApprovalActor::CanvasUser,
        doc_id,
        expected_revision,
        &patch.base_topology_fingerprint,
        now,
        300,
        nonce,
        bridge.services().approval_verifier.as_ref(),
    )?))
}

fn confirmed_destructive_delete_action(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
    approve_destructive: bool,
) -> Option<ApprovalAction> {
    let (mut need_c, mut need_n, mut all_ok) = (false, false, true);
    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, cascade }
                if container_has_descendants(&page.topology, id) =>
            {
                need_c = true;
                all_ok &= *cascade || approve_destructive;
            }
            TopologyOperation::DeleteNode { id, cascade }
                if page
                    .topology
                    .edges
                    .iter()
                    .any(|e| e.from == *id || e.to == *id) =>
            {
                need_n = true;
                all_ok &= *cascade || approve_destructive;
            }
            _ => {}
        }
    }
    if !all_ok {
        None
    } else if need_c {
        Some(ApprovalAction::DeleteContainerWithChildren)
    } else if need_n {
        Some(ApprovalAction::DeleteNodeWithEdges)
    } else {
        None
    }
}

fn container_has_descendants(topology: &Topology, root_id: &str) -> bool {
    let mut visited = BTreeSet::from([root_id]);
    let mut queue = vec![root_id];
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
