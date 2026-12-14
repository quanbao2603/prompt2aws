//! MCP `resources/list`, `resources/templates/list`, and strictly zero-mutation `resources/read` (`MCP-6`).

use std::collections::BTreeSet;

use p2a_application::SampleDocumentService;
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::mcp_apps;
use crate::protocol::resources_policy::{
    disabled_resource_err, is_resource_policy_visible, parse_query_map, policy_denied_resource_err,
    read_policy_resource, read_topology_patch_schema_resource, resource_mapped_tool,
    RESOURCE_TEMPLATES, RESOURCE_URI_POLICY, RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    toolsets_filter_key, EstimatePricingArgs, GetHistoryStatusArgs, GetProposalArgs,
    GetTopologyArgs, ListModelProfilesArgs, ListPagesArgs, ListVersionsArgs, ToolToolset,
    ValidateArchitectureArgs,
};

pub(crate) enum ResourceReadOutcome {
    Json(Value),
    PrebuiltBinary(Value),
}

impl McpExecutionContext {
    fn enabled_toolsets(&self) -> (p2a_application::EffectiveMcpPolicy, BTreeSet<ToolToolset>) {
        let policy = self.effective_policy();
        let enabled = ToolToolset::all()
            .into_iter()
            .filter(|ts| policy.allowed_toolsets.contains(ts.as_str()))
            .collect();
        (policy, enabled)
    }

    pub(crate) fn handle_resources_list(&self, params: &Value) -> Result<Value, (i32, String)> {
        self.shared.refresh_workspace_policy();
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
        let (policy, enabled) = self.enabled_toolsets();
        let apps_active = self.mcp_apps_active_for_params(params);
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

        let mut docs = self
            .shared
            .services
            .workspace()
            .list_documents()
            .map_err(|e| (-32000, e.to_string()))?;
        docs.sort_by(|a, b| a.id.cmp(&b.id));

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
            && is_resource_policy_visible(&policy, RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA)
        {
            resources.push(json!({
                "uri": RESOURCE_URI_TOPOLOGY_PATCH_SCHEMA,
                "name": "TopologyPatch JSON Schema & Examples",
                "mimeType": "application/json"
            }));
        }
        if (enabled.contains(&ToolToolset::Core) || enabled.contains(&ToolToolset::Workbench))
            && is_resource_policy_visible(&policy, "p2a://samples")
        {
            resources.push(json!({
                "uri": "p2a://samples",
                "name": "Built-in AWS Sample Templates",
                "mimeType": "application/json"
            }));
        }
        if enabled.contains(&ToolToolset::Ai) && is_resource_policy_visible(&policy, "p2a://models")
        {
            resources.push(json!({
                "uri": "p2a://models",
                "name": "Configured AI Model Profiles & BYOK Readiness",
                "mimeType": "application/json"
            }));
        }
        const MAX_ACTIVE_SUMMARY_DOCS: usize = 5;
        if enabled.contains(&ToolToolset::Core) {
            for d in docs.iter().take(MAX_ACTIVE_SUMMARY_DOCS) {
                let doc_uri = format!("p2a://documents/{}/topology", d.id);
                if is_resource_policy_visible(&policy, &doc_uri) {
                    resources.push(json!({
                        "uri": doc_uri,
                        "name": format!("{} (topology summary)", d.title),
                        "mimeType": "application/json"
                    }));
                }
            }
        }
        if apps_active {
            resources.extend(mcp_apps::ui_resource_descriptors());
        }

        let (page, next_cursor) =
            paginate_slice(&resources, offset, limit, "resources/list", &filter_hash);
        let mut obj = serde_json::Map::new();
        obj.insert("resources".to_string(), Value::Array(page));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        Ok(Value::Object(obj))
    }

    pub(crate) fn handle_resources_templates_list(
        &self,
        params: &Value,
    ) -> Result<Value, (i32, String)> {
        self.shared.refresh_workspace_policy();
        let (policy, enabled) = self.enabled_toolsets();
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
        if self.mcp_apps_active_for_params(params) {
            templates.extend(mcp_apps::ui_resource_template_descriptors());
        }
        Ok(json!({ "resourceTemplates": templates }))
    }

