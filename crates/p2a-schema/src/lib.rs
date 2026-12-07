//! Canonical semantic architecture schema (`p2a-schema` v1, revision 1.2).
//!
//! Domain-core crate with zero UI, network, database, or cloud SDK dependencies,
//! suitable for native binaries and WebAssembly targets alike.

pub mod canonical;
pub mod catalog;
pub mod error;
pub mod json_schema;
pub mod layout;
pub mod migration;
pub mod model;
pub mod patch;
pub mod profiles;
pub mod projection;
pub mod validation;
pub mod wire;

/// Current canonical schema version supported by `p2a-schema`.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Current specification revision matching `documents/schema/schema-dsl-spec.md`.
pub const CURRENT_SPEC_REVISION: &str = "1.2";

pub use canonical::{
    canonicalize_document, fingerprint_full, fingerprint_layout, fingerprint_topology,
    to_canonical_json, to_canonical_yaml,
};
pub use catalog::{
    is_aws_catalog_id, is_legacy_aws_catalog_id, CatalogServiceMetadata, AWS_CATALOG_ID,
    LEGACY_AWS_CATALOG_IDS,
};
pub use error::{error_codes, SchemaError, Severity, ValidationIssue, ValidationReport};
pub use migration::{
    check_document_limits, parse_and_validate_json, parse_and_validate_yaml, parse_json,
    parse_json_with_limits, parse_json_with_report, parse_yaml, parse_yaml_with_limits,
    parse_yaml_with_report, DocumentLimits, MigrationReport, MAX_AI_PAGE_DESCRIPTION_BYTES,
    MAX_DOCUMENT_DESCRIPTION_BYTES, MAX_EDGE_DESCRIPTION_BYTES,
};
pub use model::{
    Annotation, AnnotationKind, ArchitectureDocument, ArchitecturePage, AwsRefSource,
    AwsResourceRef, AwsScope, BorderStyle, CatalogEntryKind, CatalogRef, CatalogSnapshotRef,
    Container, ContainerIacSlot, ContainerKind, DocumentMeta, Edge, EdgeDirection, EdgeEmphasis,
    EdgeRelation, EdgeSemanticStyle, EdgeSimAction, EdgeSimActionType, FlowDirection, IconRef,
    Node, NodeIacSlot, NodeKind, NodePricingSlot, NodeSimProfile, SimEndpoint, Topology,
};
pub use patch::{
    apply_layout_patch, apply_topology_patch, ConflictKind, LayoutOperation, LayoutPatch,
    PatchActor, PatchApplyOutcome, PatchConflict, PatchSource, Size2D, TopologyOperation,
    TopologyPatch,
};
pub use validation::{is_valid_stable_id, validate_document};
pub use wire::{
    build_ai_wire_request, parse_ai_wire_response, AiSelection, AiWireRequest, CatalogHint,
};
