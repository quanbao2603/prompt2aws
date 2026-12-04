use std::collections::{BTreeMap, BTreeSet, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::canonical::{fingerprint_full, fingerprint_topology};
use crate::error::{error_codes, SchemaError, ValidationReport};
use crate::layout::{
    AnnotationLayoutOverride, ContainerLayoutOverride, EdgeLayoutOverride, LabelPosition, Layer,
    LayoutTheme, NodeLayoutOverride, Point2D, PortAnchor,
};
use crate::model::{
    Annotation, AnnotationKind, ArchitectureDocument, AwsResourceRef, BorderStyle, CatalogRef,
    Container, ContainerIacSlot, ContainerKind, Edge, EdgeDirection, EdgeRelation,
    EdgeSemanticStyle, EdgeSimAction, IconRef, Node, NodeIacSlot, NodeKind, NodePricingSlot,
    NodeSimProfile,
};
use crate::validation::validate_document;

pub const CURRENT_PATCH_VERSION: u32 = 1;

/// Origin actor for auditability (AGENTS.md §10 distinguishes `mcp-agent:<client>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatchActor {
    User,
    Ai,
    Canvas,
    Cli,
    McpAgent(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchSource {
    pub actor: PatchActor,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,

    pub request_id: String,
}

fn default_topology_patch_kind() -> String {
    "topology".to_string()
}

fn default_layout_patch_kind() -> String {
    "layout".to_string()
}

fn default_patch_version() -> u32 {
    CURRENT_PATCH_VERSION
}

/// Semantic-only atomic patch. Cannot express coordinates, waypoints, ports, or raw XML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TopologyPatch {
    #[serde(default = "default_topology_patch_kind")]
    pub patch_kind: String,

    #[serde(default = "default_patch_version")]
    pub patch_version: u32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_revision: Option<u64>,

    pub target_page_id: String,
    pub base_topology_fingerprint: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_full_fingerprint: Option<String>,

    pub summary: String,
    pub source: PatchSource,
    pub operations: Vec<TopologyOperation>,
}

/// Semantic topology operations (no geometry/layout fields permitted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TopologyOperation {
    AddContainer {
        container: Container,
    },
    UpdateContainer {
        id: String,
        changes: ContainerChanges,
    },
    DeleteContainer {
        id: String,
        #[serde(default)]
        cascade: bool,
    },
    AddNode {
        node: Node,
    },
    UpdateNode {
        id: String,
        changes: NodeChanges,
    },
    DeleteNode {
        id: String,
        #[serde(default)]
        cascade: bool,
    },
    MoveNodeParent {
        id: String,
        parent: Option<String>,
    },
    AddEdge {
        edge: Edge,
    },
    UpdateEdge {
        id: String,
        changes: EdgeChanges,
    },
    DeleteEdge {
        id: String,
    },
    AddAnnotation {
        annotation: Annotation,
    },
    UpdateAnnotation {
        id: String,
        changes: AnnotationChanges,
    },
    DeleteAnnotation {
        id: String,
    },
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ContainerKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon_ref: Option<Option<IconRef>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub border_style: Option<Option<BorderStyle>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac: Option<Option<ContainerIacSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub aws_ref: Option<Option<AwsResourceRef>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<NodeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub catalog_ref: Option<Option<CatalogRef>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon_ref: Option<Option<IconRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac: Option<Option<NodeIacSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub pricing: Option<Option<NodePricingSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub simulation: Option<Option<NodeSimProfile>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub aws_ref: Option<Option<AwsResourceRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_data: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EdgeChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub label: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<EdgeDirection>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub relation: Option<Option<EdgeRelation>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub style: Option<Option<EdgeSemanticStyle>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac_dependency: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub simulation_action: Option<Option<EdgeSimAction>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnnotationChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AnnotationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub attach_to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
}

