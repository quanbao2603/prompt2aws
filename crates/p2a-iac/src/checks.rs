//! Pre-generation dependency cycle detection and secret hygiene scanning.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitectureDocument, ArchitecturePage, Edge};
use p2a_security_core::Redactor;
use serde_json::Value;

use crate::types::IacError;

/// Builds the Terraform `depends_on` map per node and rejects circular `iac_dependency` edges.
pub(crate) fn build_dependency_map(
    edges: &[Edge],
    tf_ref_by_element: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, BTreeSet<String>>, IacError> {
    let mut deps_by_node: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut raw_dep_graph: BTreeMap<&str, Vec<&str>> = BTreeMap::new();

    for edge in edges {
        if edge.iac_dependency == Some(true) {
            raw_dep_graph
                .entry(edge.from.as_str())
                .or_default()
                .push(edge.to.as_str());
            if let Some(target_ref) = tf_ref_by_element.get(&edge.to) {
                deps_by_node
                    .entry(edge.from.clone())
                    .or_default()
                    .insert(target_ref.clone());
            }
        }
    }
    detect_iac_dependency_cycle(&raw_dep_graph)?;
    Ok(deps_by_node)
}

fn detect_iac_dependency_cycle(graph: &BTreeMap<&str, Vec<&str>>) -> Result<(), IacError> {
    // 0 = unvisited, 1 = visiting (on stack), 2 = done
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack: Vec<&str> = Vec::new();
    for &start in graph.keys() {
        if state.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        if let Some(cycle) = dfs_cycle(start, graph, &mut state, &mut stack) {
            return Err(IacError::DependencyCycle {
                cycle_nodes: cycle.join(" -> "),
            });
        }
    }
    Ok(())
}

fn dfs_cycle<'a>(
    node: &'a str,
    graph: &BTreeMap<&'a str, Vec<&'a str>>,
    state: &mut BTreeMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
) -> Option<Vec<&'a str>> {
    state.insert(node, 1);
    stack.push(node);
    if let Some(neighbors) = graph.get(node) {
        for &next in neighbors {
            match state.get(next).copied().unwrap_or(0) {
                1 => {
                    let pos = stack.iter().position(|&n| n == next).unwrap_or(0);
                    let mut cycle = stack[pos..].to_vec();
                    cycle.push(next);
                    return Some(cycle);
                }
                0 => {
                    if let Some(cycle) = dfs_cycle(next, graph, state, stack) {
                        return Some(cycle);
                    }
                }
                _ => {}
            }
        }
    }
    stack.pop();
    state.insert(node, 2);
    None
}

/// Blocks IaC generation if plaintext secrets appear in `profiles.iac.variables`,
/// node `custom_args`, or node `metadata`.
pub(crate) fn scan_secret_hygiene(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
) -> Result<(), IacError> {
    let redactor = Redactor::new();
    if let Some(iac) = canonical.profiles.iac.as_ref() {
        for (k, v) in &iac.variables {
            if value_contains_secret(&redactor, k, v, 0) {
                return Err(IacError::SecretDetected {
                    location: format!("profiles.iac.variables.{k}"),
                });
            }
        }
    }
    for node in &page.topology.nodes {
        if let Some(slot) = node.iac.as_ref() {
            for (k, v) in &slot.custom_args {
                if value_contains_secret(&redactor, k, v, 0) {
                    return Err(IacError::SecretDetected {
                        location: format!("nodes.{}.iac.custom_args.{k}", node.id),
                    });
                }
            }
        }
        for (k, v) in &node.metadata {
            if value_contains_secret(&redactor, k, v, 0) {
                return Err(IacError::SecretDetected {
                    location: format!("nodes.{}.metadata.{k}", node.id),
                });
            }
        }
    }
    Ok(())
}

fn value_contains_secret(redactor: &Redactor, key: &str, val: &Value, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    match val {
        Value::String(s) => redactor.contains_secret(&format!("{key}={s}")),
        Value::Array(arr) => arr
            .iter()
            .any(|item| value_contains_secret(redactor, key, item, depth + 1)),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| value_contains_secret(redactor, k, v, depth + 1)),
        _ => false,
    }
}

pub(crate) use crate::types::redact_untrusted_text;
