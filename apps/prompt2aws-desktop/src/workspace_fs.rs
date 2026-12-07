//! Confined atomic workspace filesystem writer, export, version restore, and autofix preview IPC.

use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use p2a_ai::{summarize_topology_patch, SemanticHealStatus};
use p2a_application::{
    AiProposalPreview, ApplicationError, ExportArchitectureRequest, ExportArchitectureResult,
    ExportFormat, FindingAutoFixPreview, ProposalProvenance, WorkspaceDocumentService,
};
use p2a_ports::{
    AiProviderCapabilities, ApprovalAction, ApprovalActor, ApprovalDecision, NetworkState,
    NeverCancelled,
};
use p2a_schema::layout::ThemePreset;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde_json::json;

use crate::{
    next_random_nonce, unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION,
};

impl DesktopIpcBridge {
    pub fn cmd_list_versions(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let versions = self.ws().list_versions(document_id)?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "versions": versions }))
        })())
    }

    pub fn cmd_restore_version(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        approved: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            if !approved {
                return Err(DesktopIpcResponse::err(
                    "APP_APPROVAL_REQUIRED",
                    "explicit human approval is required to restore a historical version",
                ));
            }
            let doc = self.open_doc(document_id)?;
            let live_fp = fingerprint_topology(&doc).map_err(|_| {
                DesktopIpcResponse::err(
                    "FINGERPRINT_ERROR",
                    "failed computing topology fingerprint",
                )
            })?;
            let nonce = next_random_nonce()?;
            let now = unix_now();
            let token = WorkspaceDocumentService::issue_signed_action_token(
                version_id,
                ApprovalAction::RestoreVersion,
                ApprovalActor::WebUser,
                document_id,
                expected_revision,
                &live_fp,
                now,
                300,
                nonce,
                self.services.approval_verifier.as_ref(),
            )?;
            let restored = self.ws().restore_version(
                document_id,
                version_id,
                expected_revision,
                &ApprovalActor::WebUser,
                &token,
                self.services.approval_verifier.as_ref(),
                now,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": restored.document,
                "version": restored.version, "target_version_revision": restored.target_version_revision
            }))
        })())
    }

    pub fn cmd_preview_autofix(
        &self,
        document_id: &str,
        finding_id: &str,
        monthly_budget_usd: Option<f64>,
        page_id: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            if let Some(pid) = page_id.map(str::trim).filter(|s| !s.is_empty()) {
                if !doc.pages.iter().any(|p| p.id == pid) {
                    return Err(ApplicationError::PageNotFound {
                        page_id: pid.to_string(),
                    }
                    .into());
                }
            }
            let now = unix_now();
            let snap = self.services.catalog.snapshot();
            let af = self.services.governance.preview_finding_autofix(
                &doc,
                &snap,
                finding_id,
                monthly_budget_usd,
                now,
                &NeverCancelled,
            )?;
            let nonce = next_random_nonce()?;
            let pid = format!("prop_af_{}", &nonce[..16.min(nonce.len())]);
            let ai_preview = build_autofix_ai_proposal(&doc, &af, pid, nonce, now);
            self.cache_and_sign_proposal(ai_preview.clone(), now, None)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "proposal_id": ai_preview.provenance.proposal_id,
                "document_id": ai_preview.provenance.document_id,
                "document_revision": ai_preview.provenance.base_document_revision,
                "status": ai_preview.status,
                "provenance": ai_preview.provenance,
                "diff": ai_preview.diff,
                "validation": ai_preview.validation,
                "preview_layout": ai_preview.layout_preview,
                "requires_approval": true,
                "auto_fix": af.auto_fix,
                "proposed_document": af.proposed_document,
                "guardrail_preview": af.guardrail_preview,
                "after_layout": af.after_layout,
                "edit_gate_fingerprint": af.edit_gate_fingerprint,
                "committed": false
            }))
        })())
    }

    pub fn cmd_export_artifact(
        &self,
        document_id: &str,
        format: ExportFormat,
        page_id: Option<String>,
        theme: Option<String>,
        scale: Option<f32>,
        strict_aws: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let res = self.run_export(
                document_id,
                format,
                page_id,
                theme.as_deref(),
                scale,
                strict_aws,
            )?;
            let content = match res.output.as_str() {
                Ok(text) => json!({ "encoding": "utf-8", "data": text }),
                Err(_) => json!({
                    "encoding": "base64",
                    "data": base64::engine::general_purpose::STANDARD.encode(&res.output.bytes)
                }),
            };
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "format": res.output.format,
                "mime_type": res.output.mime_type, "fidelity": res.output.fidelity,
                "provenance": res.output.provenance, "warnings": res.output.warnings, "content": content
            }))
        })())
    }

    pub fn cmd_export_to_workspace(
        &self,
        document_id: &str,
        format: ExportFormat,
        out_relative_path: &str,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let exported = self.run_export(document_id, format, None, None, None, false)?;
            let path = write_bytes_in_workspace(
                self.workspace_dir(),
                Path::new(out_relative_path),
                &exported.output.bytes,
            )
            .map_err(|(code, msg)| DesktopIpcResponse::err(code, msg))?;
            Ok(json!({
                "output_path": path.to_string_lossy(),
                "byte_len": exported.output.bytes.len(),
                "provenance": exported.output.provenance
            }))
        })())
    }

    fn run_export(
        &self,
        document_id: &str,
        format: ExportFormat,
        page_id: Option<String>,
        theme: Option<&str>,
        scale: Option<f32>,
        strict_aws: bool,
    ) -> Result<ExportArchitectureResult, DesktopIpcResponse> {
        let doc = self.open_doc(document_id)?;
        let theme_preset = match theme.unwrap_or("aws_official") {
            "minimal_bw" => ThemePreset::MinimalBw,
            "dark" => ThemePreset::Dark,
            _ => ThemePreset::AwsOfficial,
        };
        let mut req = ExportArchitectureRequest {
            format,
            page_id,
            theme: theme_preset,
            png_scale: scale.unwrap_or(1.0),
            ..Default::default()
        };
        req.validator_options.strict_aws = strict_aws;
        Ok(self
            .services
            .export_architecture(&doc, &req, &NeverCancelled)?)
    }
}