/// Geometry-only atomic patch emitted by canvas drag/resize or explicit layout commands.
/// Cannot mutate semantic topology fields (`service`, `kind`, `parent`, `relation`, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutPatch {
    #[serde(default = "default_layout_patch_kind")]
    pub patch_kind: String,

    #[serde(default = "default_patch_version")]
    pub patch_version: u32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_revision: Option<u64>,

    pub target_page_id: String,
    pub base_full_fingerprint: String,
    pub source: PatchSource,
    pub operations: Vec<LayoutOperation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Size2D {
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutOperation {
    PinContainer {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collapsed: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    UnpinContainer {
        id: String,
    },
    PinNode {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label_position: Option<LabelPosition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    UnpinNode {
        id: String,
    },
    SetEdgeRoute {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_port: Option<PortAnchor>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_port: Option<PortAnchor>,
        #[serde(default)]
        waypoints: Vec<Point2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label_offset: Option<Point2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    PinAnnotation {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    SetTheme {
        theme: LayoutTheme,
    },
    UpsertLayer {
        layer: Layer,
    },
    DeleteLayer {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    TopologyStale,
    FullDocumentStale,
    RequiresApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchConflict {
    pub kind: ConflictKind,
    pub code: String,
    pub message: String,
    pub expected_fingerprint: Option<String>,
    pub current_fingerprint: Option<String>,
    pub affected_ids: Vec<String>,
}

/// Outcome of an atomic patch attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PatchApplyOutcome {
    Applied {
        document: Box<ArchitectureDocument>,
        validation: ValidationReport,
        topology_fingerprint: String,
        full_fingerprint: String,
    },
    Conflict {
        conflict: PatchConflict,
    },
}

/// Atomically applies a `TopologyPatch` to a document.
///
/// Guarantees:
/// - Edit Gate checks `base_topology_fingerprint` (and `base_full_fingerprint` if supplied).
/// - User `layout_overrides` are preserved verbatim when only layout changed since the prompt began.
/// - Deleting containers/nodes with dependent children or edges requires `cascade: true`, otherwise returns `RequiresApproval`.
/// - All-or-nothing: any invalid operation or post-patch validation error leaves the original document untouched.
pub fn apply_topology_patch(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
) -> Result<PatchApplyOutcome, SchemaError> {
    if patch.patch_kind != "topology" {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!(
                "expected patch_kind 'topology', found '{}'",
                patch.patch_kind
            ),
        });
    }
    if patch.patch_version != CURRENT_PATCH_VERSION {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("unsupported patch_version {}", patch.patch_version),
        });
    }

    let current_topo_fp = fingerprint_topology(doc)?;
    if current_topo_fp != patch.base_topology_fingerprint {
        return Ok(PatchApplyOutcome::Conflict {
            conflict: PatchConflict {
                kind: ConflictKind::TopologyStale,
                code: error_codes::PATCH_CONFLICT_TOPOLOGY.to_string(),
                message: "document topology changed since base_topology_fingerprint; rebase, merge, or cancel".to_string(),
                expected_fingerprint: Some(patch.base_topology_fingerprint.clone()),
                current_fingerprint: Some(current_topo_fp),
                affected_ids: Vec::new(),
            },
        });
    }

    if let Some(expected_full) = &patch.base_full_fingerprint {
        let current_full_fp = fingerprint_full(doc)?;
        if &current_full_fp != expected_full {
            return Ok(PatchApplyOutcome::Conflict {
                conflict: PatchConflict {
                    kind: ConflictKind::FullDocumentStale,
                    code: error_codes::PATCH_CONFLICT_FULL.to_string(),
                    message: "document changed since base_full_fingerprint".to_string(),
                    expected_fingerprint: Some(expected_full.clone()),
                    current_fingerprint: Some(current_full_fp),
                    affected_ids: Vec::new(),
                },
            });
        }
    }

    let mut candidate = doc.clone();
    let page = candidate
        .pages
        .iter_mut()
        .find(|p| p.id == patch.target_page_id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_TARGET_PAGE_NOT_FOUND,
            message: format!("target page '{}' not found", patch.target_page_id),
        })?;

    for op in &patch.operations {
        match op {
            TopologyOperation::AddContainer { container } => {
                if page
                    .topology
                    .containers
                    .iter()
                    .any(|c| c.id == container.id)
                {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::DUPLICATE_ID,
                        message: format!("container '{}' already exists", container.id),
                    });
                }
                page.topology.containers.push(container.clone());
            }
            TopologyOperation::UpdateContainer { id, changes } => {
                let target = page
                    .topology
                    .containers
                    .iter_mut()
                    .find(|c| c.id == *id)
                    .ok_or_else(|| SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("container '{id}' not found"),
                    })?;
                if let Some(v) = &changes.kind {
                    target.kind = v.clone();
                }
                if let Some(v) = &changes.label {
                    target.label = v.clone();
                }
                if let Some(v) = &changes.subtitle {
                    target.subtitle = v.clone();
                }
                if let Some(v) = &changes.parent {
                    target.parent = v.clone();
                }
                if let Some(v) = &changes.icon_ref {
                    target.icon_ref = v.clone();
                }
                if let Some(v) = &changes.border_style {
                    target.border_style = *v;
                }
                if let Some(v) = &changes.metadata {
                    target.metadata = v.clone();
                }
                if let Some(v) = &changes.iac {
                    target.iac = v.clone();
                }
                if let Some(v) = &changes.aws_ref {
                    target.aws_ref = v.clone();
                }
            }
            TopologyOperation::DeleteContainer { id, cascade } => {
                if !page.topology.containers.iter().any(|c| c.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("container '{id}' not found"),
                    });
                }
                let descendants = collect_container_descendants(&page.topology, id);
                let attached_edges: Vec<String> = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| descendants.contains(&e.from) || descendants.contains(&e.to))
                    .map(|e| e.id.clone())
                    .collect();
                let has_dependents = descendants.len() > 1 || !attached_edges.is_empty();
                if has_dependents && !*cascade {
                    let mut affected: Vec<String> = descendants
                        .into_iter()
                        .filter(|x| x != id)
                        .chain(attached_edges)
                        .collect();
                    affected.sort();
                    return Ok(PatchApplyOutcome::Conflict {
                        conflict: PatchConflict {
                            kind: ConflictKind::RequiresApproval,
                            code: error_codes::PATCH_REQUIRES_APPROVAL.to_string(),
                            message: format!(
                                "deleting container '{id}' affects dependent children/edges; set cascade=true with approval"
                            ),
                            expected_fingerprint: None,
                            current_fingerprint: Some(current_topo_fp),
                            affected_ids: affected,
                        },
                    });
                }
                let removed_node_ids: BTreeSet<String> = page
                    .topology
                    .nodes
                    .iter()
                    .filter(|n| descendants.contains(&n.id))
                    .map(|n| n.id.clone())
                    .collect();
                let removed_edge_ids: BTreeSet<String> = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| descendants.contains(&e.from) || descendants.contains(&e.to))
                    .map(|e| e.id.clone())
                    .collect();
                page.topology
                    .containers
                    .retain(|c| !descendants.contains(&c.id));
                page.topology.nodes.retain(|n| !descendants.contains(&n.id));
                page.topology
                    .edges
                    .retain(|e| !descendants.contains(&e.from) && !descendants.contains(&e.to));
                page.topology.annotations.retain(|a| {
                    !a.parent.as_ref().is_some_and(|p| descendants.contains(p))
                        && !a
                            .attach_to
                            .as_ref()
                            .is_some_and(|t| descendants.contains(t))
                });
                page.layout_overrides
                    .containers
                    .retain(|cid, _| !descendants.contains(cid));
                page.layout_overrides
                    .nodes
                    .retain(|nid, _| !removed_node_ids.contains(nid));
                page.layout_overrides
                    .edges
                    .retain(|eid, _| !removed_edge_ids.contains(eid));
            }
            TopologyOperation::AddNode { node } => {
                if page.topology.nodes.iter().any(|n| n.id == node.id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::DUPLICATE_ID,
                        message: format!("node '{}' already exists", node.id),
                    });
                }
                page.topology.nodes.push(node.clone());
            }
            TopologyOperation::UpdateNode { id, changes } => {
                let target = page
                    .topology
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == *id)
                    .ok_or_else(|| SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("node '{id}' not found"),
                    })?;
                if let Some(v) = &changes.kind {
                    target.kind = v.clone();
                }
                if let Some(v) = &changes.label {
                    target.label = v.clone();
                }
                if let Some(v) = &changes.subtitle {
                    target.subtitle = v.clone();
                }
                if let Some(v) = &changes.parent {
                    target.parent = v.clone();
                }
                if let Some(v) = &changes.catalog_ref {
                    target.catalog_ref = v.clone();
                }
                if let Some(v) = &changes.icon_ref {
                    target.icon_ref = v.clone();
                }
                if let Some(v) = &changes.metadata {
                    target.metadata = v.clone();
                }
                if let Some(v) = &changes.iac {
                    target.iac = v.clone();
                }
                if let Some(v) = &changes.pricing {
                    target.pricing = v.clone();
                }
                if let Some(v) = &changes.simulation {
                    target.simulation = v.clone();
                }
                if let Some(v) = &changes.aws_ref {
                    target.aws_ref = v.clone();
                }
                if let Some(v) = &changes.custom_data {
                    target.custom_data = v.clone();
                }
            }
            TopologyOperation::DeleteNode { id, cascade } => {
                if !page.topology.nodes.iter().any(|n| n.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("node '{id}' not found"),
                    });
                }
                let attached_edges: Vec<String> = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| e.from == *id || e.to == *id)
                    .map(|e| e.id.clone())
                    .collect();
                if !attached_edges.is_empty() && !*cascade {
                    return Ok(PatchApplyOutcome::Conflict {
                        conflict: PatchConflict {
                            kind: ConflictKind::RequiresApproval,
                            code: error_codes::PATCH_REQUIRES_APPROVAL.to_string(),
                            message: format!(
                                "deleting node '{id}' affects connected edge(s); set cascade=true with approval"
                            ),
                            expected_fingerprint: None,
                            current_fingerprint: Some(current_topo_fp),
                            affected_ids: attached_edges,
                        },
                    });
                }
                let removed_edge_ids: BTreeSet<String> = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| e.from == *id || e.to == *id)
                    .map(|e| e.id.clone())
                    .collect();
                page.topology.nodes.retain(|n| n.id != *id);
                page.topology.edges.retain(|e| e.from != *id && e.to != *id);
                page.topology
                    .annotations
                    .retain(|a| a.attach_to.as_deref() != Some(id.as_str()));
                page.layout_overrides.nodes.remove(id);
                page.layout_overrides
                    .edges
                    .retain(|eid, _| !removed_edge_ids.contains(eid));
            }
            TopologyOperation::MoveNodeParent { id, parent } => {
                let target = page
                    .topology
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == *id)
                    .ok_or_else(|| SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("node '{id}' not found"),
                    })?;
                target.parent = parent.clone();
            }
            TopologyOperation::AddEdge { edge } => {
                if page.topology.edges.iter().any(|e| e.id == edge.id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::DUPLICATE_ID,
                        message: format!("edge '{}' already exists", edge.id),
                    });
                }
                page.topology.edges.push(edge.clone());
            }
            TopologyOperation::UpdateEdge { id, changes } => {
                let target = page
                    .topology
                    .edges
                    .iter_mut()
                    .find(|e| e.id == *id)
                    .ok_or_else(|| SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("edge '{id}' not found"),
                    })?;
                if let Some(v) = &changes.from {
                    target.from = v.clone();
                }
                if let Some(v) = &changes.to {
                    target.to = v.clone();
                }
                if let Some(v) = &changes.label {
                    target.label = v.clone();
                }
                if let Some(v) = changes.direction {
                    target.direction = v;
                }
                if let Some(v) = &changes.relation {
                    target.relation = *v;
                }
                if let Some(v) = &changes.style {
                    target.style = v.clone();
                }
                if let Some(v) = &changes.iac_dependency {
                    target.iac_dependency = *v;
                }
                if let Some(v) = &changes.simulation_action {
                    target.simulation_action = v.clone();
                }
            }
            TopologyOperation::DeleteEdge { id } => {
                let before = page.topology.edges.len();
                page.topology.edges.retain(|e| e.id != *id);
                if page.topology.edges.len() == before {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("edge '{id}' not found"),
                    });
                }
            }
            TopologyOperation::AddAnnotation { annotation } => {
                if page
                    .topology
                    .annotations
                    .iter()
                    .any(|a| a.id == annotation.id)
                {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::DUPLICATE_ID,
                        message: format!("annotation '{}' already exists", annotation.id),
                    });
                }
                page.topology.annotations.push(annotation.clone());
            }
            TopologyOperation::UpdateAnnotation { id, changes } => {
                let target = page
                    .topology
                    .annotations
                    .iter_mut()
                    .find(|a| a.id == *id)
                    .ok_or_else(|| SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("annotation '{id}' not found"),
                    })?;
                if let Some(v) = changes.kind {
                    target.kind = v;
                }
                if let Some(v) = &changes.text {
                    target.text = v.clone();
                }
                if let Some(v) = &changes.attach_to {
                    target.attach_to = v.clone();
                }
                if let Some(v) = &changes.parent {
                    target.parent = v.clone();
                }
            }
            TopologyOperation::DeleteAnnotation { id } => {
                let before = page.topology.annotations.len();
                page.topology.annotations.retain(|a| a.id != *id);
                if page.topology.annotations.len() == before {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("annotation '{id}' not found"),
                    });
                }
            }
        }
    }

    let report = validate_document(&candidate);
    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }

    candidate.document_revision = candidate.document_revision.saturating_add(1);
    let topo_fp = fingerprint_topology(&candidate)?;
    let full_fp = fingerprint_full(&candidate)?;

    Ok(PatchApplyOutcome::Applied {
        document: Box::new(candidate),
        validation: report,
        topology_fingerprint: topo_fp,
        full_fingerprint: full_fp,
    })
}

