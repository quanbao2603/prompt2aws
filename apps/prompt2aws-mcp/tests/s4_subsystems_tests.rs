//! Focused integration tests for the 4 Wave `S4-2` MCP protocol subsystems (`McpProgressTracker`,
//! `McpSubscriptionHub`, `McpPolicyGuard`, `HttpSessionStore`) and thin `McpSharedState` coordinator.

use std::collections::BTreeSet;
use std::sync::Arc;

use p2a_application::WorkspacePolicySpec;
use p2a_infrastructure::AppContainer;
use p2a_ports::AtomicCancelFlag;
use prompt2aws_mcp::{
    shared_policy_tool_catalog, ExportWriteFn, HttpSessionStore, McpHttpBridge, McpHttpConfig,
    McpHttpRequest, McpHttpResponse, McpSession, McpSessionConfig, McpSubscriptionHub,
    SessionLifecycleState, ToolProfile, ToolToolset, MCP_MODERN_PROTOCOL_VERSION,
};
use serde_json::{json, Value};

fn setup_session(
    label: &str,
    cfg: McpSessionConfig,
) -> (
    Arc<p2a_application::AppServices>,
    ExportWriteFn,
    McpSession,
    std::path::PathBuf,
) {
    let dir = std::env::temp_dir().join(format!("p2a_s4_sub_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let session = McpSession::with_config(services.clone(), writer.clone(), None, cfg)
        .with_workspace_root(dir.clone());
    (services, writer, session, dir)
}

#[test]
fn shared_state_exposes_isolated_cohesive_subsystems() {
    let (_services, _writer, session, dir) =
        setup_session("accessors", McpSessionConfig::default());
    let shared = session.shared_state();

    assert_eq!(shared.progress().active_request_count(), 0);
    assert_eq!(shared.subscriptions().active_subscriber_count(), 0);
    assert_eq!(
        shared.policy().lifecycle_state(),
        SessionLifecycleState::Uninitialized
    );
    assert_eq!(shared.sessions().active_legacy_session_count(), 0);
    assert!(shared
        .policy()
        .effective_policy()
        .effective_tools
        .contains("p2a_list_documents"));
    assert!(Arc::ptr_eq(
        &session.subscriptions(),
        shared.subscriptions()
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn policy_guard_applies_read_only_and_workspace_policy_fail_closed(
) -> Result<(), Box<dyn std::error::Error>> {
    let cfg = McpSessionConfig {
        tool_profile: ToolProfile::Minimal,
        enabled_toolsets: [ToolToolset::Core].into_iter().collect::<BTreeSet<_>>(),
        ..McpSessionConfig::default()
    };

    let (_services, _writer, mut session, dir) = setup_session("policy_guard", cfg);
    let policy_guard = Arc::clone(session.shared_state().policy());
    assert!(!policy_guard.effective_policy().read_only);

    session.set_read_only(true);
    let eff = policy_guard.effective_policy();
    assert!(eff.read_only);
    assert!(!eff.allow_mutations);
    assert!(!eff.is_tool_callable("p2a_propose_topology_patch"));

    let ws_policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\nmcp:\n  enforce_read_only: true\n  denied_tools:\n    - p2a_get_topology\n",
        Some(shared_policy_tool_catalog()),
    )?;
    session = session.with_workspace_policy(Some(&ws_policy))?;

    let updated = session.shared_state().policy().effective_policy();
    assert!(!updated.is_tool_visible("p2a_get_topology"));
    assert!(updated.is_tool_visible("p2a_list_documents"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn subscription_hub_and_http_session_store_bounds_initialize_cleanly() {
    let hub = McpSubscriptionHub::new();
    assert_eq!(hub.active_subscriber_count(), 0);

    // HttpSessionStore clamps request concurrency to 1..=32 cleanly.
    let store = HttpSessionStore::new(0);
    assert_eq!(store.active_legacy_session_count(), 0);
}

#[tokio::test]
async fn http_bridge_uses_http_session_store_for_legacy_session_lifecycle(
) -> Result<(), Box<dyn std::error::Error>> {
    let (services, writer, _session, dir) =
        setup_session("http_store", McpSessionConfig::default());
    let mut http_cfg = McpHttpConfig::new(&dir);
    http_cfg.max_concurrent_requests = 4;
    http_cfg.enable_mcp_http_legacy = true;

    let bridge = McpHttpBridge::new(services, writer, http_cfg)?;
    assert_eq!(bridge.sessions().active_legacy_session_count(), 0);

    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "s4-test-client", "version": "1.0" }
        }
    })
    .to_string()
    .into_bytes();

    let resp = bridge
        .handle_post(
            McpHttpRequest {
                body: init_body,
                content_type: Some("application/json".to_string()),
                accept: Some("application/json, text/event-stream".to_string()),
                mcp_protocol_version: Some("2025-03-26".to_string()),
                ..McpHttpRequest::default()
            },
            Arc::new(AtomicCancelFlag::default()),
        )
        .await
        .map_err(|e| format!("legacy init failed: {e:?}"))?;

    let (body_json, sid) = match resp {
        McpHttpResponse::LegacySessionJson { value, session_id } => (value, session_id),
        other => return Err(format!("expected LegacySessionJson, got {other:?}").into()),
    };
    assert_eq!(body_json["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(bridge.sessions().active_legacy_session_count(), 1);

    // Modern stateless request does not create a legacy session.
    let modern_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    })
    .to_string()
    .into_bytes();
    let modern_resp = bridge
        .handle_post(
            McpHttpRequest {
                body: modern_body,
                content_type: Some("application/json".to_string()),
                accept: Some("application/json, text/event-stream".to_string()),
                mcp_protocol_version: Some(MCP_MODERN_PROTOCOL_VERSION.to_string()),
                mcp_method: Some("tools/list".to_string()),
                ..McpHttpRequest::default()
            },
            Arc::new(AtomicCancelFlag::default()),
        )
        .await
        .map_err(|e| format!("modern handle_post failed: {e:?}"))?;
    assert!(matches!(
        modern_resp,
        McpHttpResponse::Json(Value::Object(_))
    ));
    assert_eq!(bridge.sessions().active_legacy_session_count(), 1);

    // Explicit legacy DELETE drops the legacy session via HttpSessionStore.
    bridge
        .handle_legacy_delete(Some(&sid))
        .map_err(|e| format!("legacy delete failed: {e:?}"))?;
    assert_eq!(bridge.sessions().active_legacy_session_count(), 0);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
