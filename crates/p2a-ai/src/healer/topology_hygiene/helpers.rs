//! Pure topology container/reference inspection helpers for conservative hygiene.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::catalog::CuratedServiceRule;
use p2a_schema::model::{ArchitecturePage, AwsScope, Container, Node, NodeKind};
use p2a_schema::patch::TopologyOperation;
use p2a_schema::{is_aws_catalog_id, TopologyPatch};

pub(super) fn collect_effective_containers(
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
) -> BTreeMap<String, Container> {
    let mut map: BTreeMap<String, Container> = base_page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.clone(), c.clone()))
        .collect();
    for op in &patch.operations {
        match op {
            TopologyOperation::AddContainer { container } => {
                map.insert(container.id.clone(), container.clone());
            }
            TopologyOperation::UpdateContainer { id, changes } => {
                if let Some(c) = map.get_mut(id) {
                    if let Some(k) = &changes.kind {
                        c.kind = k.clone();
                    }
                    if let Some(p) = &changes.parent {
                        c.parent = p.clone();
                    }
                    if let Some(sub) = &changes.subtitle {
                        c.subtitle = sub.clone();
                    }
                    if let Some(ar) = &changes.aws_ref {
                        c.aws_ref = ar.clone();
                    }
                }
            }
            TopologyOperation::DeleteContainer { id, .. } => {
                map.remove(id);
            }
            _ => {}
        }
    }
    map
}

pub(super) fn collect_explicitly_reparented_nodes(patch: &TopologyPatch) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for op in &patch.operations {
        match op {
            TopologyOperation::MoveNodeParent { id, .. } => {
                set.insert(id.clone());
            }
            TopologyOperation::UpdateNode { id, changes } if changes.parent.is_some() => {
                set.insert(id.clone());
            }
            _ => {}
        }
    }
    set
}

pub(super) fn has_adoptable_regional_node(
    patch: &TopologyPatch,
    catalog: &CatalogRegistry,
    target_kind: &str,
    target_region: Option<&str>,
) -> bool {
    let reparented = collect_explicitly_reparented_nodes(patch);
    patch.operations.iter().any(|op| {
        let TopologyOperation::AddNode { node } = op else {
            return false;
        };
        if node.parent.is_some()
            || reparented.contains(&node.id)
            || matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem)
        {
            return false;
        }
        let Some(cref) = node.catalog_ref.as_ref() else {
            return false;
        };
        if !is_aws_catalog_id(&cref.catalog_id) || catalog.get(&cref.entry_id).is_none() {
            return false;
        }
        let ResolvedRule::Curated(rule) = catalog.rule_for(&cref.entry_id) else {
            return false;
        };
        if rule.scope != AwsScope::Regional || !rule_allows_parent(rule, target_kind) {
            return false;
        }
        if let (Some(nr), Some(tr)) = (
            node.aws_ref.as_ref().and_then(|r| r.region.as_deref()),
            target_region,
        ) {
            let n = nr.trim().to_ascii_lowercase();
            let t = tr.trim().to_ascii_lowercase();
            if !n.is_empty() && !t.is_empty() && n != t {
                return false;
            }
        }
        true
    })
}

pub(super) fn rule_allows_parent(rule: &CuratedServiceRule, parent_kind: &str) -> bool {
    if rule.forbidden_parent_kinds.iter().any(|k| k == parent_kind) {
        return false;
    }
    if rule
        .contextual_parent_kinds
        .iter()
        .any(|k| k == parent_kind)
    {
        return false;
    }
    rule.allowed_parent_kinds.is_empty()
        || rule.allowed_parent_kinds.iter().any(|k| k == parent_kind)
}

pub(super) fn has_region_ref_conflict(node: &Node, target: &Container) -> bool {
    let Some(node_region) = node.aws_ref.as_ref().and_then(|r| r.region.as_deref()) else {
        return false;
    };
    let node_reg = node_region.trim().to_ascii_lowercase();
    if node_reg.is_empty() {
        return false;
    }
    if let Some(target_reg) = target.aws_ref.as_ref().and_then(|r| r.region.as_deref()) {
        let t = target_reg.trim().to_ascii_lowercase();
        if !t.is_empty() && t != node_reg {
            return true;
        }
    }
    if let Some(sub) = target.subtitle.as_deref() {
        let sub_codes = extract_aws_region_codes(sub);
        if sub_codes.len() == 1 && !sub_codes.contains(&node_reg) {
            return true;
        }
    }
    false
}

