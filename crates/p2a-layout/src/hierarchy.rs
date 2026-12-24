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

/// External boundary crossing counts for an item within its parent scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoundaryFlow {
    /// Number of edges entering this item from outside its parent scope.
    pub incoming: usize,
    /// Number of edges exiting this item to outside its parent scope.
    pub outgoing: usize,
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
    /// External boundary flow counts per scope (`ScopeKey -> child_id -> BoundaryFlow`).
    pub boundary_flows_by_scope: BTreeMap<ScopeKey, BTreeMap<String, BoundaryFlow>>,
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
        let lifted = lift_edges_to_lca(scene, &parent_of);

        Self {
            children_by_scope,
            parent_of,
            containers_post_order,
            containers_pre_order,
            lifted_edges_by_scope: lifted.lifted_edges_by_scope,
            edge_info: lifted.edge_info,
            boundary_flows_by_scope: lifted.boundary_flows_by_scope,
        }
    }

    /// Returns the per-item boundary flow counts for `scope`, if any.
    pub fn boundary_flows(&self, scope: &ScopeKey) -> Option<&BTreeMap<String, BoundaryFlow>> {
        self.boundary_flows_by_scope.get(scope)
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

struct EdgeLiftingOutput {
    lifted_edges_by_scope: BTreeMap<ScopeKey, Vec<LiftedEdge>>,
    edge_info: BTreeMap<String, EdgeLiftingInfo>,
    boundary_flows_by_scope: BTreeMap<ScopeKey, BTreeMap<String, BoundaryFlow>>,
}

fn lift_edges_to_lca(scene: &Scene, parent_of: &BTreeMap<String, ScopeKey>) -> EdgeLiftingOutput {
    let mut lifted_acc: BTreeMap<ScopeKey, BTreeMap<(String, String), Vec<String>>> =
        BTreeMap::new();
    let mut edge_info: BTreeMap<String, EdgeLiftingInfo> = BTreeMap::new();
    let mut boundary_flows_by_scope: BTreeMap<ScopeKey, BTreeMap<String, BoundaryFlow>> =
        BTreeMap::new();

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

        // Propagate incoming/outgoing boundary context to all descendant scopes below LCA.
        record_boundary_flows(&chain_u, &chain_v, common_len, &mut boundary_flows_by_scope);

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

    EdgeLiftingOutput {
        lifted_edges_by_scope,
        edge_info,
        boundary_flows_by_scope,
    }
}

/// Records boundary crossings for every child scope strictly below `common_len`.
fn record_boundary_flows(
    chain_u: &[String],
    chain_v: &[String],
    common_len: usize,
    flows: &mut BTreeMap<ScopeKey, BTreeMap<String, BoundaryFlow>>,
) {
    let start = common_len.saturating_add(1);
    for i in start..chain_u.len() {
        let scope = Some(chain_u[i - 1].clone());
        let item = chain_u[i].clone();
        flows
            .entry(scope)
            .or_default()
            .entry(item)
            .or_default()
            .outgoing += 1;
    }
    for j in start..chain_v.len() {
        let scope = Some(chain_v[j - 1].clone());
        let item = chain_v[j].clone();
        flows
            .entry(scope)
            .or_default()
            .entry(item)
            .or_default()
            .incoming += 1;
    }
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use p2a_schema::layout::LabelPosition;
    use p2a_schema::FlowDirection;

    use super::*;
    use crate::geometry::IntSize;
    use crate::metrics::LayoutMetrics;
    use crate::scene::overrides::{
        ParsedContainerOverride, ParsedEdgeOverride, ParsedNodeOverride,
    };
    use crate::scene::{SceneContainer, SceneEdge, SceneNode};

    fn mk_c(id: &str, p: Option<&str>) -> (String, SceneContainer) {
        let s = id.to_string();
        let c = SceneContainer {
            id: s.clone(),
            label: s.clone(),
            parent: p.map(str::to_string),
            depth: 0,
            has_icon: false,
            header_h: 24,
            header_min_w: 160,
            title_w: 80,
            collapsed: false,
            ov: ParsedContainerOverride::default(),
        };
        (s, c)
    }

    fn mk_n(id: &str, p: Option<&str>) -> (String, SceneNode) {
        let s = id.to_string();
        let n = SceneNode {
            id: s.clone(),
            parent: p.map(str::to_string),
            body_size: IntSize::new(64, 64),
            label_size: IntSize::ZERO,
            label_lines: Vec::new(),
            subtitle_lines: Vec::new(),
            label_position: LabelPosition::Bottom,
            footprint_size: IntSize::new(64, 64),
            body_offset_x: 0,
            body_offset_y: 0,
            label_offset_x: 0,
            label_offset_y: 0,
            ov: ParsedNodeOverride::default(),
        };
        (s, n)
    }

    fn mk_e(id: &str, u: &str, v: &str) -> (String, SceneEdge) {
        let s = id.to_string();
        let e = SceneEdge {
            id: s.clone(),
            from: u.into(),
            to: v.into(),
            effective_from: u.into(),
            effective_to: v.into(),
            label: None,
            label_lines: Vec::new(),
            label_size: IntSize::ZERO,
            label_truncated: false,
            ov: ParsedEdgeOverride::default(),
        };
        (s, e)
    }

    #[test]
    fn hierarchy_propagates_boundary_flows_across_scopes() {
        let c = [
            mk_c("aws", None),
            mk_c("reg", Some("aws")),
            mk_c("obs", Some("reg")),
            mk_c("orch", Some("reg")),
            mk_c("ext", None),
        ];
        let n = [
            mk_n("caller", None),
            mk_n("demo", Some("reg")),
            mk_n("logs", Some("obs")),
            mk_n("eb", Some("obs")),
            mk_n("fn", Some("orch")),
            mk_n("gh", Some("ext")),
        ];
        let e = [
            mk_e("e1", "caller", "demo"),
            mk_e("e2", "demo", "logs"),
            mk_e("e3", "eb", "fn"),
            mk_e("e4", "fn", "logs"),
            mk_e("e5", "fn", "logs"),
            mk_e("e6", "fn", "gh"),
        ];
        let scene = Scene {
            page_id: "p1".into(),
            direction: FlowDirection::Lr,
            grid: 8,
            metrics: LayoutMetrics::icon_defaults(),
            containers: c.into_iter().collect(),
            nodes: n.into_iter().collect(),
            edges: e.into_iter().collect(),
            annotations: BTreeMap::new(),
            hidden_ids: BTreeSet::new(),
        };
        let h = Hierarchy::build(&scene);
        assert!(h.boundary_flows(&None).is_none());
        let reg = h.boundary_flows(&Some("reg".into()));
        let bf = |in_c, out_c| {
            Some(BoundaryFlow {
                incoming: in_c,
                outgoing: out_c,
            })
        };
        assert_eq!(reg.and_then(|m| m.get("demo")).copied(), bf(1, 0));
        assert_eq!(reg.and_then(|m| m.get("orch")).copied(), bf(0, 1));
        assert_eq!(reg.and_then(|m| m.get("obs")).copied(), None);
        let obs = h.boundary_flows(&Some("obs".into()));
        assert_eq!(obs.and_then(|m| m.get("logs")).copied(), bf(3, 0));
        assert_eq!(obs.and_then(|m| m.get("eb")).copied(), bf(0, 1));
    }
}
