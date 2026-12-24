//! Direct IaC import preview endpoint (`POST /api/v1/import/iac-preview`, `WLP-4`).
//!
//! Computes parsed `IacImportPreview`, `ValidationReport`, and best-effort `page_layouts`
//! via `AppServices::import_iac_preview_with_layout`, degrading gracefully to
//! `page_layouts: []` with `layout_unavailable_reason` on blocking validation/layout errors
//! or when the serialized response exceeds `2 MiB`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use p2a_application::MAX_IAC_PREVIEW_BYTES;

use crate::dto::{ApiError, IacImportPreviewRequestDto, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, CancelOnDrop};
use crate::state::AppFacadeState;

/// `POST /api/v1/import/iac-preview` — Preview Terraform HCL, `show -json`, or CloudFormation/CDK import.
pub async fn import_iac_preview_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<IacImportPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if req.content.len() > MAX_IAC_PREVIEW_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PREVIEW_SIZE_LIMIT_EXCEEDED",
            format!(
                "IaC preview input exceeds {} byte limit",
                MAX_IAC_PREVIEW_BYTES
            ),
            false,
        ));
    }
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel_flag = cancel_guard.arc();
    let payload = tokio::task::spawn_blocking(move || {
        let source_id = req
            .source_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "iac-preview".to_string());
        let bundle = services
            .render_export()
            .import_iac_preview_with_layout(
                &req.source_kind,
                &source_id,
                &req.content,
                cancel_flag.as_ref(),
            )
            .map_err(ApiError::from_app)?;
        let mut resp = serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "requires_approval": true,
            "preview": bundle.preview,
            "validation": bundle.validation,
            "page_layouts": bundle.page_layouts,
            "layout_unavailable_reason": bundle.layout_unavailable_reason
        });
        let serialized_len = serde_json::to_vec(&resp)
            .map(|v| v.len())
            .unwrap_or(usize::MAX);
        if serialized_len > MAX_IAC_PREVIEW_BYTES {
            resp["page_layouts"] = serde_json::json!([]);
            resp["layout_unavailable_reason"] = serde_json::json!("PREVIEW_SIZE_LIMIT_EXCEEDED");
        }
        Ok::<_, ApiError>(resp)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(payload))
}
