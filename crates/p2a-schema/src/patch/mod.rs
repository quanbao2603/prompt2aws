//! Atomic semantic (`TopologyPatch`) and geometry (`LayoutPatch`) patching with Edit Gate checks.

pub mod layout_apply;
pub mod topology_apply;
mod topology_ops;
pub mod types;

pub use layout_apply::apply_layout_patch;
pub use topology_apply::apply_topology_patch;
pub use types::{
    AnnotationChanges, ConflictKind, ContainerChanges, EdgeChanges, LayoutOperation, LayoutPatch,
    NodeChanges, PatchActor, PatchApplyOutcome, PatchConflict, PatchSource, Size2D,
    TopologyOperation, TopologyPatch, CURRENT_PATCH_VERSION,
};
