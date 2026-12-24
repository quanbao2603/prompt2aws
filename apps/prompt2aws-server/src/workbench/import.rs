//! YAML/JSON document import and Draw.io XML preview import routes.

use axum::extract::State;
use axum::Json;
use p2a_application::{DrawioImportOptions, ImportYamlOrJsonRequest, MermaidImportOptions};
use p2a_ports::ApprovalActor;

use crate::dto::{
    ApiError, ImportDrawioRequestDto, ImportMermaidRequestDto, ImportYamlRequestDto,
    API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, SseEventHub};

/// `POST /api/v1/documents/import-yaml` — Parses, validates (with live catalog), and optionally saves a `.p2a.yaml`/`.p2a.json` payload.
pub async fn import_yaml_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    Json(req): Json<ImportYamlRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services.document_commands().import_yaml_or_json(
            ImportYamlOrJsonRequest {
                content: req.content,
                format: req.format,
                document_id_override: req.document_id_override,
                save: req.save,
            },
            &ApprovalActor::WebUser,
            now,
        )?;
        if let Some(ref sum) = outcome.summary {
            sse_blocking.record_internal_doc_revision(&sum.id, sum.document_revision);
        }
        Ok::<_, p2a_application::ApplicationError>(outcome)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    if let Some(ref sum) = outcome.summary {
        sse_hub.emit_event(
            "document_imported",
            serde_json::json!({ "document_id": sum.id, "revision": sum.document_revision }),
        );
    }

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": outcome.document,
        "migration": outcome.migration,
        "validation": outcome.validation,
        "summary": outcome.summary,
        "version": outcome.version,
        "saved": outcome.summary.is_some()
    })))
}

/// `POST /api/v1/import/drawio` — Parses a Draw.io `mxfile` XML payload into a preview document with fidelity/opaque warnings.
pub async fn import_drawio_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<ImportDrawioRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let imported = tokio::task::spawn_blocking(move || {
        services.render_export().import_drawio_preview(
            req.xml.as_bytes(),
            &DrawioImportOptions {
                document_id: req
                    .document_id
                    .unwrap_or_else(|| "imported-drawio".to_string()),
                page_name: req.page_name.unwrap_or_else(|| "Page-1".to_string()),
                ..DrawioImportOptions::default()
            },
            Default::default(),
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "requires_approval": imported.import.requires_approval,
        "fidelity": imported.import.fidelity,
        "summary": imported.import.summary,
        "warnings": imported.import.warnings,
        "validation": imported.validation,
        "document": imported.import.document
    })))
}

/// `POST /api/v1/import/mermaid` — Parses Mermaid flowchart/sequenceDiagram into a preview document.
pub async fn import_mermaid_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<ImportMermaidRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let imported = tokio::task::spawn_blocking(move || {
        services.render_export().import_mermaid_preview(
            &req.mermaid,
            &MermaidImportOptions {
                document_id: req
                    .document_id
                    .unwrap_or_else(|| "imported-mermaid".to_string()),
                page_name: req
                    .page_name
                    .unwrap_or_else(|| "Mermaid Import".to_string()),
                ..MermaidImportOptions::default()
            },
            Default::default(),
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "requires_approval": imported.import.requires_approval,
        "fidelity": imported.import.fidelity,
        "summary": imported.import.summary,
        "warnings": imported.import.warnings,
        "validation": imported.validation,
        "document": imported.import.document
    })))
}
