//! In-process versioned desktop IPC command bridge (`apps/prompt2aws-desktop`, `phase-9` §2).
//!
//! Architectural & security invariants:
//! - Calls `p2a_application::AppServices` in-process without opening any TCP port by default.
//! - Confines all file exports strictly to the allowlisted workspace root with atomic writes.
//! - Versioned IPC envelope (`ipc_version = "v1"`) with strict error mapping.

use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::{
    AppServices, ExportArchitectureRequest, ExportFormat, RenderArchitectureRequest,
    WorkspaceDocumentService,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalAction, ApprovalActor, NetworkState, NeverCancelled};
use p2a_schema::{fingerprint_topology, ArchitectureDocument, LayoutPatch};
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

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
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

/// Stateful in-process desktop command dispatcher backed strictly by `Arc<AppServices>`
/// and a confined workspace directory allowlist.
#[derive(Debug)]
pub struct DesktopIpcBridge {
    services: Arc<AppServices>,
    workspace_dir: PathBuf,
}

impl DesktopIpcBridge {
    /// Builds a desktop IPC bridge from an injected `Arc<AppServices>` and workspace root.
    pub fn new(services: Arc<AppServices>, workspace_dir: PathBuf) -> Self {
        Self {
            services,
            workspace_dir,
        }
    }

    /// Convenience constructor wired from the single composition root `AppContainer`.
    pub fn from_container(container: &AppContainer) -> Self {
        Self::new(container.services(), container.config.workspace_dir.clone())
    }

