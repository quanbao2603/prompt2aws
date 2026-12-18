//! MCP `resources/list`, `resources/templates/list`, and strictly zero-mutation `resources/read` (`MCP-6`).

use std::collections::BTreeSet;

use p2a_application::{EffectiveMcpPolicy, ReviewDocumentRequest, SampleDocumentService};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::handlers::visual_preview::PreviewPngResourceReq;
use crate::handlers::{ai_workbench, analysis, documents, iac_sim, versions, visual_preview};
use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::mcp_apps;
use crate::protocol::resources_policy::{
    build_listed_resources, disabled_resource_err, is_resource_policy_visible, parse_query_map,
    parse_section_query, policy_denied_resource_err, read_policy_resource, read_proposal_resource,
    read_topology_patch_schema_resource, resource_json_contents, resource_mapped_tool,
    RESOURCE_TEMPLATES, RESOURCE_URI_POLICY, RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    toolsets_filter_key, EstimatePricingArgs, GetHistoryStatusArgs, GetTopologyArgs,
    ListModelProfilesArgs, ListPagesArgs, ListVersionsArgs, ToolToolset, ValidateArchitectureArgs,
};

pub(crate) enum ResourceReadOutcome {
    Json(Value),
    PrebuiltBinary(Value),
}

struct DocumentResourceReadRequest<'a> {
    base_uri: &'a str,
    full_uri: &'a str,
    query_str: &'a str,
    policy: &'a EffectiveMcpPolicy,
    enabled: &'a BTreeSet<ToolToolset>,
    req_id: &'a Value,
    preacquired_preview_permit: bool,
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
    ctx.shared.refresh_workspace_policy();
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
        .services()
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
    ctx.shared.refresh_workspace_policy();
    let (policy, enabled) = enabled_toolsets(ctx);
    let mut templates: Vec<Value> = RESOURCE_TEMPLATES
        .iter()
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
    ctx.shared.refresh_workspace_policy();
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
    let (policy, enabled) = enabled_toolsets(ctx);
    let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));

    let payload = match base_uri {
        RESOURCE_URI_POLICY => read_policy_resource(ctx.policy()),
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
            let s = ctx.services().document_queries().catalog_summary();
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
        "p2a://models" => {
            if !enabled.contains(&ToolToolset::Ai) {
                return Err(disabled_resource_err(uri));
            }
            if !is_resource_policy_visible(&policy, base_uri) {
                return Err(policy_denied_resource_err(
                    uri,
                    resource_mapped_tool(base_uri),
                ));
            }
            ai_workbench::list_model_profiles(
                &ctx.services().auth_model(),
                ListModelProfilesArgs {},
            )
            .map_err(ToolExecError::into_rpc_pair)?
        }
        _ if base_uri.starts_with("p2a://documents/") => {
            return read_document_resource(
                ctx,
                DocumentResourceReadRequest {
                    base_uri,
                    full_uri: uri,
                    query_str,
                    policy: &policy,
                    enabled: &enabled,
                    req_id,
                    preacquired_preview_permit,
                },
                cancel,
            );
        }
        _ if base_uri.starts_with("p2a://proposals/") => read_proposal_resource(
            &ctx.services().proposal_workflow(),
            ctx.policy(),
            uri,
            &policy,
            &enabled,
        )?,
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

fn read_document_resource(
    ctx: &McpExecutionContext,
    req: DocumentResourceReadRequest<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<ResourceReadOutcome, (i32, String)> {
    let rest = req
        .base_uri
        .strip_prefix("p2a://documents/")
        .unwrap_or_default();
    let Some((raw_id, suffix)) = rest.rsplit_once('/') else {
        return Err((
            -32004,
            format!("unknown document resource '{}'", req.base_uri),
        ));
    };
    let req_ts = match suffix {
        "topology" | "validation" | "pages" | "versions" | "history" | "preview.png" => {
            ToolToolset::Core
        }
        "review" => ToolToolset::Eca,
        "pricing" => ToolToolset::Workbench,
        _ => {
            return Err((
                -32004,
                format!("unknown document resource '{}'", req.base_uri),
            ))
        }
    };
    if !req.enabled.contains(&req_ts) {
        return Err(disabled_resource_err(req.base_uri));
    }
    if !is_resource_policy_visible(req.policy, req.base_uri) {
        return Err(policy_denied_resource_err(
            req.full_uri,
            resource_mapped_tool(req.base_uri),
        ));
    }
    let doc_id = validate_resource_id(raw_id)?;
    let q = parse_query_map(req.query_str);
    let queries = ctx.services().document_queries();
    if suffix == "preview.png" {
        let render_export = ctx.services().render_export();
        let preview_req = PreviewPngResourceReq {
            doc_id,
            uri: req.full_uri,
            query: &q,
            req_id: req.req_id,
        };
        let binary_val = if req.preacquired_preview_permit {
            visual_preview::render_preview_png_resource_with_permit(
                &queries,
                &render_export,
                preview_req,
                cancel,
            )?
        } else {
            visual_preview::render_preview_png_resource(
                &queries,
                &render_export,
                ctx.progress(),
                preview_req,
                cancel,
            )?
        };
        return Ok(ResourceReadOutcome::PrebuiltBinary(binary_val));
    }

    let payload = match suffix {
        "topology" => documents::get_topology(
            &queries,
            GetTopologyArgs {
                document_id: doc_id.to_string(),
                page_id: q.get("page_id").cloned(),
                section: parse_section_query(&q)?,
                cursor: q.get("cursor").cloned(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
            },
        ),
        "validation" => analysis::validate_architecture(
            &queries,
            ValidateArchitectureArgs {
                document_id: doc_id.to_string(),
                strict_aws: q.get("strict_aws").is_some_and(|v| v == "true"),
            },
        ),
        "pages" => documents::list_pages(
            &queries,
            ListPagesArgs {
                document_id: doc_id.to_string(),
            },
        ),
        "review" => {
            let doc = documents::open_document_or_not_found(&queries, doc_id)
                .map_err(ToolExecError::into_rpc_pair)?;
            let bundle = ctx
                .services()
                .governance_drift()
                .review_document_with_budget_policy(ReviewDocumentRequest {
                    doc: &doc,
                    policy_budget_usd: req.policy.governance_monthly_budget_usd,
                    request_budget_usd: None,
                    waivers: Vec::new(),
                    now_epoch_secs: unix_now_secs(),
                    strict_guardrails: false,
                    include_not_applicable: false,
                })
                .map_err(|e| ToolExecError::from_app_err(e).into_rpc_pair())?;
            Ok(json!({
                "document_id": doc.meta.id,
                "document_revision": doc.document_revision,
                "bundle": bundle
            }))
        }
        "pricing" => iac_sim::estimate_pricing_offline(
            &queries,
            &ctx.services().proposal_workflow(),
            &ctx.services().cloud_pricing(),
            ctx.policy(),
            EstimatePricingArgs {
                document_id: Some(doc_id.to_string()),
                proposal_id: None,
                region: q.get("region").cloned(),
                page_id: q.get("page_id").cloned(),
                what_if_overrides: Vec::new(),
                workload_preset: q.get("workload_preset").cloned(),
                monthly_budget_usd: None,
                online: false,
                profile: None,
                force_refresh: false,
            },
        ),
        "versions" => versions::list_versions(
            &ctx.services().version_history(),
            ListVersionsArgs {
                document_id: doc_id.to_string(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                offset: None,
                cursor: q.get("cursor").cloned(),
            },
        ),
        "history" => versions::get_history_status(
            &queries,
            &ctx.services().version_history(),
            GetHistoryStatusArgs {
                document_id: doc_id.to_string(),
            },
        ),
        _ => {
            return Err((
                -32004,
                format!("unknown document resource '{}'", req.base_uri),
            ))
        }
    }
    .map_err(ToolExecError::into_rpc_pair)?;

    Ok(ResourceReadOutcome::Json(resource_json_contents(
        req.full_uri,
        &payload,
    )))
}

pub(crate) use crate::protocol::resources_policy::{
    resource_required_toolset, validate_resource_id,
};
