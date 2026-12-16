//! Static diagnostic & schema MCP resources (`p2a://policy`, `p2a://schemas/topology-patch`)
//! plus unified tool-visibility enforcement for `p2a://` resources (`M-P1-1`, `M-P1-3`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_application::{
    EffectiveMcpPolicy, ProposalWorkflowFacade, MONTHLY_BUDGET_ADVISORY_MODE,
    MONTHLY_BUDGET_ENFORCED,
};
use p2a_schema::patch::TopologyPatch;
use schemars::schema_for;
use serde_json::{json, Value};

use crate::handlers::proposals;
use crate::protocol::mcp_apps;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::rpc_framing::ToolExecError;
use crate::tools::types::strip_schema_boilerplate;
use crate::tools::{GetProposalArgs, ToolToolset, TopologySectionArg};

pub const RESOURCE_URI_POLICY: &str = "p2a://policy";
pub const RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA: &str = "p2a://schemas/topology-patch";

pub(crate) const RESOURCE_TEMPLATES: &[(&str, &str, &str, &str, crate::tools::ToolToolset)] = &[
    (
        "p2a://documents/{id}/topology",
        "Document Semantic Topology",
        "Coordinate-free topology and optional ?page_id=...&section=summary|containers|nodes|edges|annotations&cursor=...",
        "application/json",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://documents/{id}/validation",
        "Document Validation Report",
        "4-layer schema, catalog, AWS scope, and best-practice validation issues",
        "application/json",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://documents/{id}/pages",
        "Document Pages Metadata",
        "Page IDs, names, directions, profiles, and element counts",
        "application/json",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://documents/{id}/review",
        "Document Well-Architected Review",
        "Read-only 6-pillar AWS Well-Architected and guardrail report (zero audit/DB writes)",
        "application/json",
        crate::tools::ToolToolset::Eca,
    ),
    (
        "p2a://documents/{id}/pricing",
        "Document Offline Cost Estimate",
        "Deterministic offline monthly USD cost estimate",
        "application/json",
        crate::tools::ToolToolset::Workbench,
    ),
    (
        "p2a://documents/{id}/versions",
        "Document Version History",
        "Immutable version snapshots for a document",
        "application/json",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://documents/{id}/history",
        "Document Undo/Redo History Status",
        "Read-only logical undo/redo cursor status and target version IDs",
        "application/json",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://documents/{id}/preview.png",
        "Document PNG Visual Preview",
        "Rendered PNG preview image (?page_id=...&theme=aws_official|minimal_bw|dark&edge_routing=...&scale=0.5..=2.0), auto-scaled to fit <= 512 KiB JSON-RPC frame",
        "image/png",
        crate::tools::ToolToolset::Core,
    ),
    (
        "p2a://proposals/{id}",
        "Proposal Summary & Section Inspection",
        "Whitelisted proposal status and optional ?section=...&cursor=... (never exposes approval tokens)",
        "application/json",
        crate::tools::ToolToolset::Lifecycle,
    ),
];

pub(crate) fn resource_required_toolset(base_uri: &str) -> Option<crate::tools::ToolToolset> {
    use crate::tools::ToolToolset;
    if matches!(
        base_uri,
        "p2a://catalog/summary"
            | "p2a://samples"
            | RESOURCE_URI_POLICY
            | RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA
    ) {
        return Some(ToolToolset::Core);
    }
    if base_uri == "p2a://models" {
        return Some(ToolToolset::Ai);
    }
    if let Some((_, _, _, _, ts)) = RESOURCE_TEMPLATES.iter().find(|(u, ..)| *u == base_uri) {
        return Some(*ts);
    }
    if let Some(rest) = base_uri.strip_prefix("p2a://documents/") {
        if let Some((raw_id, suffix)) = rest.rsplit_once('/') {
            if validate_resource_id(raw_id).is_ok() {
                return match suffix {
                    "topology" | "validation" | "pages" | "versions" | "history"
                    | "preview.png" => Some(ToolToolset::Core),
                    "review" => Some(ToolToolset::Eca),
                    "pricing" => Some(ToolToolset::Workbench),
                    _ => None,
                };
            }
        }
    }
    base_uri
        .strip_prefix("p2a://proposals/")
        .filter(|rest| validate_resource_id(rest).is_ok())
        .map(|_| ToolToolset::Lifecycle)
}

pub(crate) fn validate_resource_id(raw: &str) -> Result<&str, (i32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err((-32602, format!("invalid resource identifier '{raw}'")));
    }
    Ok(trimmed)
}

pub(crate) fn disabled_resource_err(uri: &str) -> (i32, String) {
    (
        -32601,
        format!("MCP resource '{uri}' is disabled by active --toolsets / workspace policy"),
    )
}

