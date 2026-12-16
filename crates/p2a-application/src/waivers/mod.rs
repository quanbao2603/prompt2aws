//! Pure waiver parsing, workspace-bounded CRUD lifecycle, expiry validation, and audit trail (`S2-7`).

pub mod models;
mod queries;
pub mod rules;
pub mod service;

pub use models::{
    ConfiguredWaiverCreateRequest, CreateWaiverRequest, RemoveWaiverRequest, UpdateWaiverRequest,
    WaiverEvaluationOutcome, WaiverMutationOutcome, WorkspaceWaiverSnapshot,
    DEFAULT_WAIVERS_REL_PATH,
};
pub use rules::*;
pub use service::WaiverService;
