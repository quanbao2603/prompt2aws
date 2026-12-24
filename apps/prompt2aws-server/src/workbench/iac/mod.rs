//! IaC workbench HTTP routes (Terraform HCL baseline, bundle ZIPs, and AI enhance).

mod bare;
mod bundle;
mod enhance;
mod projection;

use axum::routing::{get, post};
use axum::Router;

use crate::state::ServerState;

pub(crate) fn router() -> Router<ServerState> {
    Router::new()
        .route(
            "/documents/{id}/workbench/terraform",
            get(bare::workbench_terraform_handler),
        )
        .route(
            "/documents/{id}/iac/bundle.zip",
            get(bundle::workbench_iac_bundle_zip_handler)
                .post(bundle::workbench_iac_custom_zip_handler),
        )
        .route(
            "/documents/{id}/iac/ai-enhance",
            post(enhance::workbench_iac_ai_enhance_handler),
        )
}
