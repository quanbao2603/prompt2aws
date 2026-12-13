//! Workspace `.prompt2aws/mcp-policy.yaml` loader, bounded no-symlink reader,
//! and `review_handoff` deep-link builder (`M3-2`).
//!
//! Security invariants:
//! - Rejects symlinks / NTFS reparse points at every path segment from workspace root.
//! - Fails closed on malformed, oversized, duplicate-key, unknown-tool, or traversal policies.
//! - Zero tokens/secrets/raw OS paths in `review_handoff`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use p2a_application::{
    build_web_canvas_handoff_url, compute_workspace_id_hash, intersect_mcp_policy,
    ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor, McpPolicyRequest,
    WorkspacePolicySpec, MAX_RUNTIME_DESCRIPTOR_BYTES, MAX_WORKSPACE_POLICY_BYTES,
    RUNTIME_DESCRIPTOR_LIVENESS_STATUS, RUNTIME_DESCRIPTOR_REL_PATH, WORKSPACE_POLICY_REL_PATH,
};
use p2a_security_core::{Redactor, SecurityError};
use serde_json::{json, Value};

use crate::protocol::budget::{normalize_relative_export_path, sanitize_mcp_value};
use crate::protocol::rpc_framing::ToolExecError;
use crate::tools::{ToolProfile, ToolToolset};

/// Reads and strictly validates `.prompt2aws/mcp-policy.yaml` from `workspace_root`.
/// Returns `Ok(None)` ONLY when the policy file is absent; fails closed on any parse,
/// schema, size, encoding, or symlink/reparse error.
pub fn load_workspace_policy(
    workspace_root: &Path,
) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
    let raw_opt = read_optional_workspace_file_bounded(
        workspace_root,
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
    )
    .map_err(tool_err_to_app_err)?;
    let Some(raw) = raw_opt else {
        return Ok(None);
    };
    WorkspacePolicySpec::parse_yaml(&raw).map(Some)
}

/// Computes the fail-closed `EffectiveMcpPolicy` from startup flags intersected with
/// optional `.prompt2aws/mcp-policy.yaml`.
pub fn compute_effective_mcp_policy(
    read_only: bool,
    tool_profile: ToolProfile,
    enabled_toolsets: &BTreeSet<ToolToolset>,
    policy: Option<&WorkspacePolicySpec>,
) -> Result<EffectiveMcpPolicy, ApplicationError> {
    let req = McpPolicyRequest {
        read_only,
        profile: tool_profile.as_str().to_string(),
        toolsets: enabled_toolsets
            .iter()
            .map(|t| t.as_str().to_string())
            .collect(),
        denied_tools: BTreeSet::new(),
    };
    intersect_mcp_policy(&req, policy)
}

/// Fail-closed fallback `EffectiveMcpPolicy` exposing zero tools and disabling mutations.
pub(crate) fn fail_closed_empty_policy() -> EffectiveMcpPolicy {
    EffectiveMcpPolicy {
        policy_applied: false,
        read_only: true,
        allow_mutations: false,
        allowed_profiles: BTreeSet::new(),
        allowed_toolsets: BTreeSet::new(),
        denied_tools: BTreeSet::new(),
        effective_tools: BTreeSet::new(),
        allowed_export_globs: Some(Vec::new()),
        default_waivers_file: None,
        governance_fail_on: None,
        fail_on_expired_waivers: true,
        monthly_budget_advisory_only: true,
        monthly_budget_enforced: false,
    }
}

/// Recomputes `EffectiveMcpPolicy` from flags and optional workspace policy, failing closed
/// (zero callable/visible tools, `read_only = true`) if any invariant fails.
pub(crate) fn compute_effective_mcp_policy_or_fail_closed(
    read_only: bool,
    tool_profile: ToolProfile,
    enabled_toolsets: &BTreeSet<ToolToolset>,
    policy: Option<&WorkspacePolicySpec>,
) -> EffectiveMcpPolicy {
    compute_effective_mcp_policy(read_only, tool_profile, enabled_toolsets, policy)
        .unwrap_or_else(|_| fail_closed_empty_policy())
}

/// Enforces `EffectiveMcpPolicy::check_export_path` before rendering and before writing.
pub(crate) fn check_effective_export_path(
    policy: &EffectiveMcpPolicy,
    rel_path: &str,
) -> Result<String, ToolExecError> {
    match policy.check_export_path(rel_path) {
        Ok(norm) => Ok(norm),
        Err(ApplicationError::InvalidInput {
            code: code @ ("PATH_POLICY_BLOCKED" | "PATH_TRAVERSAL_BLOCKED"),
            message,
        }) => Err(ToolExecError::policy_denied(code, message)),
        Err(other) => Err(ToolExecError::from_app_err(other)),
    }
}

