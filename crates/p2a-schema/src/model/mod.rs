//! Canonical architecture document and semantic topology data model.

pub mod document;
pub mod slots;
pub mod topology;

pub use document::{
    default_flow_direction, default_schema_version, default_spec_revision, ArchitectureDocument,
    ArchitecturePage, AwsRefSource, AwsResourceRef, AwsScope, CatalogEntryKind, CatalogRef,
    CatalogSnapshotRef, DocumentMeta, FlowDirection, IconRef, Topology,
};
pub use slots::{
    ContainerIacSlot, EdgeSimAction, EdgeSimActionType, NodeIacSlot, NodePricingSlot,
    NodeSimProfile, SimEndpoint,
};
pub use topology::{
    default_edge_direction, default_node_kind, Annotation, AnnotationKind, BorderStyle, Container,
    ContainerKind, Edge, EdgeDirection, EdgeEmphasis, EdgeRelation, EdgeSemanticStyle, Node,
    NodeKind,
};
