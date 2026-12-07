//! Large-topology wire summarization and untrusted-string sanitization (`T2.2`).

use std::collections::BTreeSet;

use p2a_schema::AiSelection;
use p2a_security_core::sanitize_untrusted_context;
use serde_json::{Map, Value};

/// Pages exceeding this node count automatically summarize non-selected topology regions
/// so large architectures remain within `max_context_bytes` (`T2.2`).
pub const LARGE_TOPOLOGY_NODE_THRESHOLD: usize = 100;

/// Filters large pages (> 100 nodes) around `selection` + 1-hop neighbors & ancestor containers
/// so outbound wire context stays bounded without modifying `base_topology_fingerprint`.
pub(crate) fn summarize_large_topology_context(wire_val: &mut Value, selection: &AiSelection) {
    let Some(root_obj) = wire_val.as_object_mut() else {
        return;
    };
    let Some(topo_obj) = root_obj.get_mut("topology").and_then(Value::as_object_mut) else {
        return;
    };
    let total_nodes = topo_obj
        .get("nodes")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if total_nodes <= LARGE_TOPOLOGY_NODE_THRESHOLD {
        return;
    }

    let (mut focus_nodes, mut focus_containers) = seed_focus_sets(topo_obj, selection);
    expand_one_hop_neighbors(topo_obj, &mut focus_nodes);
    let omitted_nodes =
        retain_focused_nodes_and_edges(topo_obj, &focus_nodes, &mut focus_containers);
    expand_and_retain_ancestor_containers(topo_obj, &mut focus_containers);

    root_obj.insert(
        "context_summarization".to_string(),
        serde_json::json!({
            "summarized": true,
            "original_node_count": total_nodes,
            "retained_node_count": focus_nodes.len(),
            "omitted_node_count": omitted_nodes
        }),
    );
}

fn seed_focus_sets(
    topo_obj: &Map<String, Value>,
    selection: &AiSelection,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut focus_nodes: BTreeSet<String> = selection.node_ids.iter().cloned().collect();
    let focus_containers: BTreeSet<String> = selection.container_ids.iter().cloned().collect();

    if let Some(nodes) = topo_obj.get("nodes").and_then(Value::as_array) {
        for n in nodes {
            let parent = n.get("parent").and_then(Value::as_str);
            let id = n.get("id").and_then(Value::as_str);
            if let (Some(p), Some(nid)) = (parent, id) {
                if focus_containers.contains(p) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
        // Fallback if selection is empty: keep first 60 deterministic nodes.
        if focus_nodes.is_empty() {
            for n in nodes.iter().take(60) {
                if let Some(nid) = n.get("id").and_then(Value::as_str) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
    }
    (focus_nodes, focus_containers)
}

fn expand_one_hop_neighbors(topo_obj: &Map<String, Value>, focus_nodes: &mut BTreeSet<String>) {
    if let Some(edges) = topo_obj.get("edges").and_then(Value::as_array) {
        let seed_nodes = focus_nodes.clone();
        for e in edges {
            let from = e.get("from").and_then(Value::as_str);
            let to = e.get("to").and_then(Value::as_str);
            if let (Some(f), Some(t)) = (from, to) {
                if seed_nodes.contains(f) || seed_nodes.contains(t) {
                    focus_nodes.insert(f.to_string());
                    focus_nodes.insert(t.to_string());
                }
            }
        }
    }
}

fn retain_focused_nodes_and_edges(
    topo_obj: &mut Map<String, Value>,
    focus_nodes: &BTreeSet<String>,
    focus_containers: &mut BTreeSet<String>,
) -> usize {
    let mut omitted_nodes = 0usize;
    if let Some(nodes) = topo_obj.get_mut("nodes").and_then(Value::as_array_mut) {
        let before = nodes.len();
        nodes.retain(|n| {
            let keep = n
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| focus_nodes.contains(id));
            if keep {
                if let Some(parent) = n.get("parent").and_then(Value::as_str) {
                    focus_containers.insert(parent.to_string());
                }
            }
            keep
        });
        omitted_nodes = before.saturating_sub(nodes.len());
    }

    if let Some(edges) = topo_obj.get_mut("edges").and_then(Value::as_array_mut) {
        edges.retain(|e| {
            let f = e.get("from").and_then(Value::as_str).unwrap_or_default();
            let t = e.get("to").and_then(Value::as_str).unwrap_or_default();
            focus_nodes.contains(f) && focus_nodes.contains(t)
        });
    }
    omitted_nodes
}

fn expand_and_retain_ancestor_containers(
    topo_obj: &mut Map<String, Value>,
    focus_containers: &mut BTreeSet<String>,
) {
    if let Some(containers) = topo_obj.get("containers").and_then(Value::as_array) {
        for _ in 0..8 {
            let mut added = false;
            for c in containers {
                if let Some(cid) = c.get("id").and_then(Value::as_str) {
                    if focus_containers.contains(cid) {
                        if let Some(p) = c.get("parent").and_then(Value::as_str) {
                            if focus_containers.insert(p.to_string()) {
                                added = true;
                            }
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
    }

    if let Some(containers) = topo_obj.get_mut("containers").and_then(Value::as_array_mut) {
        containers.retain(|c| {
            c.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| focus_containers.contains(id))
        });
    }
}

/// Defangs prompt-injection directives and bounds `"label"`, `"subtitle"`, `"description"`,
/// `"text"`, and `"notes"` to `<= 512` chars strictly on the outbound `wire_val` JSON projection.
/// Never mutates canonical `ArchitectureDocument` fields (`DQA-1` §1.3).
pub(crate) fn sanitize_wire_strings(val: &mut Value) {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(
                    k.as_str(),
                    "label" | "subtitle" | "description" | "text" | "notes"
                ) {
                    if let Some(s) = v.as_str() {
                        *v = Value::String(sanitize_untrusted_context(s, 512));
                        continue;
                    }
                }
                sanitize_wire_strings(v);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_wire_strings(item);
            }
        }
        _ => {}
    }
}
