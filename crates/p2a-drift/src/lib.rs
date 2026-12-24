//! Pure SourceGraph normalization, multi-source drift diff, and approval-gated bi-directional sync (`p2a-drift`).
//!
//! Architectural invariants:
//! - 100% pure core Rust (zero OS, network, filesystem, or runtime dependencies).
//! - Default policy is `ManualApprovalMerge`; no source silently overwrites another.
//! - Presentation-only edits (`LayoutPatch`) NEVER generate IaC diffs.
//! - Resources missing from external scans are marked `stale_candidate`, NEVER auto-deleted.

pub mod diff;
pub mod error;
pub mod model;
pub mod normalize;
pub(crate) mod semantic_fields;
pub mod sync;
pub mod sync_source;

pub use diff::compare_diagram_with_source;
pub use error::{drift_error_codes, DriftError};
pub use model::{
    ArchitectureSourceKind, DiagramToIacProposal, DriftItem, DriftKind, DriftMatchSuggestion,
    DriftReport, FieldDiff, IacPatchOperation, NormalizedRelation, NormalizedResource, SourceGraph,
    SourceOfTruthPolicy, SourceProvenance, SourceToDiagramProposal,
};
pub use normalize::{normalize_document_to_source_graph, TRACKED_SEMANTIC_FIELDS};
pub use p2a_schema::patch::PatchActor;
pub use sync::propose_diagram_to_iac_patch;
pub use sync_source::propose_source_to_diagram_patch;
