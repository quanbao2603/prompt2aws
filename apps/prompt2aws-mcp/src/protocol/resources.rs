//! MCP `resources/list`, `resources/templates/list`, and strictly zero-mutation `resources/read` (`MCP-6`).

use p2a_application::SampleDocumentService;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    EstimatePricingArgs, GetProposalArgs, GetTopologyArgs, ListModelProfilesArgs, ListPagesArgs,
    ListVersionsArgs, ValidateArchitectureArgs,
};

const RESOURCE_TEMPLATES: &[(&str, &str, &str)] = &[
    (
        "p2a://documents/{id}/topology",
        "Document Semantic Topology",
        "Coordinate-free topology and optional ?page_id=...&section=summary|containers|nodes|edges&cursor=...",
    ),
    (
        "p2a://documents/{id}/validation",
        "Document Validation Report",
        "4-layer schema, catalog, AWS scope, and best-practice validation issues",
    ),
    (
        "p2a://documents/{id}/pages",
        "Document Pages Metadata",
        "Page IDs, names, directions, profiles, and element counts",
    ),
    (
        "p2a://documents/{id}/review",
        "Document Well-Architected Review",
        "Read-only 6-pillar AWS Well-Architected and guardrail report (zero audit/DB writes)",
    ),
    (
        "p2a://documents/{id}/pricing",
        "Document Offline Cost Estimate",
        "Deterministic offline monthly USD cost estimate",
    ),
    (
        "p2a://documents/{id}/versions",
        "Document Version History",
        "Immutable version snapshots for a document",
    ),
    (
        "p2a://proposals/{id}",
        "Proposal Summary & Section Inspection",
        "Whitelisted proposal status and optional ?section=...&cursor=... (never exposes approval tokens)",
    ),
];

impl McpExecutionContext {
    pub(crate) fn handle_resources_list(&self, params: &Value) -> Result<Value, (i32, String)> {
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
        let filter_hash = hash_filter_parts(&["resources/list", &limit.to_string()]);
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
                "uri": "p2a://catalog/summary",
                "name": "AWS Catalog Summary",
                "mimeType": "application/json"
            }),
            json!({
                "uri": "p2a://samples",
                "name": "Built-in AWS Sample Templates",
                "mimeType": "application/json"
            }),
            json!({
                "uri": "p2a://models",
                "name": "Configured AI Model Profiles & BYOK Readiness",
                "mimeType": "application/json"
            }),
        ];
        for d in docs {
            for suffix in [
                "topology",
                "validation",
                "pages",
                "review",
                "pricing",
                "versions",
            ] {
                resources.push(json!({
                    "uri": format!("p2a://documents/{}/{suffix}", d.id),
                    "name": format!("{} ({suffix})", d.title),
                    "mimeType": "application/json"
                }));
            }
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
        _params: &Value,
    ) -> Result<Value, (i32, String)> {
        let templates: Vec<Value> = RESOURCE_TEMPLATES
            .iter()
            .map(|(uri, name, desc)| {
                json!({
                    "uriTemplate": uri,
                    "name": name,
                    "description": desc,
                    "mimeType": "application/json"
                })
            })
            .collect();
        Ok(json!({ "resourceTemplates": templates }))
    }

    pub(crate) fn handle_resources_read(&self, params: &Value) -> Result<Value, (i32, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
        let (base_uri, query_str) = uri.split_once('?').unwrap_or((uri, ""));

        let payload = match base_uri {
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
            "p2a://samples" => json!({ "samples": SampleDocumentService::list_sample_keys() }),
            "p2a://models" => self
                .tool_list_model_profiles(ListModelProfilesArgs {})
                .map_err(|e| e.into_rpc_pair())?,
            _ if base_uri.starts_with("p2a://documents/") => {
                self.read_document_resource(base_uri, query_str)?
            }
            _ if base_uri.starts_with("p2a://proposals/") => {
                let rest = base_uri
                    .strip_prefix("p2a://proposals/")
                    .unwrap_or_default();
                let pid = validate_resource_id(rest)?;
                let q = parse_query_map(query_str);
                self.tool_get_proposal(GetProposalArgs {
                    proposal_id: pid.to_string(),
                    document_id: q.get("document_id").cloned(),
                    page_id: q.get("page_id").cloned(),
                    section: q.get("section").cloned(),
                    cursor: q.get("cursor").cloned(),
                    limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                })
                .map_err(|e| e.into_rpc_pair())?
            }
            _ => return Err((-32004, format!("unknown resource URI '{uri}'"))),
        };

        Ok(json!({
            "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
        }))
    }

    fn read_document_resource(
        &self,
        base_uri: &str,
        query_str: &str,
    ) -> Result<Value, (i32, String)> {
        let rest = base_uri
            .strip_prefix("p2a://documents/")
            .unwrap_or_default();
        let Some((raw_id, suffix)) = rest.rsplit_once('/') else {
            return Err((-32004, format!("unknown document resource '{base_uri}'")));
        };
        let doc_id = validate_resource_id(raw_id)?;
        let q = parse_query_map(query_str);

        match suffix {
            "topology" => self.tool_get_topology(GetTopologyArgs {
                document_id: doc_id.to_string(),
                page_id: q.get("page_id").cloned(),
                section: q.get("section").cloned(),
                cursor: q.get("cursor").cloned(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
            }),
            "validation" => self.tool_validate_architecture(ValidateArchitectureArgs {
                document_id: doc_id.to_string(),
                strict_aws: q.get("strict_aws").is_some_and(|v| v == "true"),
            }),
            "pages" => self.tool_list_pages(ListPagesArgs {
                document_id: doc_id.to_string(),
            }),
            "review" => {
                // Strictly zero-mutation: compute pure review WITHOUT writing audit_events or runtime_runs!
                let doc = self
                    .open_document_or_not_found(doc_id)
                    .map_err(|e| e.into_rpc_pair())?;
                let bundle = self
                    .shared
                    .services
                    .governance
                    .review_document(&doc, None, Vec::new(), unix_now_secs(), false, false)
                    .map_err(|e| ToolExecError::from_app_err(e).into_rpc_pair())?;
                return Ok(json!({
                    "document_id": doc.meta.id,
                    "document_revision": doc.document_revision,
                    "bundle": bundle
                }));
            }
            "pricing" => self.tool_estimate_pricing(EstimatePricingArgs {
                document_id: doc_id.to_string(),
                region: q.get("region").cloned(),
                page_id: q.get("page_id").cloned(),
                what_if_overrides: Vec::new(),
            }),
            "versions" => self.tool_list_versions(ListVersionsArgs {
                document_id: doc_id.to_string(),
                limit: q.get("limit").and_then(|v| v.parse::<usize>().ok()),
                offset: None,
                cursor: q.get("cursor").cloned(),
            }),
            _ => return Err((-32004, format!("unknown document resource '{base_uri}'"))),
        }
        .map_err(|e| e.into_rpc_pair())
    }
}

fn validate_resource_id(raw: &str) -> Result<&str, (i32, String)> {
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

fn parse_query_map(query: &str) -> std::collections::BTreeMap<String, String> {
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