    pub(crate) fn handle_resources_read(
        &self,
        params: &Value,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<ResourceReadOutcome, (i32, String)> {
        self.handle_resources_read_inner(params, req_id, cancel, false)
    }

    pub(crate) fn handle_resources_read_with_preview_permit(
        &self,
        params: &Value,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<ResourceReadOutcome, (i32, String)> {
        self.handle_resources_read_inner(params, req_id, cancel, true)
    }

    fn handle_resources_read_inner(
        &self,
        params: &Value,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
        preacquired_preview_permit: bool,
    ) -> Result<ResourceReadOutcome, (i32, String)> {
        self.shared.refresh_workspace_policy();
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
        let (policy, enabled) = self.enabled_toolsets();
        let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));

        let payload = match base_uri {
            RESOURCE_URI_POLICY => read_policy_resource(self),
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
                let snap = self.shared.services.catalog.snapshot();
                let c = snap.catalog();
                json!({
                    "asset_mode": snap.asset_mode().as_str(),
                    "content_hash": c.content_hash,
                    "counts": c.counts,
                    "curated_services": snap.rules().services.len()
                })
            }
            "p2a://samples" => {
                if !(enabled.contains(&ToolToolset::Core)
                    || enabled.contains(&ToolToolset::Workbench))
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
                self.tool_list_model_profiles(ListModelProfilesArgs {})
                    .map_err(|e| e.into_rpc_pair())?
            }
            _ if base_uri.starts_with("p2a://documents/") => {
                return self.read_document_resource(
                    base_uri,
                    uri,
                    query_str,
                    &policy,
                    &enabled,
                    req_id,
                    cancel,
                    preacquired_preview_permit,
                );
            }
            _ if base_uri.starts_with("p2a://proposals/") => {
                if !enabled.contains(&ToolToolset::Lifecycle) {
                    return Err(disabled_resource_err(uri));
                }
                if !is_resource_policy_visible(&policy, base_uri) {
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
                let section = match q.get("section") {
                    Some(s) => Some(serde_json::from_value(Value::String(s.clone())).map_err(
                        |e| (-32602, format!("invalid 'section' query parameter: {e}")),
                    )?),
                    None => None,
                };
                self.tool_get_proposal(GetProposalArgs {
                    proposal_id: pid.to_string(),
                    document_id: q.get("document_id").cloned(),
                    page_id: q.get("page_id").cloned(),
                    section,
                    cursor: q.get("cursor").cloned(),
                    limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                })
                .map_err(|e| e.into_rpc_pair())?
            }
            _ if mcp_apps::is_ui_resource_uri(base_uri) => {
                let v = mcp_apps::read_ui_resource(uri, self.mcp_apps_active_for_params(params))?;
                return Ok(ResourceReadOutcome::Json(v));
            }
            _ => return Err((-32004, format!("unknown resource URI '{uri}'"))),
        };

        Ok(ResourceReadOutcome::Json(json!({
            "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn read_document_resource(
        &self,
        base_uri: &str,
        full_uri: &str,
        query_str: &str,
        policy: &p2a_application::EffectiveMcpPolicy,
        enabled: &BTreeSet<ToolToolset>,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
        preacquired_preview_permit: bool,
    ) -> Result<ResourceReadOutcome, (i32, String)> {
        let rest = base_uri
            .strip_prefix("p2a://documents/")
            .unwrap_or_default();
        let Some((raw_id, suffix)) = rest.rsplit_once('/') else {
            return Err((-32004, format!("unknown document resource '{base_uri}'")));
        };
        let req_ts = match suffix {
            "topology" | "validation" | "pages" | "versions" | "history" | "preview.png" => {
                ToolToolset::Core
            }
            "review" => ToolToolset::Eca,
            "pricing" => ToolToolset::Workbench,
            _ => return Err((-32004, format!("unknown document resource '{base_uri}'"))),
        };
        if !enabled.contains(&req_ts) {
            return Err(disabled_resource_err(base_uri));
        }
        if !is_resource_policy_visible(policy, base_uri) {
            return Err(policy_denied_resource_err(
                full_uri,
                resource_mapped_tool(base_uri),
            ));
        }
        let doc_id = validate_resource_id(raw_id)?;
        let q = parse_query_map(query_str);
        if suffix == "preview.png" {
            let binary_val = if preacquired_preview_permit {
                self.render_preview_png_resource_with_permit(doc_id, full_uri, &q, req_id, cancel)?
            } else {
                self.render_preview_png_resource(doc_id, full_uri, &q, req_id, cancel)?
            };
            return Ok(ResourceReadOutcome::PrebuiltBinary(binary_val));
        }

        let payload = match suffix {
            "topology" => {
                let section = match q.get("section") {
                    Some(s) => Some(serde_json::from_value(Value::String(s.clone())).map_err(
                        |e| (-32602, format!("invalid 'section' query parameter: {e}")),
                    )?),
                    None => None,
                };
                self.tool_get_topology(GetTopologyArgs {
                    document_id: doc_id.to_string(),
                    page_id: q.get("page_id").cloned(),
                    section,
                    cursor: q.get("cursor").cloned(),
                    limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                })
            }
            "validation" => self.tool_validate_architecture(ValidateArchitectureArgs {
                document_id: doc_id.to_string(),
                strict_aws: q.get("strict_aws").is_some_and(|v| v == "true"),
            }),
            "pages" => self.tool_list_pages(ListPagesArgs {
                document_id: doc_id.to_string(),
            }),
            "review" => {
                let doc = self
                    .open_document_or_not_found(doc_id)
                    .map_err(|e| e.into_rpc_pair())?;
                let bundle = self
                    .shared
                    .services
                    .governance
                    .review_document_with_budget_policy(
                        &doc,
                        policy.governance_monthly_budget_usd,
                        None,
                        Vec::new(),
                        unix_now_secs(),
                        false,
                        false,
                    )
                    .map_err(|e| ToolExecError::from_app_err(e).into_rpc_pair())?;
                Ok(json!({
                    "document_id": doc.meta.id,
                    "document_revision": doc.document_revision,
                    "bundle": bundle
                }))
            }
            "pricing" => self.tool_estimate_pricing(EstimatePricingArgs {
                document_id: Some(doc_id.to_string()),
                proposal_id: None,
                region: q.get("region").cloned(),
                page_id: q.get("page_id").cloned(),
                what_if_overrides: Vec::new(),
                monthly_budget_usd: None,
            }),
            "versions" => self.tool_list_versions(ListVersionsArgs {
                document_id: doc_id.to_string(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                offset: None,
                cursor: q.get("cursor").cloned(),
            }),
            "history" => self.tool_get_history_status(GetHistoryStatusArgs {
                document_id: doc_id.to_string(),
            }),
            _ => return Err((-32004, format!("unknown document resource '{base_uri}'"))),
        }
        .map_err(|e| e.into_rpc_pair())?;

        Ok(ResourceReadOutcome::Json(json!({
            "contents": [{ "uri": full_uri, "mimeType": "application/json", "text": payload.to_string() }]
        })))
    }
}

pub(crate) use crate::protocol::resources_policy::{
    resource_required_toolset, validate_resource_id,
};