fn build_autofix_ai_proposal(
    doc: &ArchitectureDocument,
    af: &FindingAutoFixPreview,
    proposal_id: String,
    nonce: String,
    now: u64,
) -> AiProposalPreview {
    let page_id = af.auto_fix.patch.target_page_id.clone();
    let diff = doc
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .map(|page| summarize_topology_patch(page, &af.auto_fix.patch));
    let provenance = ProposalProvenance {
        proposal_id,
        document_id: doc.meta.id.clone(),
        page_id,
        base_document_revision: doc.document_revision,
        base_topology_fingerprint: af.edit_gate_fingerprint.clone(),
        base_full_fingerprint: fingerprint_full(doc).unwrap_or_default(),
        provider_id: "p2a-well-architected".to_string(),
        model_id: af.auto_fix.rule_id.clone(),
        request_id: format!("autofix:{}", af.auto_fix.finding_id),
        capabilities: AiProviderCapabilities {
            provider_id: "p2a-well-architected".to_string(),
            model_id: af.auto_fix.rule_id.clone(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 0,
            max_output_tokens: 0,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        },
        created_at_epoch_secs: now,
        expires_at_epoch_secs: now.saturating_add(900),
        nonce,
        prompt_redactions: 0,
    };
    AiProposalPreview {
        status: SemanticHealStatus::ReadyForApproval,
        provenance,
        rounds_used: 0,
        traces: Vec::new(),
        proposed_document: Some(af.proposed_document.clone()),
        pass1_document: None,
        patch: Some(af.auto_fix.patch.clone()),
        diff,
        conflicts: Vec::new(),
        validation: af.after_layout.validation.clone(),
        layout_preview: af.after_layout.layouts.first().cloned(),
        page_layouts: af.after_layout.layouts.clone(),
        blueprint: None,
        coverage_report: None,
        long_spec_provenance: None,
        normalization_report: None,
        approval_decision: ApprovalDecision::RequiresApproval {
            reason: "Well-Architected auto-fix requires user approval".to_string(),
            summary: af.auto_fix.summary.clone(),
        },
        requires_approval: true,
        last_raw_response_redacted: None,
    }
}

fn trav_err(msg: impl Into<String>) -> (&'static str, String) {
    ("DESKTOP_PATH_TRAVERSAL", msg.into())
}

fn io_err(msg: impl Into<String>) -> (&'static str, String) {
    ("DESKTOP_IO_FAILED", msg.into())
}

fn random_stage_nonce() -> Result<String, (&'static str, String)> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| ("SECURITY_RNG_ERROR", format!("OS CSPRNG failed: {e}")))?;
    Ok(hex::encode(bytes))
}

/// Resolves a workspace-relative path strictly inside `workspace_root` and writes atomically.
pub(crate) fn write_bytes_in_workspace(
    workspace_root: &Path,
    rel: &Path,
    bytes: &[u8],
) -> Result<PathBuf, (&'static str, String)> {
    let raw_str = rel.to_string_lossy();
    if raw_str.is_empty() || raw_str.chars().any(|c| c.is_control()) {
        return Err(trav_err(
            "path must be non-empty and free of control characters",
        ));
    }
    if rel.is_absolute() {
        return Err(trav_err(
            "absolute paths are forbidden; supply a workspace-relative path",
        ));
    }
    fs::create_dir_all(workspace_root).map_err(|e| {
        io_err(format!(
            "failed creating workspace root '{}': {e}",
            workspace_root.display()
        ))
    })?;
    let canonical_root =
        fs::canonicalize(workspace_root).map_err(|e| io_err(format!("canonicalize root: {e}")))?;

    let mut normalized = canonical_root.clone();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                normalized.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&normalized) {
                    if meta.file_type().is_symlink() {
                        return Err(trav_err(format!(
                            "symlink/reparse traversal rejected at '{}'",
                            normalized.display()
                        )));
                    }
                    if let Ok(canon) = fs::canonicalize(&normalized) {
                        if !canon.starts_with(&canonical_root) {
                            return Err(trav_err(
                                "path component escapes workspace root allowlist",
                            ));
                        }
                    }
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(trav_err(format!(
                    "path traversal rejected for '{}'",
                    rel.display()
                )));
            }
        }
    }

    let mut check = normalized.as_path();
    while !check.exists() {
        let Some(parent) = check.parent() else { break };
        check = parent;
    }
    if check.exists() {
        let canon_anc =
            fs::canonicalize(check).map_err(|e| io_err(format!("checking ancestor path: {e}")))?;
        if !canon_anc.starts_with(&canonical_root) {
            return Err(trav_err("resolved path escapes workspace root allowlist"));
        }
    }
    if let Some(parent) = normalized.parent() {
        fs::create_dir_all(parent).map_err(|e| io_err(format!("creating parent dir: {e}")))?;
    }

    let fname = normalized
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("p2a-export");
    let pid = std::process::id();
    let nonce_hex = random_stage_nonce()?;
    let tmp = normalized.with_file_name(format!(".{fname}.{pid}.{nonce_hex}.p2a-tmp"));
    let bak = normalized.with_file_name(format!(".{fname}.{pid}.{nonce_hex}.p2a-bak"));
    {
        let mut file = fs::File::create(&tmp).map_err(|e| io_err(format!("staging write: {e}")))?;
        file.write_all(bytes).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            io_err(format!("writing staged bytes: {e}"))
        })?;
        file.sync_all().map_err(|e| {
            let _ = fs::remove_file(&tmp);
            io_err(format!("fsyncing staged write: {e}"))
        })?;
    }
    let had_existing = normalized.exists();
    if had_existing {
        let _ = fs::remove_file(&bak);
        if let Err(e) = fs::rename(&normalized, &bak) {
            let _ = fs::remove_file(&tmp);
            return Err(io_err(format!("backing up target before swap: {e}")));
        }
    }
    if let Err(e) = fs::rename(&tmp, &normalized) {
        if had_existing {
            let _ = fs::rename(&bak, &normalized);
        }
        let _ = fs::remove_file(&tmp);
        return Err(io_err(format!("finalizing atomic rename: {e}")));
    }
    if had_existing {
        let _ = fs::remove_file(&bak);
    }
    Ok(normalized)
}
