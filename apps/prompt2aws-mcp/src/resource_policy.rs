//! Declarative OCP MCP resource registry, static URI specs, and policy visibility helpers (`M-P1-1`, `M-P1-3`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_application::{EffectiveMcpPolicy, MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED};
use p2a_schema::patch::TopologyPatch;
use schemars::schema_for;
use serde_json::{json, Value};

use crate::mcp_apps;
use crate::tools::{strip_schema_boilerplate, ToolToolset, TopologySectionArg};

pub(crate) const RESOURCE_URI_POLICY: &str = "p2a://policy";
pub(crate) const RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA: &str = "p2a://schemas/topology-patch";
pub(crate) const DOCUMENT_RESOURCE_PREFIX: &str = "p2a://documents/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentResourceReadKind {
    Topology,
    Validation,
    Pages,
    Review,
    Pricing,
    Versions,
    History,
    PreviewPng,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DocumentResourceSpec {
    pub suffix: &'static str,
    pub template_uri: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub mime_type: &'static str,
    pub toolset: ToolToolset,
    pub mapped_tool: &'static str,
    pub read_kind: DocumentResourceReadKind,
}

pub(crate) const DOCUMENT_RESOURCE_SPECS: &[DocumentResourceSpec] = &[
    DocumentResourceSpec {
        suffix: "topology",
        template_uri: "p2a://documents/{id}/topology",
        name: "Document Semantic Topology",
        description: "Coordinate-free topology and optional ?page_id=...&section=summary|containers|nodes|edges|annotations&cursor=...",
        mime_type: "application/json",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_get_topology",
        read_kind: DocumentResourceReadKind::Topology,
    },
    DocumentResourceSpec {
        suffix: "validation",
        template_uri: "p2a://documents/{id}/validation",
        name: "Document Validation Report",
        description: "4-layer schema, catalog, AWS scope, and best-practice validation issues",
        mime_type: "application/json",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_validate_architecture",
        read_kind: DocumentResourceReadKind::Validation,
    },
    DocumentResourceSpec {
        suffix: "pages",
        template_uri: "p2a://documents/{id}/pages",
        name: "Document Pages Metadata",
        description: "Page IDs, names, directions, profiles, and element counts",
        mime_type: "application/json",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_list_pages",
        read_kind: DocumentResourceReadKind::Pages,
    },
    DocumentResourceSpec {
        suffix: "review",
        template_uri: "p2a://documents/{id}/review",
        name: "Document Well-Architected Review",
        description: "Read-only 6-pillar AWS Well-Architected and guardrail report (zero audit/DB writes)",
        mime_type: "application/json",
        toolset: ToolToolset::Eca,
        mapped_tool: "p2a_review_architecture",
        read_kind: DocumentResourceReadKind::Review,
    },
    DocumentResourceSpec {
        suffix: "pricing",
        template_uri: "p2a://documents/{id}/pricing",
        name: "Document Offline Cost Estimate",
        description: "Deterministic offline monthly USD cost estimate",
        mime_type: "application/json",
        toolset: ToolToolset::Workbench,
        mapped_tool: "p2a_estimate_pricing",
        read_kind: DocumentResourceReadKind::Pricing,
    },
    DocumentResourceSpec {
        suffix: "versions",
        template_uri: "p2a://documents/{id}/versions",
        name: "Document Version History",
        description: "Immutable version snapshots for a document",
        mime_type: "application/json",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_list_versions",
        read_kind: DocumentResourceReadKind::Versions,
    },
    DocumentResourceSpec {
        suffix: "history",
        template_uri: "p2a://documents/{id}/history",
        name: "Document Undo/Redo History Status",
        description: "Read-only logical undo/redo cursor status and target version IDs",
        mime_type: "application/json",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_get_history_status",
        read_kind: DocumentResourceReadKind::History,
    },
    DocumentResourceSpec {
        suffix: "preview.png",
        template_uri: "p2a://documents/{id}/preview.png",
        name: "Document PNG Visual Preview",
        description: "Rendered PNG preview image (?page_id=...&theme=aws_official|minimal_bw|dark&edge_routing=...&scale=0.5..=2.0), auto-scaled to fit <= 512 KiB JSON-RPC frame",
        mime_type: "image/png",
        toolset: ToolToolset::Core,
        mapped_tool: "p2a_render_preview_image",
        read_kind: DocumentResourceReadKind::PreviewPng,
    },
];

pub(crate) const PROPOSAL_RESOURCE_TEMPLATE: (&str, &str, &str, &str, ToolToolset) = (
    "p2a://proposals/{id}",
    "Proposal Summary & Section Inspection",
    "Whitelisted proposal status and optional ?section=...&cursor=... (never exposes approval tokens)",
    "application/json",
    ToolToolset::Lifecycle,
);

pub(crate) fn find_document_resource_spec(suffix: &str) -> Option<&'static DocumentResourceSpec> {
    DOCUMENT_RESOURCE_SPECS.iter().find(|s| s.suffix == suffix)
}

pub(crate) fn split_document_resource_uri(
    base_uri: &str,
) -> Option<(&str, &'static DocumentResourceSpec)> {
    let rest = base_uri.strip_prefix(DOCUMENT_RESOURCE_PREFIX)?;
    let (raw_id, suffix) = rest.rsplit_once('/')?;
    let spec = find_document_resource_spec(suffix)?;
    Some((raw_id, spec))
}

