//! MCP `resources/list`, `resources/templates/list`, and strictly zero-mutation `resources/read` (`MCP-6`).

use std::collections::BTreeSet;

use p2a_application::{EffectiveMcpPolicy, SampleDocumentService};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::handlers::read_handler_resource;
use crate::mcp_apps;
use crate::protocol::logging::refresh_workspace_policy_logged_ctx;
use crate::resource_policy::{
    build_listed_resources, disabled_resource_err, is_resource_policy_visible,
    policy_denied_resource_err, read_topology_patch_schema_resource, resource_json_contents,
    resource_mapped_tool, resource_templates, RESOURCE_URI_POLICY,
    RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
};
use crate::state::McpExecutionContext;
use crate::tools::{toolsets_filter_key, ToolToolset};

pub(crate) enum ResourceReadOutcome {
    Json(Value),
    PrebuiltBinary(Value),
}

fn enabled_toolsets(ctx: &McpExecutionContext) -> (EffectiveMcpPolicy, BTreeSet<ToolToolset>) {
    let policy = ctx.effective_policy();
    let enabled = ToolToolset::all()
        .into_iter()
        .filter(|ts| policy.allowed_toolsets.contains(ts.as_str()))
        .collect();
    (policy, enabled)
}

pub(crate) fn handle_resources_list(
    ctx: &McpExecutionContext,
    params: &Value,
) -> Result<Value, (i32, String)> {
    refresh_workspace_policy_logged_ctx(ctx);
    let limit = match params.get("limit") {
        Some(v) => {
            let raw = v.as_u64().ok_or_else(|| {
                (
                    -32602,
                    "invalid 'limit': expected positive integer".to_string(),
                )
            })?;
            (raw as usize).clamp(1, MAX_LIST_PAGE_SIZE)
        }
        None => DEFAULT_LIST_PAGE_SIZE,
    };
    let (policy, enabled) = enabled_toolsets(ctx);
    let apps_active = ctx.mcp_apps_active_for_params(params);
    let ts_key = toolsets_filter_key(&enabled);
    let denied_key: String = policy
        .denied_tools
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let filter_hash = hash_filter_parts(&[
        "resources/list",
        &ts_key,
        &denied_key,
        if apps_active { "ui1" } else { "ui0" },
        &limit.to_string(),
    ]);
    let offset = match params.get("cursor") {
        Some(v) => {
            let cursor_str = v
                .as_str()
                .ok_or_else(|| (-32602, "invalid 'cursor': expected string".to_string()))?;
            decode_cursor(cursor_str, "resources/list", &filter_hash)?
        }
        None => 0,
    };

    let mut docs = ctx
        .document_queries()
        .list_documents()
        .map_err(|e| (-32000, e.to_string()))?;
    docs.sort_by(|a, b| a.id.cmp(&b.id));
    let doc_pairs: Vec<(&str, &str)> = docs
        .iter()
        .map(|d| (d.id.as_str(), d.title.as_str()))
        .collect();
    let resources = build_listed_resources(&policy, &enabled, apps_active, &doc_pairs);

    let (page, next_cursor) =
        paginate_slice(&resources, offset, limit, "resources/list", &filter_hash);
    let mut obj = serde_json::Map::new();
    obj.insert("resources".to_string(), Value::Array(page));
    insert_next_cursor(&mut obj, next_cursor.as_deref());
    Ok(Value::Object(obj))
}

pub(crate) fn handle_resources_templates_list(
    ctx: &McpExecutionContext,
    params: &Value,
) -> Result<Value, (i32, String)> {
    refresh_workspace_policy_logged_ctx(ctx);
    let (policy, enabled) = enabled_toolsets(ctx);
    let mut templates: Vec<Value> = resource_templates()
        .into_iter()
        .filter(|(uri, _, _, _, req_ts)| {
            enabled.contains(req_ts) && is_resource_policy_visible(&policy, uri)
        })
        .map(|(uri, name, desc, mime, _)| {
            json!({
                "uriTemplate": uri,
                "name": name,
                "description": desc,
                "mimeType": mime
            })
        })
        .collect();
    if ctx.mcp_apps_active_for_params(params) {
        templates.extend(mcp_apps::ui_resource_template_descriptors());
    }
    Ok(json!({ "resourceTemplates": templates }))
}

