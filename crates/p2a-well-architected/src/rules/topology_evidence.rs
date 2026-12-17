//! Typed topology evidence used by design-time security posture rules.

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitecturePage, EdgeRelation};
use std::collections::BTreeSet;

use super::catalog_classifiers::{is_kms_key, is_waf_node};

pub(crate) fn has_direct_kms_edge(
    page: &ArchitecturePage,
    target_id: &str,
    catalog: &CatalogRegistry,
) -> bool {
    let kms_ids: BTreeSet<&str> = page
        .topology
        .nodes
        .iter()
        .filter(|node| is_kms_key(node, catalog))
        .map(|node| node.id.as_str())
        .collect();
    page.topology.edges.iter().any(|edge| {
        let label = edge
            .label
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        edge.relation == Some(EdgeRelation::Auth)
            && (label.contains("kms") || label.contains("encrypt"))
            && ((edge.from == target_id && kms_ids.contains(edge.to.as_str()))
                || (edge.to == target_id && kms_ids.contains(edge.from.as_str())))
    })
}

pub(crate) fn has_direct_waf_traffic_edge(
    page: &ArchitecturePage,
    target_id: &str,
    catalog: &CatalogRegistry,
) -> bool {
    let waf_ids: BTreeSet<&str> = page
        .topology
        .nodes
        .iter()
        .filter(|node| is_waf_node(node, catalog))
        .map(|node| node.id.as_str())
        .collect();
    page.topology.edges.iter().any(|edge| {
        edge.relation == Some(EdgeRelation::Traffic)
            && ((edge.from == target_id && waf_ids.contains(edge.to.as_str()))
                || (edge.to == target_id && waf_ids.contains(edge.from.as_str())))
    })
}