pub(crate) fn parse_query_map(query: &str) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if !k.is_empty() {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

/// Maps a `p2a://` base URI to the governing MCP tool name checked against `EffectiveMcpPolicy`
/// (`denied_tools` and `--profile`), returning `None` for diagnostic/catalog resources readable
/// without a specific tool grant.
pub(crate) fn resource_mapped_tool(base_uri: &str) -> Option<&'static str> {
    match base_uri {
        RESOURCE_URI_POLICY => None,
        RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA => Some("p2a_propose_topology_patch"),
        "p2a://catalog/summary" => None,
        "p2a://samples" => Some("p2a_create_document"),
        "p2a://models" => Some("p2a_list_model_profiles"),
        "p2a://documents" => Some("p2a_list_documents"),
        "p2a://proposals" => Some("p2a_list_proposals"),
        _ if base_uri.starts_with("p2a://proposals/") => Some("p2a_get_proposal"),
        _ if base_uri.starts_with("p2a://documents/") => {
            let (_, suffix) = base_uri
                .strip_prefix("p2a://documents/")?
                .rsplit_once('/')?;
            match suffix {
                "topology" => Some("p2a_get_topology"),
                "validation" => Some("p2a_validate_architecture"),
                "pages" => Some("p2a_list_pages"),
                "review" => Some("p2a_review_architecture"),
                "pricing" => Some("p2a_estimate_pricing"),
                "versions" => Some("p2a_list_versions"),
                "history" => Some("p2a_get_history_status"),
                "preview.png" => Some("p2a_render_preview_image"),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns `true` iff `policy` permits discovering/reading `base_uri` (`M-P1-3`).
pub(crate) fn is_resource_policy_visible(policy: &EffectiveMcpPolicy, base_uri: &str) -> bool {
    match resource_mapped_tool(base_uri) {
        None => true,
        Some(tool_name) => policy.is_tool_visible(tool_name),
    }
}

pub(crate) fn policy_denied_resource_err(uri: &str, mapped_tool: Option<&str>) -> (i32, String) {
    let detail = mapped_tool
        .map(|t| format!(" (mapped tool '{t}' is denied or hidden by active profile/policy)"))
        .unwrap_or_default();
    (
        -32003,
        format!("POLICY_DENIED: MCP resource '{uri}' is blocked by workspace policy{detail}"),
    )
}

/// Renders read-only `p2a://policy` diagnostics (readable even in fail-closed mode; zero OS paths/secrets).
pub(crate) fn read_policy_resource(policy_guard: &McpPolicyGuard) -> Value {
    let policy = policy_guard.effective_policy();
    let diag = policy_guard.policy_diagnostics();
    let has_budget_ceiling = policy.governance_monthly_budget_usd.is_some();
    json!({
        "policy_status": diag.policy_status,
        "failure_code": diag.failure_code,
        "failed_closed": diag.failed_closed,
        "policy_latched": diag.ever_loaded_disk_policy,
        "policy_applied": policy.policy_applied,
        "read_only": policy.read_only,
        "allow_mutations": policy.allow_mutations,
        "allowed_profiles": policy.allowed_profiles,
        "allowed_toolsets": policy.allowed_toolsets,
        "denied_tools": policy.denied_tools,
        "effective_tools_count": policy.effective_tools.len(),
        "allowed_export_globs": policy.allowed_export_globs,
        "governance_fail_on": policy.governance_fail_on.map(|g| g.as_str()),
        "fail_on_expired_waivers": policy.fail_on_expired_waivers,
        "waivers_configured": policy.default_waivers_file.is_some(),
        "configured_monthly_budget_usd": policy.governance_monthly_budget_usd,
        "configured_budget_estimate": has_budget_ceiling,
        "monthly_budget_advisory_mode": MONTHLY_BUDGET_ADVISORY_MODE,
        "monthly_budget_enforced": MONTHLY_BUDGET_ENFORCED
    })
}

/// Renders static `p2a://schemas/topology-patch` JSON Schema + concise 1-op examples (`M-P1-1`).
pub(crate) fn read_topology_patch_schema_resource() -> Value {
    let mut schema = serde_json::to_value(schema_for!(TopologyPatch))
        .unwrap_or_else(|_| json!({ "type": "object" }));
    strip_schema_boilerplate(&mut schema, false);
    json!({
        "schema_uri": RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
        "required_envelope_fields": [
            "patch_kind",
            "patch_version",
            "target_page_id",
            "base_topology_fingerprint",
            "summary",
            "source",
            "operations"
        ],
        "forbidden_coordinate_fields": ["x", "y", "width", "height", "waypoints", "layout_overrides"],
        "valid_operations": [
            "add_container",
            "update_container",
            "delete_container",
            "add_node",
            "update_node",
            "delete_node",
            "move_node_parent",
            "add_edge",
            "update_edge",
            "delete_edge",
            "add_annotation",
            "update_annotation",
            "delete_annotation"
        ],
        "schema": schema,
        "examples": [
            {
                "description": "1-op add_node",
                "patch": {
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": "page_main",
                    "base_topology_fingerprint": "<from p2a_get_topology>",
                    "summary": "Add SQS queue",
                    "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-1" },
                    "operations": [
                        {
                            "op": "add_node",
                            "node": {
                                "id": "orders_queue",
                                "kind": "queue",
                                "label": "Orders Queue",
                                "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "aws-sqs", "kind": "service" }
                            }
                        }
                    ]
                }
            },
            {
                "description": "1-op add_edge",
                "patch": {
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": "page_main",
                    "base_topology_fingerprint": "<from p2a_get_topology>",
                    "summary": "Connect API to queue",
                    "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-2" },
                    "operations": [
                        {
                            "op": "add_edge",
                            "edge": { "id": "e_api_sqs", "from": "api", "to": "orders_queue", "relation": "async_message" }
                        }
                    ]
                }
            },
            {
                "description": "1-op update_node",
                "patch": {
                    "patch_kind": "topology",
                    "patch_version": 1,
                    "target_page_id": "page_main",
                    "base_topology_fingerprint": "<from p2a_get_topology>",
                    "summary": "Update node label",
                    "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-3" },
                    "operations": [
                        {
                            "op": "update_node",
                            "id": "orders_queue",
                            "changes": { "label": "Orders DLQ" }
                        }
                    ]
                }
            }
        ]
    })
}

pub(crate) fn build_listed_resources(
    policy: &EffectiveMcpPolicy,
    enabled: &BTreeSet<ToolToolset>,
    apps_active: bool,
    docs: &[(&str, &str)],
) -> Vec<Value> {
    let mut resources = vec![
        json!({
            "uri": RESOURCE_URI_POLICY,
            "name": "Effective Workspace Policy",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "p2a://catalog/summary",
            "name": "AWS Catalog Summary",
            "mimeType": "application/json"
        }),
    ];
    if enabled.contains(&ToolToolset::Core)
        && is_resource_policy_visible(policy, RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA)
    {
        resources.push(json!({
            "uri": RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
            "name": "TopologyPatch JSON Schema & Examples",
            "mimeType": "application/json"
        }));
    }
    if (enabled.contains(&ToolToolset::Core) || enabled.contains(&ToolToolset::Workbench))
        && is_resource_policy_visible(policy, "p2a://samples")
    {
        resources.push(json!({
            "uri": "p2a://samples",
            "name": "Built-in AWS Sample Templates",
            "mimeType": "application/json"
        }));
    }
    if enabled.contains(&ToolToolset::Ai) && is_resource_policy_visible(policy, "p2a://models") {
        resources.push(json!({
            "uri": "p2a://models",
            "name": "Configured AI Model Profiles & BYOK Readiness",
            "mimeType": "application/json"
        }));
    }
    const MAX_ACTIVE_SUMMARY_DOCS: usize = 5;
    if enabled.contains(&ToolToolset::Core) {
        for (doc_id, title) in docs.iter().take(MAX_ACTIVE_SUMMARY_DOCS) {
            let doc_uri = format!("p2a://documents/{doc_id}/topology");
            if is_resource_policy_visible(policy, &doc_uri) {
                resources.push(json!({
                    "uri": doc_uri,
                    "name": format!("{title} (topology summary)"),
                    "mimeType": "application/json"
                }));
            }
        }
    }
    if apps_active {
        resources.extend(mcp_apps::ui_resource_descriptors());
    }
    resources
}

pub(crate) fn parse_section_query(
    q: &BTreeMap<String, String>,
) -> Result<Option<TopologySectionArg>, (i32, String)> {
    match q.get("section") {
        Some(s) => Ok(Some(
            serde_json::from_value(Value::String(s.clone()))
                .map_err(|e| (-32602, format!("invalid 'section' query parameter: {e}")))?,
        )),
        None => Ok(None),
    }
}

pub(crate) fn resource_json_contents(uri: &str, payload: &Value) -> Value {
    json!({
        "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
    })
}

pub(crate) fn read_proposal_resource(
    proposal_facade: &ProposalWorkflowFacade<'_>,
    policy_guard: &McpPolicyGuard,
    uri: &str,
    policy: &EffectiveMcpPolicy,
    enabled: &BTreeSet<ToolToolset>,
) -> Result<Value, (i32, String)> {
    let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));
    if !enabled.contains(&ToolToolset::Lifecycle) {
        return Err(disabled_resource_err(uri));
    }
    if !is_resource_policy_visible(policy, base_uri) {
        return Err(policy_denied_resource_err(
            uri,
            resource_mapped_tool(base_uri),
        ));
    }
    let rest = base_uri
        .strip_prefix("p2a://proposals/")
        .unwrap_or_default();
    let pid = validate_resource_id(rest)?;
    let q = parse_query_map(query_str);
    let args = GetProposalArgs {
        proposal_id: pid.to_string(),
        document_id: q.get("document_id").cloned(),
        page_id: q.get("page_id").cloned(),
        section: parse_section_query(&q)?,
        cursor: q.get("cursor").cloned(),
        limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
    };
    proposals::get_proposal(proposal_facade, policy_guard, args)
        .map_err(ToolExecError::into_rpc_pair)
}
