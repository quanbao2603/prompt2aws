//! P3: Hierarchical tree, LCA resolution, and edge lifting per parent scope.

use std::collections::BTreeMap;

use crate::scene::Scene;

/// Classification of an edge with respect to the container hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeHierarchyKind {
    /// Normal edge lifted into `lca` scope between two distinct direct children of `lca`.
    Normal,
    /// `effective_from == effective_to`. Excluded from layered layout.
    SelfLoop,
    /// One endpoint is a strict ancestor container of the other. Excluded from layered layout.
    AncestorDescendant,
}

/// Aggregated directed edge between two direct children of a scope (a container or Root `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftedEdge {
    pub from_child: String,
    pub to_child: String,
    pub weight: usize,
    pub original_edge_ids: Vec<String>,
}

/// Parent scope key: `None` means page Root, `Some(container_id)` means inside that container.
pub type ScopeKey = Option<String>;

#[derive(Debug, Clone)]
pub struct Hierarchy {
    /// Direct visible children (containers + nodes) of each scope, sorted by ID.
    pub children_by_scope: BTreeMap<ScopeKey, Vec<String>>,
    /// Direct parent of any visible container or node.
    pub parent_of: BTreeMap<String, ScopeKey>,
    /// Post-order list of visible container IDs (leaves first, outer containers last).
    pub containers_post_order: Vec<String>,
    /// Pre-order list of visible container IDs (outer containers first, leaves last).
    pub containers_pre_order: Vec<String>,
    /// Lifted & aggregated edges per scope (sorted deterministically by `(from_child, to_child)`).
    pub lifted_edges_by_scope: BTreeMap<ScopeKey, Vec<LiftedEdge>>,
    /// Classification and LCA scope for every visible edge ID.
    pub edge_info: BTreeMap<String, EdgeLiftingInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeLiftingInfo {
    pub kind: EdgeHierarchyKind,
    pub lca_scope: ScopeKey,
}

impl Hierarchy {
    pub fn build(scene: &Scene) -> Self {
        let (parent_of, children_by_scope) = build_parent_and_children(scene);
        let (containers_pre_order, containers_post_order) =
            compute_container_orders(scene, &children_by_scope);
        let (lifted_edges_by_scope, edge_info) = lift_edges_to_lca(scene, &parent_of);

        Self {
            children_by_scope,
            parent_of,
            containers_post_order,
            containers_pre_order,
            lifted_edges_by_scope,
            edge_info,
        }
    }

    /// Returns true if `ancestor` is a strict ancestor of `descendant`.
    pub fn is_strict_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        let mut cur = self.parent_of.get(descendant).and_then(|p| p.as_deref());
        while let Some(pid) = cur {
            if pid == ancestor {
                return true;
            }
            cur = self.parent_of.get(pid).and_then(|p| p.as_deref());
        }
        false
    }

    /// Returns all ancestor container IDs of `entity_id` (from immediate parent up to root).
    pub fn ancestors_of(&self, entity_id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = self.parent_of.get(entity_id).and_then(|p| p.as_deref());
        while let Some(pid) = cur {
            out.push(pid.to_string());
            cur = self.parent_of.get(pid).and_then(|p| p.as_deref());
        }
        out
    }
}

type ParentChildMaps = (BTreeMap<String, ScopeKey>, BTreeMap<ScopeKey, Vec<String>>);

fn build_parent_and_children(scene: &Scene) -> ParentChildMaps {
    let mut parent_of: BTreeMap<String, ScopeKey> = BTreeMap::new();
    let mut children_by_scope: BTreeMap<ScopeKey, Vec<String>> = BTreeMap::new();
    children_by_scope.entry(None).or_default();

    for c in scene.containers.values() {
        parent_of.insert(c.id.clone(), c.parent.clone());
        children_by_scope.entry(Some(c.id.clone())).or_default();
        children_by_scope
            .entry(c.parent.clone())
            .or_default()
            .push(c.id.clone());
    }
    for n in scene.nodes.values() {
        parent_of.insert(n.id.clone(), n.parent.clone());
        children_by_scope
            .entry(n.parent.clone())
            .or_default()
            .push(n.id.clone());
    }
    for list in children_by_scope.values_mut() {
        list.sort();
    }
    (parent_of, children_by_scope)
}