pub(crate) fn resource_templates() -> Vec<(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    ToolToolset,
)> {
    let mut templates: Vec<_> = DOCUMENT_RESOURCE_SPECS
        .iter()
        .map(|spec| {
            (
                spec.template_uri,
                spec.name,
                spec.description,
                spec.mime_type,
                spec.toolset,
            )
        })
        .collect();
    templates.push(PROPOSAL_RESOURCE_TEMPLATE);
    templates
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

pub(crate) fn resource_required_toolset(base_uri: &str) -> Option<ToolToolset> {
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
    if let Some((raw_id, spec)) = split_document_resource_uri(base_uri) {
        if validate_resource_id(raw_id).is_ok() {
            return Some(spec.toolset);
        }
    }
    base_uri
        .strip_prefix("p2a://proposals/")
        .filter(|rest| validate_resource_id(rest).is_ok())
        .map(|_| ToolToolset::Lifecycle)
}

pub(crate) fn disabled_resource_err(uri: &str) -> (i32, String) {
    (
        -32601,
        format!("MCP resource '{uri}' is disabled by active --toolsets / workspace policy"),
    )
}

pub(crate) fn parse_query_map(query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if !k.is_empty() {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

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
        _ if base_uri.starts_with(DOCUMENT_RESOURCE_PREFIX) => {
            let (_, suffix) = base_uri
                .strip_prefix(DOCUMENT_RESOURCE_PREFIX)?
                .rsplit_once('/')?;
            find_document_resource_spec(suffix).map(|spec| spec.mapped_tool)
        }
        _ => None,
    }
}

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

pub(crate) fn read_policy_resource_json(
    policy: &EffectiveMcpPolicy,
    diag_status: &'static str,
    failure_code: Option<&'static str>,
    failed_closed: bool,
    ever_loaded: bool,
) -> Value {
    let has_budget_ceiling = policy.governance_monthly_budget_usd.is_some();
    json!({
        "policy_status": diag_status,
        "failure_code": failure_code,
        "failed_closed": failed_closed,
        "policy_latched": ever_loaded,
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

pub(crate) fn read_topology_patch_schema_resource() -> Value {
    let mut schema = serde_json::to_value(schema_for!(TopologyPatch))
        .unwrap_or_else(|_| json!({ "type": "object" }));
    strip_schema_boilerplate(&mut schema, false);
    json!({
        "schema_uri": RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
        "required_envelope_fields": ["patch_kind","patch_version","target_page_id","base_topology_fingerprint","summary","source","operations"],
        "forbidden_coordinate_fields": ["x", "y", "width", "height", "waypoints", "layout_overrides"],
        "valid_operations": ["add_container","update_container","delete_container","add_node","update_node","delete_node","move_node_parent","add_edge","update_edge","delete_edge","add_annotation","update_annotation","delete_annotation"],
        "schema": schema,
        "examples": [
            { "description": "1-op add_node", "patch": { "patch_kind": "topology", "patch_version": 1, "target_page_id": "page_main", "base_topology_fingerprint": "<from p2a_get_topology>", "summary": "Add SQS queue", "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-1" }, "operations": [{ "op": "add_node", "node": { "id": "orders_queue", "kind": "queue", "label": "Orders Queue", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:application-integration:amazon-simple-queue-service", "kind": "service", "slug": "amazon-simple-queue-service", "category": "application-integration" } } }] } },
            { "description": "1-op add_edge", "patch": { "patch_kind": "topology", "patch_version": 1, "target_page_id": "page_main", "base_topology_fingerprint": "<from p2a_get_topology>", "summary": "Connect API to queue", "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-2" }, "operations": [{ "op": "add_edge", "edge": { "id": "e_api_sqs", "from": "api", "to": "orders_queue", "relation": "event_trigger" } }] } },
            { "description": "1-op update_node", "patch": { "patch_kind": "topology", "patch_version": 1, "target_page_id": "page_main", "base_topology_fingerprint": "<from p2a_get_topology>", "summary": "Update node label", "source": { "actor": { "mcp_agent": "agent" }, "request_id": "req-3" }, "operations": [{ "op": "update_node", "id": "orders_queue", "changes": { "label": "Orders DLQ" } }] } }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_schema::{patch::TopologyPatch, EdgeRelation};

    #[test]
    fn topology_patch_schema_examples_deserialize_as_valid_patches() {
        let resource = read_topology_patch_schema_resource();
        let examples = resource["examples"]
            .as_array()
            .unwrap_or_else(|| unreachable!("topology patch schema should expose examples"));
        assert!(examples.len() >= 3);
        let patches: Vec<TopologyPatch> = examples
            .iter()
            .enumerate()
            .map(|(index, example)| {
                let patch: TopologyPatch = serde_json::from_value(example["patch"].clone())
                    .unwrap_or_else(|_| unreachable!("example {index} must deserialize"));
                assert!(!patch.operations.is_empty());
                patch
            })
            .collect();
        let p2a_schema::patch::TopologyOperation::AddNode { node } = &patches[0].operations[0]
        else {
            unreachable!("first example should add a node");
        };
        assert_eq!(
            node.catalog_ref.as_ref().map(|c| c.slug.as_str()),
            Some("amazon-simple-queue-service")
        );
        let p2a_schema::patch::TopologyOperation::AddEdge { edge } = &patches[1].operations[0]
        else {
            unreachable!("second example should add an edge");
        };
        assert_eq!(edge.relation, Some(EdgeRelation::EventTrigger));
    }
}
