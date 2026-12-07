//! MCP `resources/list` (cursor-paginated) and `resources/read` handlers (`MCP-0`).

use p2a_application::SampleDocumentService;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::McpSession;
use crate::tools::{GetTopologyArgs, ValidateArchitectureArgs};

impl McpSession {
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
        ];
        for d in docs {
            resources.push(json!({
                "uri": format!("p2a://documents/{}/topology", d.id),
                "name": format!("{} (topology)", d.title),
                "mimeType": "application/json"
            }));
            resources.push(json!({
                "uri": format!("p2a://documents/{}/validation", d.id),
                "name": format!("{} (validation)", d.title),
                "mimeType": "application/json"
            }));
        }

        let (page, next_cursor) =
            paginate_slice(&resources, offset, limit, "resources/list", &filter_hash);
        let mut obj = serde_json::Map::new();
        obj.insert("resources".to_string(), Value::Array(page));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        Ok(Value::Object(obj))
    }

    pub(crate) fn handle_resources_read(&self, params: &Value) -> Result<Value, (i32, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;

        if uri == "p2a://catalog/summary" {
            let snap = self.services.catalog.snapshot();
            let c = snap.catalog();
            let text = json!({
                "asset_mode": snap.asset_mode().as_str(),
                "content_hash": c.content_hash,
                "counts": c.counts,
                "curated_services": snap.rules().services.len()
            })
            .to_string();
            return Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }));
        }

        if uri == "p2a://samples" {
            let text = json!({
                "samples": SampleDocumentService::list_sample_keys()
            })
            .to_string();
            return Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }));
        }

        if let Some(rest) = uri.strip_prefix("p2a://documents/") {
            if let Some(doc_id) = rest.strip_suffix("/topology") {
                let payload = self
                    .tool_get_topology(GetTopologyArgs {
                        document_id: doc_id.to_string(),
                        page_id: None,
                    })
                    .map_err(|e| e.into_rpc_pair())?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
            if let Some(doc_id) = rest.strip_suffix("/validation") {
                let payload = self
                    .tool_validate_architecture(ValidateArchitectureArgs {
                        document_id: doc_id.to_string(),
                        strict_aws: false,
                    })
                    .map_err(|e| e.into_rpc_pair())?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
        }

        Err((-32004, format!("unknown resource URI '{uri}'")))
    }
}