pub(crate) fn handle_resources_read(
    ctx: &McpExecutionContext,
    params: &Value,
    req_id: &Value,
    cancel: &dyn CancellationCheck,
) -> Result<ResourceReadOutcome, (i32, String)> {
    handle_resources_read_inner(ctx, params, req_id, cancel, false)
}

pub(crate) fn handle_resources_read_with_preview_permit(
    ctx: &McpExecutionContext,
    params: &Value,
    req_id: &Value,
    cancel: &dyn CancellationCheck,
) -> Result<ResourceReadOutcome, (i32, String)> {
    handle_resources_read_inner(ctx, params, req_id, cancel, true)
}

fn handle_resources_read_inner(
    ctx: &McpExecutionContext,
    params: &Value,
    req_id: &Value,
    cancel: &dyn CancellationCheck,
    preacquired_preview_permit: bool,
) -> Result<ResourceReadOutcome, (i32, String)> {
    refresh_workspace_policy_logged_ctx(ctx);
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
    let (policy, enabled) = enabled_toolsets(ctx);
    let (base_uri, _query_str) = uri.split_once('?').unwrap_or((uri, ""));

    let payload = match base_uri {
        RESOURCE_URI_POLICY => ctx.read_policy_resource_json(),
        RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA => {
            if !enabled.contains(&ToolToolset::Core) {
                return Err(disabled_resource_err(uri));
            }
            if !is_resource_policy_visible(&policy, base_uri) {
                return Err(policy_denied_resource_err(
                    uri,
                    resource_mapped_tool(base_uri),
                ));
            }
            read_topology_patch_schema_resource()
        }
        "p2a://catalog/summary" => {
            let s = ctx.document_queries().catalog_summary();
            json!({
                "asset_mode": s.asset_mode,
                "content_hash": s.content_hash,
                "counts": s.counts,
                "curated_services": s.curated_services
            })
        }
        "p2a://samples" => {
            if !(enabled.contains(&ToolToolset::Core) || enabled.contains(&ToolToolset::Workbench))
            {
                return Err(disabled_resource_err(uri));
            }
            if !is_resource_policy_visible(&policy, base_uri) {
                return Err(policy_denied_resource_err(
                    uri,
                    resource_mapped_tool(base_uri),
                ));
            }
            json!({ "samples": SampleDocumentService::list_sample_keys() })
        }
        _ if base_uri.starts_with("p2a://documents/")
            || base_uri.starts_with("p2a://proposals/")
            || base_uri == "p2a://models" =>
        {
            return match read_handler_resource(
                ctx,
                uri,
                &policy,
                &enabled,
                req_id,
                preacquired_preview_permit,
                cancel,
            )? {
                crate::handlers::HandlerResourceOutcome::Json(v) => {
                    Ok(ResourceReadOutcome::Json(v))
                }
                crate::handlers::HandlerResourceOutcome::PrebuiltBinary(v) => {
                    Ok(ResourceReadOutcome::PrebuiltBinary(v))
                }
            };
        }
        _ if mcp_apps::is_ui_resource_uri(base_uri) => {
            let v = mcp_apps::read_ui_resource(uri, ctx.mcp_apps_active_for_params(params))?;
            return Ok(ResourceReadOutcome::Json(v));
        }
        _ => return Err((-32004, format!("unknown resource URI '{uri}'"))),
    };

    Ok(ResourceReadOutcome::Json(resource_json_contents(
        uri, &payload,
    )))
}
