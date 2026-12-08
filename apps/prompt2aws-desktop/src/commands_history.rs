//! Version history, logical Undo/Redo, and historical restore Desktop IPC commands (`F-R17-06`).

use p2a_ports::{ApprovalActor, ApprovalToken};
use serde_json::json;

use crate::{unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION};

impl DesktopIpcBridge {
    pub fn cmd_list_versions(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let h = self.services.get_history_state(document_id)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "versions": h.versions,
                "history_cursor": {
                    "current_version_id": h.current_version_id,
                    "can_undo": h.can_undo,
                    "can_redo": h.can_redo,
                    "redo_count": h.redo_count
                }
            }))
        })())
    }

    pub fn cmd_undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.services.undo_document(
                document_id,
                expected_revision,
                &ApprovalActor::WebUser,
                approval_token,
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "document": res.document,
                "summary": res.summary,
                "target_version_id": res.target_version_id,
                "target_version_revision": res.target_version_revision,
                "history_cursor": {
                    "current_version_id": res.history.current_version_id,
                    "can_undo": res.history.can_undo,
                    "can_redo": res.history.can_redo,
                    "redo_count": res.history.redo_count
                }
            }))
        })())
    }

    pub fn cmd_redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        approval_token: Option<&ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.services.redo_document(
                document_id,
                expected_revision,
                &ApprovalActor::WebUser,
                approval_token,
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "document": res.document,
                "summary": res.summary,
                "target_version_id": res.target_version_id,
                "target_version_revision": res.target_version_revision,
                "history_cursor": {
                    "current_version_id": res.history.current_version_id,
                    "can_undo": res.history.can_undo,
                    "can_redo": res.history.can_redo,
                    "redo_count": res.history.redo_count
                }
            }))
        })())
    }

    pub fn cmd_restore_version(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        approved: bool,
    ) -> DesktopIpcResponse {
        if !approved {
            return DesktopIpcResponse::err(
                "APP_APPROVAL_REQUIRED",
                "explicit human approval is required to restore a historical version",
            );
        }
        DesktopIpcResponse::from_res((|| {
            let restored = self.services.restore_version_with_approval(
                document_id,
                version_id,
                expected_revision,
                &ApprovalActor::WebUser,
                approved,
                None,
                unix_now(),
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "document": restored.document,
                "version": restored.version,
                "target_version_revision": restored.target_version_revision
            }))
        })())
    }
}