/// Atomically applies a `LayoutPatch` to a document.
/// Never modifies semantic `topology` and requires `base_full_fingerprint` to match.
pub fn apply_layout_patch(
    doc: &ArchitectureDocument,
    patch: &LayoutPatch,
) -> Result<PatchApplyOutcome, SchemaError> {
    if patch.patch_kind != "layout" {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("expected patch_kind 'layout', found '{}'", patch.patch_kind),
        });
    }
    if patch.patch_version != CURRENT_PATCH_VERSION {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("unsupported patch_version {}", patch.patch_version),
        });
    }

    let current_full_fp = fingerprint_full(doc)?;
    if current_full_fp != patch.base_full_fingerprint {
        return Ok(PatchApplyOutcome::Conflict {
            conflict: PatchConflict {
                kind: ConflictKind::FullDocumentStale,
                code: error_codes::PATCH_CONFLICT_FULL.to_string(),
                message: "document changed since base_full_fingerprint; layout patch cannot apply to stale geometry".to_string(),
                expected_fingerprint: Some(patch.base_full_fingerprint.clone()),
                current_fingerprint: Some(current_full_fp),
                affected_ids: Vec::new(),
            },
        });
    }

    let mut candidate = doc.clone();
    let page = candidate
        .pages
        .iter_mut()
        .find(|p| p.id == patch.target_page_id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_TARGET_PAGE_NOT_FOUND,
            message: format!("target page '{}' not found", patch.target_page_id),
        })?;

    for op in &patch.operations {
        match op {
            LayoutOperation::PinContainer {
                id,
                position,
                size,
                locked,
                collapsed,
                layer_id,
            } => {
                if !page.topology.containers.iter().any(|c| c.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("container '{id}' does not exist in topology"),
                    });
                }
                let entry = page
                    .layout_overrides
                    .containers
                    .entry(id.clone())
                    .or_insert_with(ContainerLayoutOverride::default);
                entry.x = Some(position.x);
                entry.y = Some(position.y);
                if let Some(sz) = size {
                    entry.w = Some(sz.w);
                    entry.h = Some(sz.h);
                }
                entry.pinned = true;
                if let Some(l) = locked {
                    entry.locked = *l;
                }
                if let Some(c) = collapsed {
                    entry.collapsed = *c;
                }
                if let Some(layer) = layer_id {
                    entry.layer_id = Some(layer.clone());
                }
            }
            LayoutOperation::UnpinContainer { id } => {
                let should_remove =
                    if let Some(entry) = page.layout_overrides.containers.get_mut(id) {
                        entry.pinned = false;
                        entry.x = None;
                        entry.y = None;
                        !entry.locked
                            && !entry.collapsed
                            && entry.w.is_none()
                            && entry.h.is_none()
                            && entry.direction.is_none()
                            && entry.layer_id.is_none()
                    } else {
                        false
                    };
                if should_remove {
                    page.layout_overrides.containers.remove(id);
                }
            }
            LayoutOperation::PinNode {
                id,
                position,
                size,
                label_position,
                layer_id,
            } => {
                if !page.topology.nodes.iter().any(|n| n.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("node '{id}' does not exist in topology"),
                    });
                }
                let entry = page
                    .layout_overrides
                    .nodes
                    .entry(id.clone())
                    .or_insert_with(NodeLayoutOverride::default);
                entry.x = Some(position.x);
                entry.y = Some(position.y);
                if let Some(sz) = size {
                    entry.w = Some(sz.w);
                    entry.h = Some(sz.h);
                }
                entry.pinned = true;
                if let Some(lp) = label_position {
                    entry.label_position = Some(*lp);
                }
                if let Some(layer) = layer_id {
                    entry.layer_id = Some(layer.clone());
                }
            }
            LayoutOperation::UnpinNode { id } => {
                let should_remove = if let Some(entry) = page.layout_overrides.nodes.get_mut(id) {
                    entry.pinned = false;
                    entry.x = None;
                    entry.y = None;
                    entry.w.is_none()
                        && entry.h.is_none()
                        && entry.label_position.is_none()
                        && entry.layer_id.is_none()
                } else {
                    false
                };
                if should_remove {
                    page.layout_overrides.nodes.remove(id);
                }
            }
            LayoutOperation::SetEdgeRoute {
                id,
                source_port,
                target_port,
                waypoints,
                label_offset,
                color,
            } => {
                if !page.topology.edges.iter().any(|e| e.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("edge '{id}' does not exist in topology"),
                    });
                }
                page.layout_overrides.edges.insert(
                    id.clone(),
                    EdgeLayoutOverride {
                        source_port: *source_port,
                        target_port: *target_port,
                        waypoints: waypoints.clone(),
                        label_offset: *label_offset,
                        color: color.clone(),
                    },
                );
            }
            LayoutOperation::PinAnnotation {
                id,
                position,
                size,
                layer_id,
            } => {
                if !page.topology.annotations.iter().any(|a| a.id == *id) {
                    return Err(SchemaError::PatchRejected {
                        code: error_codes::PATCH_INVALID_OPERATION,
                        message: format!("annotation '{id}' does not exist in topology"),
                    });
                }
                let entry = page
                    .layout_overrides
                    .annotations
                    .entry(id.clone())
                    .or_insert_with(AnnotationLayoutOverride::default);
                entry.x = Some(position.x);
                entry.y = Some(position.y);
                if let Some(sz) = size {
                    entry.w = Some(sz.w);
                    entry.h = Some(sz.h);
                }
                entry.pinned = true;
                if let Some(layer) = layer_id {
                    entry.layer_id = Some(layer.clone());
                }
            }
            LayoutOperation::SetTheme { theme } => {
                page.layout_overrides.theme = Some(theme.clone());
            }
            LayoutOperation::UpsertLayer { layer } => {
                if let Some(existing) = page
                    .layout_overrides
                    .layers
                    .iter_mut()
                    .find(|l| l.id == layer.id)
                {
                    *existing = layer.clone();
                } else {
                    page.layout_overrides.layers.push(layer.clone());
                }
            }
            LayoutOperation::DeleteLayer { id } => {
                page.layout_overrides.layers.retain(|l| l.id != *id);
            }
        }
    }

    let report = validate_document(&candidate);
    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }

    candidate.document_revision = candidate.document_revision.saturating_add(1);
    let topo_fp = fingerprint_topology(&candidate)?;
    let full_fp = fingerprint_full(&candidate)?;

    Ok(PatchApplyOutcome::Applied {
        document: Box::new(candidate),
        validation: report,
        topology_fingerprint: topo_fp,
        full_fingerprint: full_fp,
    })
}

fn collect_container_descendants(
    topology: &crate::model::Topology,
    root_container_id: &str,
) -> HashSet<String> {
    let mut result = HashSet::new();
    result.insert(root_container_id.to_string());

    let mut changed = true;
    while changed {
        changed = false;
        for c in &topology.containers {
            if let Some(parent) = &c.parent {
                if result.contains(parent) && result.insert(c.id.clone()) {
                    changed = true;
                }
            }
        }
    }

    for n in &topology.nodes {
        if let Some(parent) = &n.parent {
            if result.contains(parent) {
                result.insert(n.id.clone());
            }
        }
    }

    result
}
