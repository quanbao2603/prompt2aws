//! Multi-page CRUD and atomic node reparenting Desktop IPC commands (`F-R17-09`).

use p2a_application::workspace_service::PageMutationResult;
use p2a_application::{MoveNodeParentRequest, RenderArchitectureRequest};
use p2a_ports::{ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument, FlowDirection};
use serde_json::{json, Value};

use crate::{unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION};

impl DesktopIpcBridge {
    pub fn cmd_preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        issue_approval_token: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let preview = self.services.preview_replace_document(
                expected_revision,
                doc,
                &ApprovalActor::WebUser,
                issue_approval_token,
                unix_now(),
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

    pub fn cmd_add_page(
        &self,
        document_id: &str,
        expected_document_revision: u64,
        name: &str,
        direction: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let dir = parse_flow_direction(direction)?;
            let res = self.ws().add_page(
                document_id,
                expected_document_revision,
                name,
                dir,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(self.page_mutation_value(res))
        })())
    }

    pub fn cmd_rename_page(
        &self,
        document_id: &str,
        page_id: &str,
        expected_document_revision: u64,
        name: &str,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.ws().rename_page(
                document_id,
                expected_document_revision,
                page_id,
                name,
                &ApprovalActor::WebUser,
                unix_now(),
            )?;
            Ok(self.page_mutation_value(res))
        })())
    }

    pub fn cmd_delete_page(
        &self,
        document_id: &str,
        page_id: &str,
        expected_document_revision: u64,
        approve_destructive: bool,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self
                .services
                .delete_page_with_approval(
                    document_id,
                    expected_document_revision,
                    page_id,
                    &ApprovalActor::WebUser,
                    approve_destructive,
                    approval_token,
                    unix_now(),
                )
                .map_err(DesktopIpcResponse::from_app_approval)?;
            Ok(self.page_mutation_value(res))
        })())
    }

    pub fn cmd_move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.services.move_node_parent_atomic(
                document_id,
                req,
                &ApprovalActor::CanvasUser,
                unix_now(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "document": res.document,
                "summary": res.summary,
                "version": res.version,
                "validation": res.validation,
                "topology_fingerprint": res.topology_fingerprint,
                "full_fingerprint": res.full_fingerprint,
                "layouts": res.layouts,
                "node_id": res.node_id,
                "new_parent_id": res.new_parent_id
            }))
        })())
    }

    fn page_mutation_value(&self, res: PageMutationResult) -> Value {
        let topo_fp = fingerprint_topology(&res.document).unwrap_or_default();
        let full_fp = fingerprint_full(&res.document).unwrap_or_default();
        let layouts = self
            .services
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )
            .ok()
            .and_then(|r| serde_json::to_value(r.layouts).ok())
            .unwrap_or_else(|| json!([]));
        json!({
            "api_version": API_CONTRACT_VERSION,
            "page_id": res.page_id,
            "document": res.document,
            "document_revision": res.document.document_revision,
            "topology_fingerprint": topo_fp,
            "full_fingerprint": full_fp,
            "summary": res.summary,
            "version": res.version,
            "layouts": layouts
        })
    }
}

fn parse_flow_direction(raw: Option<&str>) -> Result<Option<FlowDirection>, DesktopIpcResponse> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match val.to_ascii_uppercase().as_str() {
        "LR" => Ok(Some(FlowDirection::Lr)),
        "TB" => Ok(Some(FlowDirection::Tb)),
        "RL" => Ok(Some(FlowDirection::Rl)),
        "BT" => Ok(Some(FlowDirection::Bt)),
        _ => Err(DesktopIpcResponse::err(
            "INVALID_FLOW_DIRECTION",
            format!("unsupported page direction '{val}' (expected LR|TB|RL|BT)"),
        )),
    }
}
