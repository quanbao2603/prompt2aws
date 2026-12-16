//! Sticky fail-closed `.prompt2aws/mcp-policy.yaml` cache & UI state helpers (`M-P1-3`, `S2-7`, `S4-2`).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use p2a_application::{
    AppServices, McpPolicyRequest, StickyPolicySnapshot, StickyPolicyStatus, ToolCatalogView,
};
use serde_json::Value;

use crate::protocol::era::{MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY};
use crate::protocol::mcp_apps;
use crate::protocol::{
    ProtocolEra, SessionControlState, SessionLifecycleState, ToolProfile, ToolToolset,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct PolicyCacheState {
    pub(crate) sticky: StickyPolicySnapshot,
    pub(crate) inline_override: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PolicyDiagnosticsSnapshot {
    pub(crate) policy_status: &'static str,
    pub(crate) failure_code: Option<&'static str>,
    pub(crate) failed_closed: bool,
    pub(crate) ever_loaded_disk_policy: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PolicyRefreshOutcome {
    pub(crate) visibility_changed: bool,
    pub(crate) diagnostics: PolicyDiagnosticsSnapshot,
}

pub(crate) struct StickyPolicyTargets<'a> {
    pub(crate) services: &'a AppServices,
    pub(crate) tool_catalog: &'static ToolCatalogView,
    pub(crate) control: &'a Mutex<SessionControlState>,
    pub(crate) policy_cache: &'a Mutex<PolicyCacheState>,
}

pub(crate) fn build_policy_request(
    read_only: bool,
    tool_profile: ToolProfile,
    enabled_toolsets: &BTreeSet<ToolToolset>,
) -> McpPolicyRequest {
    McpPolicyRequest {
        read_only,
        profile: tool_profile.as_str().to_string(),
        toolsets: enabled_toolsets
            .iter()
            .map(|t| t.as_str().to_string())
            .collect(),
        denied_tools: BTreeSet::new(),
    }
}

pub(crate) fn diagnostics_from_cache(c: &PolicyCacheState) -> PolicyDiagnosticsSnapshot {
    let policy_status = if c.sticky.failed_closed {
        "failed_closed"
    } else if c.inline_override {
        "inline_override"
    } else if c.sticky.status == StickyPolicyStatus::Active || c.sticky.policy_spec.is_some() {
        "active"
    } else {
        "unconfigured"
    };
    PolicyDiagnosticsSnapshot {
        policy_status,
        failure_code: c.sticky.failure_code,
        failed_closed: c.sticky.failed_closed,
        ever_loaded_disk_policy: c.sticky.ever_loaded_policy,
    }
}

pub(crate) fn apply_initial_policy_load(
    targets: StickyPolicyTargets<'_>,
    req: Option<McpPolicyRequest>,
    workspace_root: Option<&Path>,
    loaded_from_disk: bool,
    failed_code: Option<&'static str>,
) {
    if let Some(code) = failed_code {
        if let Ok(mut cache) = targets.policy_cache.lock() {
            cache.sticky.ever_loaded_policy = true;
            cache.sticky.failed_closed = true;
            cache.sticky.failure_code = Some(code);
            cache.sticky.status = StickyPolicyStatus::FailedClosed;
            cache.inline_override = false;
        }
        return;
    }

    if loaded_from_disk && workspace_root.is_some() {
        if let Some(r) = req {
            if let Ok(snap) = targets.services.workspace_policy().refresh_sticky_policy(
                &r,
                Some(targets.tool_catalog),
                None,
            ) {
                if let Ok(mut cache) = targets.policy_cache.lock() {
                    cache.sticky = snap;
                    cache.inline_override = false;
                }
                return;
            }
        }
        if let Ok(mut cache) = targets.policy_cache.lock() {
            cache.sticky.ever_loaded_policy = true;
            cache.sticky.failed_closed = false;
            cache.sticky.failure_code = None;
            cache.sticky.status = StickyPolicyStatus::Active;
            cache.inline_override = false;
        }
        return;
    }

    if targets
        .control
        .lock()
        .is_ok_and(|c| c.workspace_policy.is_some())
    {
        if let Ok(mut cache) = targets.policy_cache.lock() {
            cache.inline_override = true;
            cache.sticky.failed_closed = false;
            cache.sticky.failure_code = None;
        }
    }
}

pub(crate) fn refresh_sticky_cache_state(
    targets: StickyPolicyTargets<'_>,
    req: &McpPolicyRequest,
) -> Option<bool> {
    let prev_sticky = targets.policy_cache.lock().ok()?.sticky.clone();
    let next = targets
        .services
        .workspace_policy()
        .refresh_sticky_policy(req, Some(targets.tool_catalog), Some(&prev_sticky))
        .ok()?;
    if matches!(next.status, StickyPolicyStatus::Unchanged)
        || (next.status == StickyPolicyStatus::Absent
            && !prev_sticky.ever_loaded_policy
            && !prev_sticky.failed_closed)
    {
        return Some(false);
    }

    let visibility_changed = if let Ok(mut ctrl) = targets.control.lock() {
        let vis_changed = ctrl.effective_policy.effective_tools
            != next.effective_policy.effective_tools
            || ctrl.effective_policy.allow_mutations != next.effective_policy.allow_mutations
            || ctrl.effective_policy.read_only != next.effective_policy.read_only;
        ctrl.workspace_policy = next.policy_spec.clone();
        ctrl.effective_policy = next.effective_policy.clone();
        ctrl.read_only = ctrl.effective_policy.read_only;
        vis_changed
    } else {
        false
    };
    if let Ok(mut cache) = targets.policy_cache.lock() {
        cache.sticky = next;
        cache.inline_override = false;
    }
    Some(visibility_changed)
}

pub(crate) fn mcp_apps_active_for_era_state(
    ctrl: &SessionControlState,
    era: ProtocolEra,
    params: &Value,
    legacy_override: Option<bool>,
) -> bool {
    if !ctrl.mcp_apps_enabled {
        return false;
    }
    match era {
        ProtocolEra::Modern20260728 => mcp_apps::client_advertises_mcp_apps_for_era(era, params),
        ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => {
            if let Some(overridden) = legacy_override {
                overridden
            } else {
                ctrl.lifecycle == SessionLifecycleState::Ready && ctrl.client_supports_mcp_apps
            }
        }
    }
}

pub(crate) fn mcp_apps_active_for_params_state(
    ctrl: &SessionControlState,
    params: &Value,
    legacy_override: Option<bool>,
) -> bool {
    let is_modern = params
        .get("_meta")
        .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
        .and_then(Value::as_str)
        == Some(MCP_MODERN_PROTOCOL_VERSION);
    let era = if is_modern {
        ProtocolEra::Modern20260728
    } else if legacy_override.is_some() {
        ProtocolEra::Initialize20250618
    } else {
        ctrl.negotiated_initialize_era
    };
    mcp_apps_active_for_era_state(ctrl, era, params, legacy_override)
}

pub(crate) fn antigravity_ui_active_for_era_state(
    ctrl: &SessionControlState,
    era: ProtocolEra,
    params: &Value,
) -> bool {
    if !ctrl.mcp_apps_enabled {
        return false;
    }
    match era {
        ProtocolEra::Modern20260728 => {
            mcp_apps::client_advertises_antigravity_ui_for_era(era, params)
        }
        ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => {
            ctrl.lifecycle == SessionLifecycleState::Ready && ctrl.client_supports_antigravity_ui
        }
    }
}

pub(crate) fn clone_scratch_control_state(
    ctrl: &SessionControlState,
    client_name: &str,
) -> SessionControlState {
    SessionControlState {
        lifecycle: ctrl.lifecycle,
        negotiated_initialize_era: ProtocolEra::Modern20260728,
        discovery_seen: true,
        startup_read_only: ctrl.startup_read_only,
        read_only: ctrl.read_only,
        enabled_toolsets: ctrl.enabled_toolsets.clone(),
        tool_profile: ctrl.tool_profile,
        client_name: client_name.to_string(),
        min_log_level: ctrl.min_log_level,
        workspace_policy: None,
        effective_policy: ctrl.effective_policy.clone(),
        mcp_apps_enabled: ctrl.mcp_apps_enabled,
        client_supports_mcp_apps: false,
        client_supports_antigravity_ui: false,
    }
}

#[cfg(test)]
mod tests {
    use p2a_application::{EffectiveMcpPolicy, StickyPolicyStatus};
    use serde_json::json;

    use super::{
        build_policy_request, diagnostics_from_cache, mcp_apps_active_for_era_state,
        mcp_apps_active_for_params_state, PolicyCacheState,
    };
    use crate::protocol::logging::McpLogLevel;
    use crate::protocol::{
        ProtocolEra, SessionControlState, SessionLifecycleState, ToolProfile, ToolToolset,
    };

    #[test]
    fn policy_diagnostics_reflect_sticky_failure_and_active_modes() {
        let mut cache = PolicyCacheState::default();
        assert_eq!(diagnostics_from_cache(&cache).policy_status, "unconfigured");

        cache.inline_override = true;
        assert_eq!(
            diagnostics_from_cache(&cache).policy_status,
            "inline_override"
        );

        cache.inline_override = false;
        cache.sticky.status = StickyPolicyStatus::Active;
        assert_eq!(diagnostics_from_cache(&cache).policy_status, "active");

        cache.sticky.failed_closed = true;
        cache.sticky.failure_code = Some("POLICY_TAMPERED");
        let diag = diagnostics_from_cache(&cache);
        assert_eq!(diag.policy_status, "failed_closed");
        assert!(diag.failed_closed);
        assert_eq!(diag.failure_code, Some("POLICY_TAMPERED"));
    }

    #[test]
    fn mcp_apps_ui_activation_respects_era_and_negotiation() {
        let enabled: std::collections::BTreeSet<_> = [ToolToolset::Core].into_iter().collect();
        let req = build_policy_request(true, ToolProfile::Minimal, &enabled);
        assert!(req.read_only);
        assert_eq!(req.profile, "minimal");

        let ctrl = SessionControlState {
            lifecycle: SessionLifecycleState::Ready,
            negotiated_initialize_era: ProtocolEra::Legacy20250326,
            discovery_seen: true,
            startup_read_only: false,
            read_only: false,
            enabled_toolsets: enabled,
            tool_profile: ToolProfile::Minimal,
            client_name: "test".to_string(),
            min_log_level: McpLogLevel::Info,
            workspace_policy: None,
            effective_policy: EffectiveMcpPolicy::fail_closed_empty(),
            mcp_apps_enabled: true,
            client_supports_mcp_apps: false,
            client_supports_antigravity_ui: false,
        };
        assert!(!mcp_apps_active_for_era_state(
            &ctrl,
            ProtocolEra::Legacy20250326,
            &json!({}),
            None,
        ));
        assert!(mcp_apps_active_for_params_state(
            &ctrl,
            &json!({}),
            Some(true),
        ));
    }
}
