//! AWS service/icon catalog search, official icon sync, and sanitized SVG icon asset routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_application::ApplicationError;
use p2a_ports::PortErrorCategory;

use crate::dto::{ApiError, CatalogSearchQuery, API_CONTRACT_VERSION};
use crate::routes::{server_join_error, CancelOnDrop};
use crate::state::ServerState;

pub async fn catalog_search_handler(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<CatalogSearchQuery>,
) -> Json<serde_json::Value> {
    let limit = query.limit.unwrap_or(28).clamp(1, 1000);
    let catalog = state.services.catalog.snapshot();
    let hits = state.services.catalog.search_or_browse(&query.q, limit);
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "asset_mode": catalog.asset_mode().as_str(),
        "total_icons": catalog.catalog().icons.len(),
        "release_date": catalog.catalog().source.release_date,
        "content_hash": catalog.catalog().content_hash,
        "results": hits
    }))
}

/// `GET /api/v1/catalog/metadata` — Authoritative AWS container hierarchy, curated service
/// metadata (`description`, `short_label`, `semantic_tags`), quick-connect slugs, and built-in
/// container presets (`P0-8`, `P3-1`).
pub async fn catalog_metadata_handler(
    State(state): State<Arc<ServerState>>,
) -> Json<serde_json::Value> {
    let meta = state.services.catalog.metadata();
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "container_allowed_parents": meta.container_allowed_parents,
        "services": meta.services,
        "quick_connect_slugs": meta.quick_connect_slugs,
        "builtin_containers": meta.builtin_containers
    }))
}

pub async fn catalog_sync_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let summary =
        tokio::task::spawn_blocking(move || services.catalog.sync_official_icons(cancel.as_ref()))
            .await
            .map_err(server_join_error)?
            .map_err(|err| match err {
                ApplicationError::Port(pe) if pe.category == PortErrorCategory::Network => {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "CATALOG_SYNC_FAILED",
                        pe.message,
                        true,
                    )
                }
                other => ApiError::from_app(other),
            })?;

    state.emit_event(
        "catalog_synced",
        serde_json::json!({
            "asset_mode": summary.asset_mode,
            "total_icons": summary.total_icons,
            "release_date": summary.release_date,
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "sync": summary
    })))
}

pub async fn catalog_icon_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(asset_path): AxumPath<String>,
) -> Response {
    let services = Arc::clone(&state.services);
    let resolved =
        tokio::task::spawn_blocking(move || services.catalog.resolve_icon_svg(&asset_path)).await;

    match resolved {
        Ok(Ok(Some(svg))) => (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "private, max-age=86400"),
            ],
            svg,
        )
            .into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "ICON_NOT_FOUND",
            "icon asset not found in local catalog cache",
            false,
        )
        .into_response(),
        Ok(Err(ApplicationError::Port(pe))) if pe.category == PortErrorCategory::PolicyDenied => {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "SECURITY_PATH_TRAVERSAL",
                "invalid icon asset path",
                false,
            )
            .into_response()
        }
        Ok(Err(err)) => ApiError::from_app(err).into_response(),
        Err(err) => server_join_error(err).into_response(),
    }
}
