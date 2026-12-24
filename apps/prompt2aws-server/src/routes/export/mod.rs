//! Architecture export, spec generation, and multipage bundle ZIP HTTP routes.

mod document;
mod export_bundle;
mod export_bundle_zip;
mod spec_export;

use axum::routing::post;
use axum::Router;

use crate::state::ServerState;

pub(super) fn router() -> Router<ServerState> {
    Router::new()
        .route(
            "/documents/{id}/export",
            post(document::export_document_handler),
        )
        .route(
            "/documents/{id}/spec/generate",
            post(spec_export::generate_spec_handler),
        )
        .route(
            "/documents/{id}/export-bundle",
            post(export_bundle::export_bundle_handler),
        )
}
