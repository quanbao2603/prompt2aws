//! Executable Cloud Architecture (`ECA-7`) `/api/v1` endpoints split cleanly per concern (`Gate 9`).
//!
//! - `GET  /api/v1/documents/{id}/review` (`review.rs`, read-only)
//! - `POST /api/v1/documents/{id}/review/runs` (`review.rs`, persists deduped review run)
//! - `POST /api/v1/documents/{id}/review/autofix-preview` (`autofix.rs`)
//! - `POST /api/v1/documents/{id}/iac/validate` (`drift.rs`)
//! - `POST /api/v1/documents/{id}/drift/compare` (`drift.rs`)
//! - `POST /api/v1/documents/{id}/drift/preview-diagram` (`drift.rs`)
//! - `GET/POST/PUT/DELETE /api/v1/workspace/waivers*` (`waivers.rs`)
//! - `POST /api/v1/import/iac-preview` (`import_iac.rs`)

mod autofix;
mod drift;
mod import_iac;
mod review;
mod waivers;

use axum::routing::{get, post};
use axum::Router;

use crate::state::ServerState;

pub(crate) fn api_routes() -> Router<ServerState> {
    Router::new()
        .route(
            "/governance/aws-workloads",
            get(review::list_aws_workloads_handler),
        )
        .route(
            "/import/iac-preview",
            post(import_iac::import_iac_preview_handler),
        )
        .route(
            "/documents/{id}/review",
            get(review::review_document_handler),
        )
        .route(
            "/documents/{id}/review/aws-live",
            post(review::review_document_aws_live_handler),
        )
        .route(
            "/documents/{id}/review/runs",
            post(review::create_review_run_handler),
        )
        .route(
            "/documents/{id}/review/autofix-preview",
            post(autofix::review_autofix_preview_handler),
        )
        .route(
            "/documents/{id}/iac/validate",
            post(drift::validate_document_iac_handler),
        )
}

/// Mountable `/workspace/waivers*` routes (`W-P2-1`).
pub fn waiver_routes() -> Router<ServerState> {
    waivers::waiver_routes()
}

/// Mountable `/documents/{id}/drift/*` routes (`W-P0-5`, `W-P2-3`, `S4-1`).
pub fn drift_routes() -> Router<ServerState> {
    drift::drift_routes()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use p2a_infrastructure::AppContainer;
    use tower::ServiceExt as _;

    use super::{drift_routes, waiver_routes};
    use crate::state::ServerState;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn drift_preview_diagram_lives_in_drift_routes_not_waiver_routes() -> TestResult {
        let dir = std::env::temp_dir().join(format!("p2a_eca_routes_ut_{}", std::process::id()));
        let container = AppContainer::in_memory_with_workspace(&dir)?;
        let token = "unit-test-session-token".to_string();
        let state = ServerState::build(container.services(), token.clone(), None);

        let waivers_app = waiver_routes().with_state(state.clone());
        let drifts_app = drift_routes().with_state(state.clone());
        let full_app = crate::build_router(state);

        // 1. waiver_routes() must NOT mount drift endpoints (unmatched 404).
        let waiver_drift_preview = waivers_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/documents/doc-1/drift/preview-diagram")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(waiver_drift_preview.status(), StatusCode::NOT_FOUND);

        let waiver_drift_compare = waivers_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/documents/doc-1/drift/compare")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(waiver_drift_compare.status(), StatusCode::NOT_FOUND);

        let waiver_list = waivers_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/workspace/waivers")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(waiver_list.status(), StatusCode::OK);

        // 2. drift_routes() owns both drift endpoints (422 JSON extraction vs unmatched 404)
        //    and does NOT mount /workspace/waivers.
        let drift_preview = drifts_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/documents/doc-1/drift/preview-diagram")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(drift_preview.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let drift_compare = drifts_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/documents/doc-1/drift/compare")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(drift_compare.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let drift_waivers = drifts_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/workspace/waivers")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(drift_waivers.status(), StatusCode::NOT_FOUND);

        // 3. Full /api/v1 router mounts drift_routes() for /documents/{id}/drift/preview-diagram.
        let full_drift_preview = full_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/documents/doc-1/drift/preview-diagram")
                    .header("host", "127.0.0.1:47831")
                    .header("origin", "http://127.0.0.1:47831")
                    .header("x-p2a-token", &token)
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(
            full_drift_preview.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        Ok(())
    }
}
