//! Document CRUD, replace, canvas commands, pages, and version history HTTP routes.

mod canvas_commands;
mod documents;
mod documents_replace;
mod pages;
mod versions;

use axum::routing::{get, patch, post};
use axum::Router;

use crate::state::ServerState;

pub(super) fn router() -> Router<ServerState> {
    Router::new()
        .route(
            "/documents",
            get(documents::list_documents_handler).post(documents::save_document_handler),
        )
        .route(
            "/documents/replace-preview",
            post(documents_replace::replace_preview_handler),
        )
        .route(
            "/documents/{id}/replace-commit",
            post(documents_replace::replace_commit_handler),
        )
        .route(
            "/documents/{id}",
            get(documents::get_document_handler).delete(documents::delete_document_handler),
        )
        .route(
            "/documents/{id}/delete-approval",
            post(documents::request_delete_approval_handler),
        )
        .route("/documents/{id}/pages", post(pages::add_page_handler))
        .route(
            "/documents/{id}/pages/{page_id}",
            patch(pages::rename_page_handler).delete(pages::delete_page_handler),
        )
        .route(
            "/documents/{id}/layout",
            get(documents::layout_document_handler),
        )
        .route(
            "/documents/{id}/layout-patch",
            post(documents::apply_layout_patch_handler),
        )
        .route(
            "/documents/{id}/topology-patch",
            post(documents::apply_topology_patch_handler),
        )
        .route(
            "/documents/{id}/commands/add-element",
            post(canvas_commands::add_element_command_handler),
        )
        .route(
            "/documents/{id}/commands/auto-layout",
            post(canvas_commands::auto_layout_command_handler),
        )
        .route(
            "/documents/{id}/commands/move-node-parent",
            post(canvas_commands::move_node_parent_command_handler),
        )
        .route(
            "/documents/{id}/commands/duplicate",
            post(canvas_commands::duplicate_elements_command_handler),
        )
        .route(
            "/documents/{id}/versions",
            get(versions::list_versions_handler),
        )
        .route(
            "/documents/{id}/versions/{vid}/diff",
            get(versions::version_diff_handler),
        )
        .route(
            "/documents/{id}/versions/{vid}/restore",
            post(versions::restore_version_handler),
        )
        .route(
            "/documents/{id}/undo",
            post(versions::undo_document_handler),
        )
        .route(
            "/documents/{id}/redo",
            post(versions::redo_document_handler),
        )
}