pub(super) fn is_container_strictly_empty(
    cid: &str,
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
    containers: &BTreeMap<String, Container>,
) -> bool {
    if containers
        .values()
        .any(|c| c.id != cid && c.parent.as_deref() == Some(cid))
    {
        return false;
    }
    if base_page.layout_overrides.containers.contains_key(cid) {
        return false;
    }
    if let Some(drawio) = base_page.projections.drawio.as_ref() {
        if drawio
            .opaque_cells
            .iter()
            .any(|c| c.cell_id == cid || c.parent_cell_id.as_deref() == Some(cid))
            || drawio
                .warnings
                .iter()
                .any(|w| w.cell_id.as_deref() == Some(cid))
        {
            return false;
        }
    }
    let mut nodes: BTreeMap<String, Option<String>> = base_page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.parent.clone()))
        .collect();
    let mut edges: BTreeMap<String, (String, String)> = base_page
        .topology
        .edges
        .iter()
        .map(|e| (e.id.clone(), (e.from.clone(), e.to.clone())))
        .collect();
    let mut anns: BTreeMap<String, (Option<String>, Option<String>)> = base_page
        .topology
        .annotations
        .iter()
        .map(|a| (a.id.clone(), (a.parent.clone(), a.attach_to.clone())))
        .collect();

    for op in &patch.operations {
        match op {
            TopologyOperation::AddNode { node } => {
                nodes.insert(node.id.clone(), node.parent.clone());
            }
            TopologyOperation::UpdateNode { id, changes } => {
                if let Some(p) = &changes.parent {
                    nodes.insert(id.clone(), p.clone());
                }
            }
            TopologyOperation::MoveNodeParent { id, parent } => {
                nodes.insert(id.clone(), parent.clone());
            }
            TopologyOperation::DeleteNode { id, .. } => {
                nodes.remove(id);
            }
            TopologyOperation::AddEdge { edge } => {
                edges.insert(edge.id.clone(), (edge.from.clone(), edge.to.clone()));
            }
            TopologyOperation::UpdateEdge { id, changes } => {
                if let Some((f, t)) = edges.get_mut(id) {
                    if let Some(nf) = &changes.from {
                        *f = nf.clone();
                    }
                    if let Some(nt) = &changes.to {
                        *t = nt.clone();
                    }
                }
            }
            TopologyOperation::DeleteEdge { id } => {
                edges.remove(id);
            }
            TopologyOperation::AddAnnotation { annotation } => {
                anns.insert(
                    annotation.id.clone(),
                    (annotation.parent.clone(), annotation.attach_to.clone()),
                );
            }
            TopologyOperation::UpdateAnnotation { id, changes } => {
                if let Some((p, a)) = anns.get_mut(id) {
                    if let Some(np) = &changes.parent {
                        *p = np.clone();
                    }
                    if let Some(na) = &changes.attach_to {
                        *a = na.clone();
                    }
                }
            }
            TopologyOperation::DeleteAnnotation { id } => {
                anns.remove(id);
            }
            _ => {}
        }
    }

    !nodes.values().any(|p| p.as_deref() == Some(cid))
        && !edges.values().any(|(f, t)| f == cid || t == cid)
        && !anns
            .values()
            .any(|(p, a)| p.as_deref() == Some(cid) || a.as_deref() == Some(cid))
}

pub(super) fn collect_used_ids(
    base_page: &ArchitecturePage,
    patch: &TopologyPatch,
) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    for c in &base_page.topology.containers {
        used.insert(c.id.clone());
    }
    for n in &base_page.topology.nodes {
        used.insert(n.id.clone());
    }
    for e in &base_page.topology.edges {
        used.insert(e.id.clone());
    }
    for a in &base_page.topology.annotations {
        used.insert(a.id.clone());
    }
    for op in &patch.operations {
        match op {
            TopologyOperation::AddContainer { container } => {
                used.insert(container.id.clone());
            }
            TopologyOperation::AddNode { node } => {
                used.insert(node.id.clone());
            }
            TopologyOperation::AddEdge { edge } => {
                used.insert(edge.id.clone());
            }
            TopologyOperation::AddAnnotation { annotation } => {
                used.insert(annotation.id.clone());
            }
            _ => {}
        }
    }
    used
}

pub(super) fn alloc_unique_id(base: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{base}_{idx}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}

pub(super) fn extract_aws_region_codes(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for tok in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let lower = tok.to_ascii_lowercase();
        if is_valid_aws_region_code(&lower) {
            found.insert(lower);
        }
    }
    found
}

fn is_valid_aws_region_code(tok: &str) -> bool {
    let parts: Vec<&str> = tok.split('-').collect();
    let (prefix, dir, num) = match parts.as_slice() {
        [p, d, n] => (*p, *d, *n),
        [p, "gov", d, n] => (*p, *d, *n),
        _ => return false,
    };
    let valid_prefix = matches!(
        prefix,
        "us" | "eu" | "ap" | "ca" | "sa" | "me" | "af" | "il" | "cn"
    );
    let valid_dir = matches!(
        dir,
        "north"
            | "south"
            | "east"
            | "west"
            | "central"
            | "northeast"
            | "northwest"
            | "southeast"
            | "southwest"
    );
    let valid_num = num.len() == 1 && num.bytes().all(|b| matches!(b, b'1'..=b'9'));
    valid_prefix && valid_dir && valid_num
}