/// Builds a non-secret `review_handoff` metadata object for `pending_approval` tool outputs.
pub(crate) fn build_review_handoff_value(
    workspace_root: Option<&Path>,
    descriptor_override: Option<&LoopbackRuntimeDescriptor>,
    document_id: Option<&str>,
    proposal_id: &str,
) -> Value {
    let clean_doc_id = document_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));

    let (descriptor_status, web_canvas_url) = resolve_handoff_url(
        workspace_root,
        descriptor_override,
        clean_doc_id,
        proposal_id,
    );

    let cli_argv = build_structured_cli_argv(clean_doc_id, proposal_id);
    let mut val = json!({
        "schema_version": 1,
        "requires_human_approval": true,
        "proposal_id": proposal_id,
        "document_id": clean_doc_id,
        "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
        "descriptor_status": descriptor_status,
        "web_canvas_url": web_canvas_url,
        "cli_argv": cli_argv,
        "instructions": "Review and approve in Local Web Canvas or CLI (`prompt2aws proposals show`). MCP agents cannot self-approve."
    });
    sanitize_mcp_value(&mut val);
    val
}

fn build_structured_cli_argv(doc_id: Option<&str>, proposal_id: &str) -> Vec<String> {
    let clean_prop = proposal_id.trim();
    if clean_prop.is_empty()
        || clean_prop.chars().any(char::is_control)
        || Redactor::new().redact_text(clean_prop).1.redacted_count > 0
    {
        return Vec::new();
    }
    let mut argv = vec![
        "prompt2aws".to_string(),
        "proposals".to_string(),
        "show".to_string(),
        clean_prop.to_string(),
    ];
    if let Some(doc) = doc_id {
        if Redactor::new().redact_text(doc).1.redacted_count == 0 {
            argv.push("--doc".to_string());
            argv.push(doc.to_string());
        }
    }
    argv
}

fn resolve_handoff_url(
    workspace_root: Option<&Path>,
    descriptor_override: Option<&LoopbackRuntimeDescriptor>,
    doc_id: Option<&str>,
    proposal_id: &str,
) -> (&'static str, Option<String>) {
    let expected_ws_id = workspace_root
        .and_then(|root| canonical_workspace_root(root).ok().flatten())
        .map(|canon| compute_workspace_id_hash(&canon.to_string_lossy()));

    if let Some(desc) = descriptor_override {
        if let Some(ref expected) = expected_ws_id {
            if desc.workspace_id != *expected {
                return ("workspace_mismatch", None);
            }
        }
        return match build_web_canvas_handoff_url(desc, doc_id, Some(proposal_id)) {
            Ok(url) => ("available_unverified", Some(url)),
            Err(_) => ("invalid_or_rejected", None),
        };
    }

    let Some(root) = workspace_root else {
        return ("not_running_or_missing", None);
    };
    let raw_opt = match read_optional_workspace_file_bounded(
        root,
        RUNTIME_DESCRIPTOR_REL_PATH,
        MAX_RUNTIME_DESCRIPTOR_BYTES,
    ) {
        Ok(v) => v,
        Err(_) => return ("invalid_or_rejected", None),
    };
    let Some(raw) = raw_opt else {
        return ("not_running_or_missing", None);
    };
    let Ok(desc) = LoopbackRuntimeDescriptor::parse_json(&raw) else {
        return ("invalid_or_rejected", None);
    };
    if let Some(ref expected) = expected_ws_id {
        if desc.workspace_id != *expected {
            return ("workspace_mismatch", None);
        }
    }
    match build_web_canvas_handoff_url(&desc, doc_id, Some(proposal_id)) {
        Ok(url) => ("available_unverified", Some(url)),
        Err(_) => ("invalid_or_rejected", None),
    }
}

pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(crate) fn canonical_workspace_root(
    workspace_root: &Path,
) -> Result<Option<PathBuf>, ToolExecError> {
    let root_meta = match fs::symlink_metadata(workspace_root) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(ToolExecError::internal(
                "WORKSPACE_IO_ERROR",
                format!("failed inspecting workspace root: {err}"),
            ));
        }
    };
    if is_reparse_or_symlink(&root_meta) || !root_meta.is_dir() {
        return Err(ToolExecError::policy_denied(
            "POLICY_PATH_REJECTED",
            "workspace root must be a regular non-symlink directory",
        ));
    }
    fs::canonicalize(workspace_root).map(Some).map_err(|err| {
        ToolExecError::internal(
            "WORKSPACE_IO_ERROR",
            format!("failed canonicalizing workspace root: {err}"),
        )
    })
}

