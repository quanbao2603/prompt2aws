//! In-process versioned desktop IPC command bridge (`apps/prompt2aws-desktop`, `phase-9` §2).
//!
//! Architectural & security invariants:
//! - Calls `p2a-application` in-process without opening any TCP port by default.
//! - Confines all file imports/exports to the allowlisted workspace via `WorkspaceProjectStore`.
//! - Versioned IPC envelope (`ipc_version = "v1"`) with strict error mapping.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::{
    estimate_architecture_cost_offline, ExportArchitectureRequest, ExportArchitectureService,
    ExportFormat, LayoutService, NoIconAssets, RenderArchitectureRequest, WorkspaceDocumentService,
};
use p2a_iac::generate_terraform_bundle;
use p2a_infrastructure::RuntimeWiring;
use p2a_ports::{ApprovalActor, NetworkState, NeverCancelled};
use p2a_schema::{ArchitectureDocument, LayoutPatch};
use p2a_simulation::{simulate_architecture, SimulationConfig};
use p2a_validator::ValidatorOptions;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DESKTOP_IPC_VERSION: &str = "v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopIpcResponse {
    pub ipc_version: String,
    pub ok: bool,
    pub network_state: NetworkState,
    pub data: Option<Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl DesktopIpcResponse {
    fn ok(data: Value) -> Self {
        Self {
            ipc_version: DESKTOP_IPC_VERSION.to_string(),
            ok: true,
            network_state: NetworkState::LocalOnly,
            data: Some(data),
            error_code: None,
            error_message: None,
        }
    }

    fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ipc_version: DESKTOP_IPC_VERSION.to_string(),
            ok: false,
            network_state: NetworkState::LocalOnly,
            data: None,
            error_code: Some(code.into()),
            error_message: Some(message.into()),
        }
    }
}

/// Stateful in-process desktop command dispatcher backed by local SQLite + workspace allowlist.
#[derive(Debug)]
pub struct DesktopIpcBridge {
    wiring: Arc<RuntimeWiring>,
}

impl DesktopIpcBridge {
    pub fn new(wiring: Arc<RuntimeWiring>) -> Self {
        Self { wiring }
    }

    fn ws(&self) -> WorkspaceDocumentService<'_> {
        WorkspaceDocumentService::new(
            self.wiring.repo.as_ref(),
            self.wiring.repo.as_ref(),
            self.wiring.repo.as_ref(),
            &self.wiring.policy,
        )
    }

    pub fn cmd_list_documents(&self) -> DesktopIpcResponse {
        match self.ws().list_documents() {
            Ok(docs) => DesktopIpcResponse::ok(json!({ "documents": docs })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_restore_version(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        approved: bool,
    ) -> DesktopIpcResponse {
        match self.ws().restore_version(
            document_id,
            version_id,
            expected_revision,
            &ApprovalActor::WebUser,
            approved,
            unix_now(),
        ) {
            Ok(restored) => DesktopIpcResponse::ok(json!({
                "document": restored.document,
                "version": restored.version
            })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        summary: &str,
    ) -> DesktopIpcResponse {
        match self.ws().save_document(
            expected_revision,
            doc,
            &ApprovalActor::WebUser,
            summary,
            unix_now(),
        ) {
            Ok((sum, ver)) => DesktopIpcResponse::ok(json!({ "document": sum, "version": ver })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_layout_document(&self, document_id: &str) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        match LayoutService::new(&self.wiring.catalog)
            .render_architecture(&doc, &RenderArchitectureRequest::default())
        {
            Ok(res) => DesktopIpcResponse::ok(json!({
                "document_revision": doc.document_revision,
                "validation": res.validation,
                "layouts": res.layouts
            })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_apply_layout_patch(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
    ) -> DesktopIpcResponse {
        match self.ws().apply_layout_command(
            document_id,
            expected_revision,
            patch,
            &ApprovalActor::WebUser,
            unix_now(),
        ) {
            Ok(res) => DesktopIpcResponse::ok(json!({
                "summary": res.summary,
                "version": res.version
            })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_export_to_workspace(
        &self,
        document_id: &str,
        format: ExportFormat,
        out_relative_path: &str,
    ) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        let exported = match ExportArchitectureService::new(&self.wiring.catalog).export(
            &doc,
            &ExportArchitectureRequest {
                format,
                ..Default::default()
            },
            &NoIconAssets,
        ) {
            Ok(r) => r,
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        match self
            .wiring
            .workspace_fs
            .write_bytes_atomic(Path::new(out_relative_path), &exported.output.bytes)
        {
            Ok(path) => DesktopIpcResponse::ok(json!({
                "output_path": path.to_string_lossy(),
                "byte_len": exported.output.bytes.len(),
                "provenance": exported.output.provenance
            })),
            Err(err) => DesktopIpcResponse::err(err.code(), err.to_string()),
        }
    }

    pub fn cmd_workbench_snapshot(&self, document_id: &str, seed: u64) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        let tf = generate_terraform_bundle(
            &doc,
            &self.wiring.catalog,
            None,
            ValidatorOptions::default(),
        );
        let pricing = estimate_architecture_cost_offline(&doc, None);
        let sim = simulate_architecture(
            &doc,
            &SimulationConfig {
                seed,
                ..Default::default()
            },
            &NeverCancelled,
        );
        match (tf, pricing, sim) {
            (Ok(t), Ok(p), Ok(s)) => DesktopIpcResponse::ok(json!({
                "terraform_files": t.files.keys().collect::<Vec<_>>(),
                "pricing": p,
                "simulation": s
            })),
            (Err(e), _, _) => DesktopIpcResponse::err("IAC_ERROR", e.to_string()),
            (_, Err(e), _) => DesktopIpcResponse::err("PRICING_ERROR", e),
            (_, _, Err(e)) => DesktopIpcResponse::err("SIM_ERROR", e.to_string()),
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
