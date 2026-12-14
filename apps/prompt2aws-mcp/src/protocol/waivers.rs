//! Bounded, symlink-safe, workspace-contained loader for trusted workspace waivers (`M1-3`).
//!
//! MCP tool arguments NEVER supply raw `PolicyWaiver` objects (preventing `approved_by` forgery).
//! Waivers are loaded strictly from `.prompt2aws/mcp-policy.yaml` -> `governance.default_waivers_file`
//! inside the allowlisted workspace root and validated via `p2a_application::parse_trusted_waivers_str`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::{
    extract_policy_default_waivers_file, parse_trusted_waivers_str, select_waivers_for_document,
    GovernanceFailOn, PolicyWaiver, MAX_WAIVERS_FILE_BYTES, MAX_WORKSPACE_POLICY_BYTES,
    WORKSPACE_POLICY_REL_PATH,
};
use serde_json::Value;

use crate::protocol::budget::normalize_relative_export_path;
use crate::protocol::policy_loader::{
    read_optional_workspace_file_bounded, read_required_workspace_file_bounded,
};
use crate::protocol::rpc_framing::ToolExecError;

/// Injected read-only workspace waiver loader supplied by the composition root (`main.rs`).
pub type TrustedWaiverLoaderFn =
    Arc<dyn Fn(u64, Option<&[String]>) -> Result<Vec<PolicyWaiver>, ToolExecError> + Send + Sync>;

/// Builds a workspace-confined read-only `TrustedWaiverLoaderFn` for `workspace_root`.
pub fn make_workspace_waiver_loader(workspace_root: PathBuf) -> TrustedWaiverLoaderFn {
    Arc::new(move |doc_revision, requested_ids| {
        load_trusted_workspace_waivers(&workspace_root, doc_revision, requested_ids)
    })
}

pub(crate) fn load_trusted_workspace_waivers(
    workspace_root: &Path,
    doc_revision: u64,
    requested_ids: Option<&[String]>,
) -> Result<Vec<PolicyWaiver>, ToolExecError> {
    let policy_text = match read_optional_workspace_file_bounded(
        workspace_root,
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
    )
    .map_err(map_waiver_io_err)?
    {
        Some(raw) => raw,
        None => return handle_unconfigured_waivers(requested_ids),
    };

    let Some(waivers_rel_raw) =
        extract_policy_default_waivers_file(&policy_text).map_err(ToolExecError::from_app_err)?
    else {
        return handle_unconfigured_waivers(requested_ids);
    };

    load_waivers_from_rel_path(
        workspace_root,
        &waivers_rel_raw,
        doc_revision,
        requested_ids,
    )
}

pub(crate) fn load_waivers_from_rel_path(
    workspace_root: &Path,
    waivers_rel_raw: &str,
    doc_revision: u64,
    requested_ids: Option<&[String]>,
) -> Result<Vec<PolicyWaiver>, ToolExecError> {
    let waivers_rel = normalize_relative_export_path(waivers_rel_raw)?;
    let not_found_msg =
        format!("configured governance.default_waivers_file '{waivers_rel}' not found");
    let waivers_text = read_required_workspace_file_bounded(
        workspace_root,
        &waivers_rel,
        MAX_WAIVERS_FILE_BYTES,
        "WAIVERS_FILE_NOT_FOUND",
        &not_found_msg,
    )
    .map_err(map_waiver_io_err)?;
    let parsed = parse_trusted_waivers_str(&waivers_text).map_err(ToolExecError::from_app_err)?;
    select_waivers_for_document(parsed, doc_revision, requested_ids, true)
        .map_err(ToolExecError::from_app_err)
}

pub(crate) fn handle_unconfigured_waivers(
    requested_ids: Option<&[String]>,
) -> Result<Vec<PolicyWaiver>, ToolExecError> {
    if requested_ids.is_some_and(|ids| !ids.is_empty()) {
        return Err(ToolExecError::invalid_input(
            "WAIVERS_NOT_CONFIGURED",
            "waiver_ids requested, but workspace .prompt2aws/mcp-policy.yaml governance.default_waivers_file is not configured",
        ));
    }
    Ok(Vec::new())
}

fn map_waiver_io_err(mut err: ToolExecError) -> ToolExecError {
    match err.code.as_str() {
        "WORKSPACE_FILE_TOO_LARGE" => err.code = "WAIVER_FILE_TOO_LARGE".to_string(),
        "INVALID_FILE_ENCODING" => err.code = "INVALID_WAIVER_ENCODING".to_string(),
        "WORKSPACE_READ_FAILED" => err.code = "WAIVER_READ_FAILED".to_string(),
        _ => {}
    }
    err
}

pub(crate) fn resolve_trusted_waivers_for_ctx(
    ctx: &crate::protocol::McpExecutionContext,
    doc_revision: u64,
    requested_ids: Option<&[String]>,
) -> Result<Vec<PolicyWaiver>, ToolExecError> {
    let loader = ctx
        .shared
        .trusted_waiver_loader
        .lock()
        .map_err(|_| ToolExecError::internal("LOCK_ERROR", "waiver loader lock failed"))?
        .clone();
    if let Some(f) = loader {
        return f(doc_revision, requested_ids);
    }
    ctx.shared.refresh_workspace_policy();
    let diag = ctx.shared.policy_diagnostics();
    if diag.failed_closed {
        return Err(ToolExecError::policy_denied(
            diag.failure_code.unwrap_or("POLICY_FAILED_CLOSED"),
            "workspace policy is currently fail-closed; waivers cannot be loaded",
        ));
    }
    let policy = ctx.effective_policy();
    let ws_opt = ctx
        .shared
        .workspace_root
        .lock()
        .ok()
        .and_then(|g| g.clone());
    match (ws_opt, policy.default_waivers_file.as_deref()) {
        (Some(root), Some(waivers_rel)) => {
            load_waivers_from_rel_path(&root, waivers_rel, doc_revision, requested_ids)
        }
        _ => handle_unconfigured_waivers(requested_ids),
    }
}

pub(crate) fn evaluate_policy_guardrails<T: serde::Serialize>(
    findings: &[T],
    expired_waivers_count: usize,
    fail_on: GovernanceFailOn,
    fail_on_expired_waivers: bool,
) -> bool {
    if fail_on_expired_waivers && expired_waivers_count > 0 {
        return false;
    }
    if fail_on == GovernanceFailOn::None {
        return true;
    }
    let Ok(val) = serde_json::to_value(findings) else {
        return false;
    };
    let Some(arr) = val.as_array() else {
        return false;
    };
    !arr.iter().any(|f| {
        if f.get("status").and_then(Value::as_str) != Some("open") {
            return false;
        }
        let sev = f.get("severity").and_then(Value::as_str).unwrap_or("");
        match fail_on {
            GovernanceFailOn::None => false,
            GovernanceFailOn::Critical => sev == "critical",
            GovernanceFailOn::High => matches!(sev, "critical" | "high"),
            GovernanceFailOn::Medium => matches!(sev, "critical" | "high" | "medium"),
            GovernanceFailOn::Low => matches!(sev, "critical" | "high" | "medium" | "low"),
        }
    })
}
