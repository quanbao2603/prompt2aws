//! Shared IaC document loading, page existence check, and bundle projection for workbench routes.

use axum::http::StatusCode;
use p2a_application::{ApplicationError, IacEmitOverrides, IacTargetFormat, TerraformBundle};
use p2a_schema::ArchitectureDocument;

use crate::dto::ApiError;
use crate::runtime_support::{doc_not_found_error, server_join_error};
use crate::state::AppFacadeState;

fn validate_page_exists(doc: &ArchitectureDocument, page_id: Option<&str>) -> Result<(), ApiError> {
    if let Some(pid) = page_id {
        if !doc.pages.iter().any(|p| p.id == pid) {
            return Err(ApiError::from_app(ApplicationError::PageNotFound {
                page_id: pid.to_string(),
            }));
        }
    }
    Ok(())
}

/// Loads a document on the blocking thread pool, validates optional page scope, and projects IaC.
pub(crate) async fn load_and_project_iac_bundle(
    app: &AppFacadeState,
    doc_id: String,
    page_id: Option<String>,
    all_pages: bool,
    format: IacTargetFormat,
    overrides: Option<IacEmitOverrides>,
) -> Result<TerraformBundle, ApiError> {
    let services = app.services_arc();
    tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        let bundle = if all_pages {
            services
                .governance_drift()
                .generate_iac_multipage_bundle_with_overrides(
                    &doc,
                    format,
                    Default::default(),
                    overrides.as_ref(),
                )
                .map_err(ApiError::from_app)?
        } else {
            validate_page_exists(&doc, page_id.as_deref())?;
            services
                .governance_drift()
                .generate_iac_bundle_with_overrides(
                    &doc,
                    page_id.as_deref(),
                    format,
                    Default::default(),
                    overrides.as_ref(),
                )
                .map_err(ApiError::from_app)?
        };
        Ok(bundle)
    })
    .await
    .map_err(server_join_error)?
}

/// Loads a document plus its projected IaC bundle (used by AI enhance baseline generation).
pub(crate) async fn load_doc_and_project_iac_bundle(
    app: &AppFacadeState,
    doc_id: String,
    page_id: Option<String>,
    all_pages: bool,
    format: IacTargetFormat,
    overrides: Option<IacEmitOverrides>,
) -> Result<(ArchitectureDocument, TerraformBundle), ApiError> {
    let services = app.services_arc();
    let pid = page_id.clone();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;
    if !all_pages {
        validate_page_exists(&doc, pid.as_deref())?;
    }
    let bundle = match load_and_project_iac_bundle(
        app,
        doc.meta.id.clone(),
        page_id,
        all_pages,
        format,
        overrides,
    )
    .await
    {
        Ok(b) => b,
        Err(err) if err.status == StatusCode::NOT_FOUND => return Err(doc_not_found_error()),
        Err(err) => return Err(err),
    };
    Ok((doc, bundle))
}
