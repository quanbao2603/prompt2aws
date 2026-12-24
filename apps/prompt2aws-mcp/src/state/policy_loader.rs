//! Workspace `.prompt2aws/mcp-policy.yaml` loader, `review_handoff` builder, and waiver/guardrail helpers (`M1-3`, `M3-2`, `S2-4`, `S2-7`).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use p2a_application::{
    compute_workspace_id_hash, intersect_mcp_policy_with_catalog, AppServices, ApplicationError,
    EffectiveMcpPolicy, GovernanceFailOn, LoopbackRuntimeDescriptor, McpPolicyRequest,
    PolicyWaiver, WorkspacePolicySpec, RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::policy_cache::{build_web_canvas_handoff_url, format_web_canvas_handoff_url};
use crate::budget::sanitize_mcp_value;
use crate::rpc_framing::ToolExecError;
use crate::tools::{shared_policy_tool_catalog, ToolProfile, ToolToolset};

/// Optional override hook injected in tests for workspace waiver loading.
pub type TrustedWaiverLoaderFn =
    Arc<dyn Fn(u64, Option<&[String]>) -> Result<Vec<PolicyWaiver>, ToolExecError> + Send + Sync>;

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

/// Reads and strictly validates `.prompt2aws/mcp-policy.yaml` via `WorkspacePolicyFacade`.
pub fn load_workspace_policy(
    services: &AppServices,
) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
    services
        .workspace_policy()
        .load_workspace_policy(Some(shared_policy_tool_catalog()))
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
    intersect_mcp_policy_with_catalog(&req, policy, shared_policy_tool_catalog())
}

/// Fail-closed fallback `EffectiveMcpPolicy` exposing zero tools and disabling mutations.
pub(super) fn fail_closed_empty_policy() -> EffectiveMcpPolicy {
    EffectiveMcpPolicy::fail_closed_empty()
}

/// Enforces `EffectiveMcpPolicy::check_export_path` before rendering and before writing.
pub(super) fn check_effective_export_path(
    policy: &EffectiveMcpPolicy,
    rel_path: &str,
) -> Result<String, ToolExecError> {
    match policy.check_export_path(rel_path) {
        Ok(norm) => Ok(norm),
        Err(ApplicationError::InvalidInput {
            code: code @ ("PATH_POLICY_BLOCKED" | "PATH_TRAVERSAL_BLOCKED"),
            message,
        }) => Err(ToolExecError::policy_denied(code, message).with_recovery(
            "Choose a workspace-relative path matching allowed_export_globs (or read p2a://policy for current path rules).",
            Some("resources/read"),
            Some(json!({
                "policy_uri": "p2a://policy",
                "allowed_export_globs": policy.allowed_export_globs
            })),
        )),
        Err(other) => Err(ToolExecError::from_app_err(other)),
    }
}

/// Builds a non-secret `review_handoff` metadata object for `pending_approval` tool outputs.
pub(super) fn build_review_handoff_value(
    services: &AppServices,
    workspace_root: Option<&Path>,
    descriptor_override: Option<&LoopbackRuntimeDescriptor>,
    document_id: Option<&str>,
    proposal_id: &str,
) -> Value {
    let clean_doc_id = document_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));

    let (descriptor_status, web_canvas_url) = resolve_handoff_url(
        services,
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
    services: &AppServices,
    workspace_root: Option<&Path>,
    descriptor_override: Option<&LoopbackRuntimeDescriptor>,
    doc_id: Option<&str>,
    proposal_id: &str,
) -> (&'static str, Option<String>) {
    let expected_ws_id = workspace_root
        .and_then(|root| std::fs::canonicalize(root).ok())
        .map(|canon| compute_workspace_id_hash(&canon.to_string_lossy()));

    if let Some(desc) = descriptor_override {
        if expected_ws_id
            .as_ref()
            .is_some_and(|expected| desc.workspace_id != *expected)
        {
            return ("workspace_mismatch", None);
        }
        return match build_web_canvas_handoff_url(desc, doc_id, None, Some(proposal_id)) {
            Ok(url) => ("available_unverified", Some(url)),
            Err(_) => ("invalid_or_rejected", None),
        };
    }

    if workspace_root.is_none() {
        return ("not_running_or_missing", None);
    }
    match services.proposal_workflow().handoff().prepare_web_handoff(
        doc_id,
        None,
        Some(proposal_id),
    ) {
        Ok(Some(target)) => {
            if expected_ws_id
                .as_ref()
                .is_some_and(|expected| target.workspace_id != *expected)
            {
                return ("workspace_mismatch", None);
            }
            (
                "available_unverified",
                Some(format_web_canvas_handoff_url(&target)),
            )
        }
        Ok(None) => ("not_running_or_missing", None),
        Err(err) if err.error_code().contains("MISMATCH") => ("workspace_mismatch", None),
        Err(_) => ("invalid_or_rejected", None),
    }
}
