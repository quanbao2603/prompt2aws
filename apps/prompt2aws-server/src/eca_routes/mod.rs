//! Executable Cloud Architecture (`ECA-7`) `/api/v1` endpoints split cleanly per concern (`Gate 9`).
//!
//! - `GET  /api/v1/documents/{id}/review` (`review.rs`)
//! - `POST /api/v1/documents/{id}/review/autofix-preview` (`autofix.rs`)
//! - `POST /api/v1/documents/{id}/iac/validate` (`drift.rs`)
//! - `POST /api/v1/documents/{id}/drift/compare` (`drift.rs`)
//! - `POST /api/v1/documents/{id}/drift/preview-diagram` (`review.rs`)
//! - `GET/POST/PUT/DELETE /api/v1/workspace/waivers*` (`waivers.rs`)
//! - `POST /api/v1/import/iac-preview` (re-exported from `crate::eca_import`)

pub mod autofix;
pub mod drift;
pub mod review;
pub mod waivers;

pub use crate::eca_import::import_iac_preview_handler;
pub use autofix::review_autofix_preview_handler;
pub use drift::{drift_compare_handler, validate_document_iac_handler};
pub use review::{preview_drift_diagram_handler, review_document_handler, ReviewRouteQuery};
pub use waivers::{
    create_workspace_waiver_handler, delete_workspace_waiver_handler,
    list_workspace_waivers_handler, update_workspace_waiver_handler,
};

/// Mountable `/workspace/waivers*` and `/documents/{id}/drift/preview-diagram` routes (`W-P2-1`, `W-P2-3`).
pub fn waiver_routes() -> axum::Router<std::sync::Arc<crate::state::ServerState>> {
    waivers::waiver_routes().route(
        "/documents/{id}/drift/preview-diagram",
        axum::routing::post(preview_drift_diagram_handler),
    )
}