fn compute_container_orders(
    scene: &Scene,
    children_by_scope: &BTreeMap<ScopeKey, Vec<String>>,
) -> (Vec<String>, Vec<String>) {
    let mut containers_pre_order = Vec::with_capacity(scene.containers.len());
    let mut containers_post_order = Vec::with_capacity(scene.containers.len());
    if let Some(root_children) = children_by_scope.get(&None) {
        for child_id in root_children {
            if scene.containers.contains_key(child_id) {
                dfs_container_orders(
                    child_id,
                    scene,
                    children_by_scope,
                    &mut containers_pre_order,
                    &mut containers_post_order,
                );
            }
        }
    }
    (containers_pre_order, containers_post_order)
}

type LiftedEdgeResult = (
    BTreeMap<ScopeKey, Vec<LiftedEdge>>,
    BTreeMap<String, EdgeLiftingInfo>,
);

fn lift_edges_to_lca(scene: &Scene, parent_of: &BTreeMap<String, ScopeKey>) -> LiftedEdgeResult {
    let mut lifted_acc: BTreeMap<ScopeKey, BTreeMap<(String, String), Vec<String>>> =
        BTreeMap::new();
    let mut edge_info: BTreeMap<String, EdgeLiftingInfo> = BTreeMap::new();

    for edge in scene.edges.values() {
        let u = &edge.effective_from;
        let v = &edge.effective_to;
        if u == v {
            let scope = parent_of.get(u).cloned().unwrap_or(None);
            edge_info.insert(
                edge.id.clone(),
                EdgeLiftingInfo {
                    kind: EdgeHierarchyKind::SelfLoop,
                    lca_scope: scope,
                },
            );
            continue;
        }

        let chain_u = ancestor_chain_from_root(u, parent_of);
        let chain_v = ancestor_chain_from_root(v, parent_of);

        // Find deepest common prefix between chain_u and chain_v.
        let mut common_len = 0usize;
        while common_len < chain_u.len()
            && common_len < chain_v.len()
            && chain_u[common_len] == chain_v[common_len]
        {
            common_len += 1;
        }

        if common_len == chain_u.len() || common_len == chain_v.len() {
            // One endpoint is a strict ancestor of the other.
            let lca_container = chain_u.get(common_len.saturating_sub(1)).cloned();
            edge_info.insert(
                edge.id.clone(),
                EdgeLiftingInfo {
                    kind: EdgeHierarchyKind::AncestorDescendant,
                    lca_scope: lca_container,
                },
            );
            continue;
        }

        let lca_scope: ScopeKey = if common_len == 0 {
            None
        } else {
            Some(chain_u[common_len - 1].clone())
        };
        let from_child = chain_u[common_len].clone();
        let to_child = chain_v[common_len].clone();

        edge_info.insert(
            edge.id.clone(),
            EdgeLiftingInfo {
                kind: EdgeHierarchyKind::Normal,
                lca_scope: lca_scope.clone(),
            },
        );
        lifted_acc
            .entry(lca_scope)
            .or_default()
            .entry((from_child, to_child))
            .or_default()
            .push(edge.id.clone());
    }

    let mut lifted_edges_by_scope: BTreeMap<ScopeKey, Vec<LiftedEdge>> = BTreeMap::new();
    for (scope, pairs) in lifted_acc {
        let mut list = Vec::with_capacity(pairs.len());
        for ((from_child, to_child), mut orig_ids) in pairs {
            orig_ids.sort();
            let weight = orig_ids.len();
            list.push(LiftedEdge {
                from_child,
                to_child,
                weight,
                original_edge_ids: orig_ids,
            });
        }
        lifted_edges_by_scope.insert(scope, list);
    }

    (lifted_edges_by_scope, edge_info)
}

fn dfs_container_orders(
    cid: &str,
    scene: &Scene,
    children_by_scope: &BTreeMap<ScopeKey, Vec<String>>,
    pre: &mut Vec<String>,
    post: &mut Vec<String>,
) {
    pre.push(cid.to_string());
    if let Some(children) = children_by_scope.get(&Some(cid.to_string())) {
        for ch in children {
            if scene.containers.contains_key(ch) {
                dfs_container_orders(ch, scene, children_by_scope, pre, post);
            }
        }
    }
    post.push(cid.to_string());
}

/// Returns `[top_ancestor, ..., entity_id]` from root downward.
fn ancestor_chain_from_root(
    entity_id: &str,
    parent_of: &BTreeMap<String, ScopeKey>,
) -> Vec<String> {
    let mut rev = vec![entity_id.to_string()];
    let mut cur = parent_of.get(entity_id).and_then(|p| p.as_deref());
    while let Some(pid) = cur {
        rev.push(pid.to_string());
        cur = parent_of.get(pid).and_then(|p| p.as_deref());
    }
    rev.reverse();
    rev
}