    /// Returns a cloned handle to the underlying `Arc<AppServices>`.
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    fn ws(&self) -> WorkspaceDocumentService<'_> {
        self.services.workspace()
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
        if !approved {
            return DesktopIpcResponse::err(
                "APP_APPROVAL_REQUIRED",
                "explicit human approval is required to restore a historical version",
            );
        }
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        let live_fp = match fingerprint_topology(&doc) {
            Ok(fp) => fp,
            Err(err) => return DesktopIpcResponse::err("FINGERPRINT_ERROR", err.to_string()),
        };
        let mut nonce_bytes = [0u8; 16];
        if let Err(err) = getrandom::fill(&mut nonce_bytes) {
            return DesktopIpcResponse::err(
                "SECURITY_RNG_ERROR",
                format!("OS CSPRNG failed while generating restore nonce: {err}"),
            );
        }
        let now = unix_now();
        let token = match WorkspaceDocumentService::issue_signed_action_token(
            version_id,
            ApprovalAction::RestoreVersion,
            ApprovalActor::WebUser,
            document_id,
            expected_revision,
            &live_fp,
            now,
            300,
            hex::encode(nonce_bytes),
            self.services.approval_verifier.as_ref(),
        ) {
            Ok(tok) => tok,
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        match self.ws().restore_version(
            document_id,
            version_id,
            expected_revision,
            &ApprovalActor::WebUser,
            &token,
            self.services.approval_verifier.as_ref(),
            now,
        ) {
            Ok(restored) => DesktopIpcResponse::ok(json!({
                "document": restored.document,
                "version": restored.version,
                "target_version_revision": restored.target_version_revision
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
        match self.services.render_architecture(
            &doc,
            &RenderArchitectureRequest::default(),
            &NeverCancelled,
        ) {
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
        let exported = match self.services.export_architecture(
            &doc,
            &ExportArchitectureRequest {
                format,
                ..Default::default()
            },
            &NeverCancelled,
        ) {
            Ok(r) => r,
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        match write_bytes_in_workspace(
            &self.workspace_dir,
            Path::new(out_relative_path),
            &exported.output.bytes,
        ) {
            Ok(path) => DesktopIpcResponse::ok(json!({
                "output_path": path.to_string_lossy(),
                "byte_len": exported.output.bytes.len(),
                "provenance": exported.output.provenance
            })),
            Err((code, msg)) => DesktopIpcResponse::err(code, msg),
        }
    }

    pub fn cmd_generate_terraform(&self, document_id: &str) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        match self
            .services
            .iac
            .generate_terraform_bundle(&doc, None, Default::default())
        {
            Ok(bundle) => DesktopIpcResponse::ok(json!({ "bundle": bundle })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_simulate(&self, document_id: &str, seed: u64) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        let sim_cfg = match serde_json::from_value(json!({
            "page_id": Value::Null,
            "seed": seed,
            "initial_requests": 200u32,
            "max_events": 50_000u64,
            "mode": "pure"
        })) {
            Ok(cfg) => cfg,
            Err(err) => return DesktopIpcResponse::err("SIM_INVALID_CONFIG", err.to_string()),
        };
        match self.services.simulation.simulate_architecture(
            &doc,
            &sim_cfg,
            Default::default(),
            &NeverCancelled,
        ) {
            Ok(outcome) => DesktopIpcResponse::ok(json!({
                "provenance": outcome.provenance,
                "run": outcome.run
            })),
            Err(err) => DesktopIpcResponse::err(err.error_code(), err.to_string()),
        }
    }

    pub fn cmd_workbench_snapshot(&self, document_id: &str, seed: u64) -> DesktopIpcResponse {
        let doc = match self.ws().open_document(document_id) {
            Ok(Some(d)) => d,
            Ok(None) => return DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found"),
            Err(err) => return DesktopIpcResponse::err(err.error_code(), err.to_string()),
        };
        let sim_cfg = match serde_json::from_value(json!({
            "page_id": Value::Null,
            "seed": seed,
            "initial_requests": 200u32,
            "max_events": 50_000u64,
            "mode": "pure"
        })) {
            Ok(cfg) => cfg,
            Err(err) => return DesktopIpcResponse::err("SIM_INVALID_CONFIG", err.to_string()),
        };
        let tf = self
            .services
            .iac
            .generate_terraform_bundle(&doc, None, Default::default());
        let pricing = self.services.pricing.estimate_offline(&doc, None);
        let sim = self.services.simulation.simulate_architecture(
            &doc,
            &sim_cfg,
            Default::default(),
            &NeverCancelled,
        );
        match (tf, pricing, sim) {
            (Ok(t), Ok(p), Ok(s)) => DesktopIpcResponse::ok(json!({
                "terraform_files": t.files.keys().collect::<Vec<_>>(),
                "pricing": p,
                "simulation": s.run,
                "simulation_provenance": s.provenance
            })),
            (Err(e), _, _) => DesktopIpcResponse::err(e.error_code(), e.to_string()),
            (_, Err(e), _) => DesktopIpcResponse::err(e.error_code(), e.to_string()),
            (_, _, Err(e)) => DesktopIpcResponse::err(e.error_code(), e.to_string()),
        }
    }
}

/// Resolves a workspace-relative path strictly inside `workspace_root` (blocking traversal,
/// absolute paths, control characters, and symlink escapes) and writes bytes atomically.
fn write_bytes_in_workspace(
    workspace_root: &Path,
    rel: &Path,
    bytes: &[u8],
) -> Result<PathBuf, (&'static str, String)> {
    let raw_str = rel.to_string_lossy();
    if raw_str.is_empty() || raw_str.chars().any(|c| c.is_control()) {
        return Err((
            "DESKTOP_PATH_TRAVERSAL",
            "path must be non-empty and free of control characters".to_string(),
        ));
    }
    if rel.is_absolute() {
        return Err((
            "DESKTOP_PATH_TRAVERSAL",
            "absolute paths are forbidden; supply a workspace-relative path".to_string(),
        ));
    }
    fs::create_dir_all(workspace_root).map_err(|err| {
        (
            "DESKTOP_IO_FAILED",
            format!(
                "failed creating workspace root '{}': {err}",
                workspace_root.display()
            ),
        )
    })?;
    let canonical_root = fs::canonicalize(workspace_root).map_err(|err| {
        (
            "DESKTOP_IO_FAILED",
            format!("failed canonicalizing workspace root: {err}"),
        )
    })?;

    let mut normalized = canonical_root.clone();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                normalized.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&normalized) {
                    if meta.file_type().is_symlink() {
                        return Err((
                            "DESKTOP_PATH_TRAVERSAL",
                            format!(
                                "symlink/reparse traversal rejected at '{}'",
                                normalized.display()
                            ),
                        ));
                    }
                    if let Ok(canon) = fs::canonicalize(&normalized) {
                        if !canon.starts_with(&canonical_root) {
                            return Err((
                                "DESKTOP_PATH_TRAVERSAL",
                                "path component escapes workspace root allowlist".to_string(),
                            ));
                        }
                    }
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err((
                    "DESKTOP_PATH_TRAVERSAL",
                    format!("path traversal rejected for '{}'", rel.display()),
                ));
            }
        }
    }

    let mut check = normalized.as_path();
    while !check.exists() {
        let Some(parent) = check.parent() else {
            break;
        };
        check = parent;
    }
    if check.exists() {
        let canon_ancestor = fs::canonicalize(check).map_err(|err| {
            (
                "DESKTOP_IO_FAILED",
                format!("failed checking ancestor path: {err}"),
            )
        })?;
        if !canon_ancestor.starts_with(&canonical_root) {
            return Err((
                "DESKTOP_PATH_TRAVERSAL",
                "resolved path escapes workspace root allowlist".to_string(),
            ));
        }
    }

    if let Some(parent) = normalized.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            (
                "DESKTOP_IO_FAILED",
                format!("failed creating parent directory: {err}"),
            )
        })?;
    }

    let fname = normalized
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("p2a-export");
    let pid = std::process::id();
    let tmp = normalized.with_file_name(format!(".{fname}.{pid}.p2a-tmp"));
    let bak = normalized.with_file_name(format!(".{fname}.{pid}.p2a-bak"));

    {
        let mut file = fs::File::create(&tmp).map_err(|err| {
            (
                "DESKTOP_IO_FAILED",
                format!("failed staging atomic write: {err}"),
            )
        })?;
        file.write_all(bytes).map_err(|err| {
            let _ = fs::remove_file(&tmp);
            (
                "DESKTOP_IO_FAILED",
                format!("failed writing staged bytes: {err}"),
            )
        })?;
        file.sync_all().map_err(|err| {
            let _ = fs::remove_file(&tmp);
            (
                "DESKTOP_IO_FAILED",
                format!("failed fsyncing staged write: {err}"),
            )
        })?;
    }

    let had_existing = normalized.exists();
    if had_existing {
        let _ = fs::remove_file(&bak);
        if let Err(err) = fs::rename(&normalized, &bak) {
            let _ = fs::remove_file(&tmp);
            return Err((
                "DESKTOP_IO_FAILED",
                format!("failed backing up target before atomic swap: {err}"),
            ));
        }
    }
    if let Err(err) = fs::rename(&tmp, &normalized) {
        if had_existing {
            let _ = fs::rename(&bak, &normalized);
        }
        let _ = fs::remove_file(&tmp);
        return Err((
            "DESKTOP_IO_FAILED",
            format!("failed finalizing atomic rename: {err}"),
        ));
    }
    if had_existing {
        let _ = fs::remove_file(&bak);
    }
    Ok(normalized)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
