//! Immutable version history snapshots, restore, runtime diff, and logical Undo/Redo (`S2-3`, `WLP-7`).

pub(crate) mod snapshots;
pub(crate) mod undo_redo;
pub(crate) mod version_diff;

pub use undo_redo::UndoRedoResult;
pub use version_diff::{PageVersionDiff, VersionDiffBundle, VersionDiffSummary};
