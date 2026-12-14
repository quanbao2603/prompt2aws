//! Shared page metadata summary and bounded section/cursor pagination (`MCP-3`).

use p2a_schema::{ArchitecturePage, Topology};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::protocol::budget::{
    decode_cursor, encode_cursor, hash_filter_parts, insert_next_cursor,
};
use crate::protocol::rpc_framing::ToolExecError;

const DEFAULT_SECTION_PAGE_ITEMS: usize = 100;
const MAX_SECTION_PAGE_ITEMS: usize = 250;
/// Cap element-chunk JSON below 180 KiB (modern eras no longer duplicate JSON inside `content[0].text`)
/// so the final serialized frame stays well within `TARGET_PREVIEW_BYTES` (`256 KiB`) / `MAX_RESPONSE_BYTES` (`512 KiB`).
const MAX_PAGE_TOPOLOGY_JSON_BYTES: usize = 180 * 1024;

pub(crate) fn summarize_page_metadata(page: &ArchitecturePage) -> Value {
    json!({
        "id": page.id,
        "name": page.name,
        "direction": page.direction,
        "profiles": page.profiles,
        "container_count": page.topology.containers.len(),
        "node_count": page.topology.nodes.len(),
        "edge_count": page.topology.edges.len(),
        "annotation_count": page.topology.annotations.len()
    })
}

pub(crate) fn paginate_topology_section(
    topology: &Topology,
    section: Option<&str>,
    cursor: Option<&str>,
    limit: Option<usize>,
    scope: &str,
    filter_parts: &[&str],
) -> Result<Map<String, Value>, ToolExecError> {
    let mut out = Map::new();
    out.insert(
        "totals".to_string(),
        json!({
            "containers": topology.containers.len(),
            "nodes": topology.nodes.len(),
            "edges": topology.edges.len(),
            "annotations": topology.annotations.len()
        }),
    );

    let normalized = section.map(|s| s.trim().to_ascii_lowercase());
    let limit_clamped = limit
        .unwrap_or(DEFAULT_SECTION_PAGE_ITEMS)
        .clamp(1, MAX_SECTION_PAGE_ITEMS);
    let mut parts: Vec<String> = filter_parts.iter().map(|s| (*s).to_string()).collect();
    parts.push(normalized.clone().unwrap_or_else(|| "default".to_string()));
    parts.push(limit_clamped.to_string());
    let part_refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    let filter_hash = hash_filter_parts(&part_refs);

    match normalized.as_deref() {
        None => {
            if let Some(c) = cursor {
                let _ = decode_cursor(c, scope, &filter_hash)
                    .map_err(|(_, m)| ToolExecError::invalid_input("INVALID_CURSOR", m))?;
            }
            let topo_json = serde_json::to_string(topology).unwrap_or_default();
            if topo_json.len() <= MAX_PAGE_TOPOLOGY_JSON_BYTES {
                out.insert("topology".to_string(), json!(topology));
                out.insert("truncated".to_string(), json!(false));
            } else {
                out.insert("section".to_string(), json!("summary"));
                out.insert("truncated".to_string(), json!(true));
                out.insert(
                    "next_section".to_string(),
                    json!(if !topology.containers.is_empty() {
                        "containers"
                    } else if !topology.nodes.is_empty() {
                        "nodes"
                    } else if !topology.edges.is_empty() {
                        "edges"
                    } else {
                        "annotations"
                    }),
                );
                out.insert(
                    "summary".to_string(),
                    build_topology_summary_preview(topology),
                );
            }
        }
        Some("summary") => {
            if let Some(c) = cursor {
                let _ = decode_cursor(c, scope, &filter_hash)
                    .map_err(|(_, m)| ToolExecError::invalid_input("INVALID_CURSOR", m))?;
            }
            out.insert("section".to_string(), json!("summary"));
            out.insert("truncated".to_string(), json!(false));
            out.insert(
                "summary".to_string(),
                build_topology_summary_preview(topology),
            );
        }
        Some("containers") => fill_section_page(
            &mut out,
            "containers",
            &topology.containers,
            cursor,
            limit_clamped,
            scope,
            &filter_hash,
        )?,
        Some("nodes") => fill_section_page(
            &mut out,
            "nodes",
            &topology.nodes,
            cursor,
            limit_clamped,
            scope,
            &filter_hash,
        )?,
        Some("edges") => fill_section_page(
            &mut out,
            "edges",
            &topology.edges,
            cursor,
            limit_clamped,
            scope,
            &filter_hash,
        )?,
        Some("annotations") => fill_section_page(
            &mut out,
            "annotations",
            &topology.annotations,
            cursor,
            limit_clamped,
            scope,
            &filter_hash,
        )?,
        Some(other) => {
            return Err(ToolExecError::invalid_input(
                "INVALID_SECTION",
                format!(
                    "unknown section '{other}'; expected one of summary, containers, nodes, edges, annotations"
                ),
            ));
        }
    }

    Ok(out)
}

fn build_topology_summary_preview(topology: &Topology) -> Value {
    json!({
        "container_count": topology.containers.len(),
        "node_count": topology.nodes.len(),
        "edge_count": topology.edges.len(),
        "annotation_count": topology.annotations.len(),
        "container_ids_preview": topology.containers.iter().take(50).map(|c| c.id.as_str()).collect::<Vec<_>>(),
        "node_ids_preview": topology.nodes.iter().take(50).map(|n| n.id.as_str()).collect::<Vec<_>>(),
        "edge_ids_preview": topology.edges.iter().take(50).map(|e| e.id.as_str()).collect::<Vec<_>>(),
        "annotation_ids_preview": topology.annotations.iter().take(50).map(|a| a.id.as_str()).collect::<Vec<_>>()
    })
}

fn fill_section_page<T: Serialize>(
    out: &mut Map<String, Value>,
    section_name: &str,
    items: &[T],
    cursor: Option<&str>,
    limit: usize,
    scope: &str,
    filter_hash: &str,
) -> Result<(), ToolExecError> {
    let offset = match cursor {
        Some(c) => decode_cursor(c, scope, filter_hash)
            .map_err(|(_, m)| ToolExecError::invalid_input("INVALID_CURSOR", m))?,
        None => 0,
    };
    let total = items.len();
    let start = offset.min(total);
    let mut take = limit.min(total.saturating_sub(start));
    while take > 1 {
        let len = serde_json::to_vec(&items[start..start + take]).map_or(usize::MAX, |b| b.len());
        if len <= MAX_PAGE_TOPOLOGY_JSON_BYTES {
            break;
        }
        take = (take / 2).max(1);
    }
    let end = start + take;
    let next_cursor = (end < total).then(|| encode_cursor(scope, filter_hash, end));

    out.insert("section".to_string(), json!(section_name));
    out.insert("items".to_string(), json!(&items[start..end]));
    out.insert("offset".to_string(), json!(start));
    out.insert("returned".to_string(), json!(end - start));
    out.insert("total".to_string(), json!(total));
    out.insert("has_more".to_string(), json!(next_cursor.is_some()));
    out.insert("truncated".to_string(), json!(next_cursor.is_some()));
    insert_next_cursor(out, next_cursor.as_deref());
    Ok(())
}