pub(crate) fn resolve_contained_workspace_file(
    workspace_root: &Path,
    rel_path: &str,
) -> Result<Option<PathBuf>, ToolExecError> {
    let normalized_rel = normalize_relative_export_path(rel_path)?;
    let Some(canon_root) = canonical_workspace_root(workspace_root)? else {
        return Ok(None);
    };

    let mut cursor = canon_root.clone();
    for seg in normalized_rel.split('/') {
        cursor.push(seg);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(ToolExecError::policy_denied(
                    "POLICY_PATH_REJECTED",
                    format!("failed checking workspace path '{normalized_rel}': {err}"),
                ));
            }
        };
        if is_reparse_or_symlink(&meta) {
            return Err(ToolExecError::policy_denied(
                "POLICY_PATH_REJECTED",
                format!("symlink/reparse traversal rejected for '{normalized_rel}'"),
            ));
        }
    }

    let final_meta = fs::symlink_metadata(&cursor).map_err(|err| {
        ToolExecError::policy_denied(
            "POLICY_PATH_REJECTED",
            format!("failed inspecting '{normalized_rel}': {err}"),
        )
    })?;
    if is_reparse_or_symlink(&final_meta) || !final_meta.is_file() {
        return Err(ToolExecError::policy_denied(
            "POLICY_PATH_REJECTED",
            format!("'{normalized_rel}' must be a regular non-symlink file"),
        ));
    }
    let canon_target = fs::canonicalize(&cursor).map_err(|err| {
        ToolExecError::policy_denied(
            "POLICY_PATH_REJECTED",
            format!("failed resolving '{normalized_rel}': {err}"),
        )
    })?;
    if !canon_target.starts_with(&canon_root) {
        return Err(ToolExecError::policy_denied(
            "PATH_TRAVERSAL_BLOCKED",
            format!("'{normalized_rel}' escapes workspace root allowlist"),
        ));
    }
    Ok(Some(canon_target))
}

pub(crate) fn read_optional_workspace_file_bounded(
    workspace_root: &Path,
    rel_path: &str,
    max_bytes: usize,
) -> Result<Option<String>, ToolExecError> {
    let Some(canon_file) = resolve_contained_workspace_file(workspace_root, rel_path)? else {
        return Ok(None);
    };
    read_bounded_regular_utf8(&canon_file, rel_path, max_bytes).map(Some)
}

pub(crate) fn read_required_workspace_file_bounded(
    workspace_root: &Path,
    rel_path: &str,
    max_bytes: usize,
    not_found_code: &'static str,
    not_found_msg: &str,
) -> Result<String, ToolExecError> {
    let Some(canon_file) = resolve_contained_workspace_file(workspace_root, rel_path)? else {
        return Err(ToolExecError::not_found(not_found_code, not_found_msg));
    };
    read_bounded_regular_utf8(&canon_file, rel_path, max_bytes)
}

fn read_bounded_regular_utf8(
    canon_path: &Path,
    rel_label: &str,
    max_bytes: usize,
) -> Result<String, ToolExecError> {
    let file = File::open(canon_path).map_err(|err| {
        ToolExecError::internal(
            "WORKSPACE_READ_FAILED",
            format!("failed opening '{rel_label}': {err}"),
        )
    })?;
    let meta = file.metadata().map_err(|err| {
        ToolExecError::internal(
            "WORKSPACE_READ_FAILED",
            format!("failed reading metadata for '{rel_label}': {err}"),
        )
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err(ToolExecError::policy_denied(
            "POLICY_PATH_REJECTED",
            format!("'{rel_label}' handle is not a regular non-symlink file"),
        ));
    }
    if meta.len() > max_bytes as u64 {
        return Err(ToolExecError::invalid_input(
            "WORKSPACE_FILE_TOO_LARGE",
            format!("'{rel_label}' exceeds maximum {max_bytes} bytes"),
        ));
    }
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| {
            ToolExecError::internal(
                "WORKSPACE_READ_FAILED",
                format!("failed reading '{rel_label}': {err}"),
            )
        })?;
    if buf.len() > max_bytes {
        return Err(ToolExecError::invalid_input(
            "WORKSPACE_FILE_TOO_LARGE",
            format!("'{rel_label}' exceeds maximum {max_bytes} bytes"),
        ));
    }
    String::from_utf8(buf).map_err(|_| {
        ToolExecError::invalid_input(
            "INVALID_FILE_ENCODING",
            format!("'{rel_label}' must be valid UTF-8"),
        )
    })
}

fn tool_err_to_app_err(err: ToolExecError) -> ApplicationError {
    match err.code.as_str() {
        "POLICY_PATH_REJECTED" | "PATH_TRAVERSAL_BLOCKED" => ApplicationError::Security(
            SecurityError::new(leak_safe_policy_code(&err.code), err.message),
        ),
        "WORKSPACE_FILE_TOO_LARGE" => ApplicationError::InvalidInput {
            code: "POLICY_FILE_TOO_LARGE",
            message: err.message,
        },
        "INVALID_FILE_ENCODING" => ApplicationError::InvalidInput {
            code: "INVALID_POLICY_FORMAT",
            message: err.message,
        },
        _ => ApplicationError::InvalidInput {
            code: "WORKSPACE_POLICY_LOAD_FAILED",
            message: err.message,
        },
    }
}

fn leak_safe_policy_code(code: &str) -> &'static str {
    match code {
        "PATH_TRAVERSAL_BLOCKED" => "PATH_TRAVERSAL_BLOCKED",
        _ => "POLICY_PATH_REJECTED",
    }
}
