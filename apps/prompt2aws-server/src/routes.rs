//! Thin Axum `/api/v1` HTTP routes & bootstrap HTML shell (`AGENTS.md` §3.2 & §10).
//!
//! All business rules live in `p2a-application`; all blocking SQLite/layout/export work
//! runs via `tokio::task::spawn_blocking` (`AGENTS.md` §12).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::middleware;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use p2a_ai::{FnProgressSink, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    AiArchitectureService, ExportArchitectureRequest, ExportArchitectureService, ExportFormat,
    ImportArchitectureService, LayoutService, PatchTopologyRequest, RenderArchitectureRequest,
    WorkspaceDocumentService,
};
use p2a_catalog::validate_archive_entry_path;
use p2a_export::DrawioImportOptions;
use p2a_infrastructure::{default_icon_cache_dir, sync_official_aws_icons, DEFAULT_MAX_BODY_BYTES};
use p2a_layout::LayoutOptions;
use p2a_ports::{ApprovalActor, NetworkState, NeverCancelled};
use p2a_schema::layout::ThemePreset;
use p2a_schema::{fingerprint_full, fingerprint_topology};
use p2a_validator::ValidatorOptions;

use crate::dto::{
    AiCommitRequestDto, AiProposeRequestDto, ApiError, ApplyLayoutPatchRequestDto,
    CatalogSearchQuery, ExportRequestDto, ImportDrawioRequestDto, RestoreVersionRequestDto,
    SaveDocumentRequestDto, API_CONTRACT_VERSION,
};
use crate::eca_routes::{
    drift_compare_handler, import_iac_preview_handler, review_document_handler,
    validate_document_iac_handler,
};
use crate::middleware::security_guard;
use crate::state::{CachedProposal, ServerState};
use crate::workbench_routes::{
    ai_generate_handler, apply_topology_patch_handler, create_from_sample_handler,
    decide_mcp_proposal_handler, delete_session_model_handler, discovery_preview_handler,
    get_byok_status_handler, import_yaml_handler, list_mcp_proposals_handler,
    list_session_models_handler, reset_sample_handler, save_copy_handler,
    save_session_model_handler, set_byok_session_handler, sse_events_handler,
    test_byok_session_handler, test_session_model_handler, workbench_pricing_handler,
    workbench_simulate_handler, workbench_terraform_handler,
};

/// Expanded body ceiling strictly for Vision-capable AI endpoints (~4 MiB raw image => ~5.6 MB base64 + JSON).
const AI_VISION_MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

mod embedded_web {
    include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));
}

pub fn build_router(state: Arc<ServerState>) -> Router {
    let api_routes = Router::new()
        .route("/health", get(health_handler))
        .route("/events", get(sse_events_handler))
        .route(
            "/session/byok",
            get(get_byok_status_handler).post(set_byok_session_handler),
        )
        .route("/session/byok/test", post(test_byok_session_handler))
        .route(
            "/session/models",
            get(list_session_models_handler).post(save_session_model_handler),
        )
        .route("/session/models/test", post(test_session_model_handler))
        .route("/session/models/{id}", delete(delete_session_model_handler))
        .route(
            "/documents",
            get(list_documents_handler).post(save_document_handler),
        )
        .route(
            "/documents/generate",
            post(ai_generate_handler).layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route("/documents/import-yaml", post(import_yaml_handler))
        .route("/documents/from-sample", post(create_from_sample_handler))
        .route("/documents/{id}", get(get_document_handler))
        .route("/documents/{id}/reset-sample", post(reset_sample_handler))
        .route("/documents/{id}/save-copy", post(save_copy_handler))
        .route("/documents/{id}/layout", get(layout_document_handler))
        .route(
            "/documents/{id}/layout-patch",
            post(apply_layout_patch_handler),
        )
        .route(
            "/documents/{id}/topology-patch",
            post(apply_topology_patch_handler),
        )
        .route("/documents/{id}/versions", get(list_versions_handler))
        .route(
            "/documents/{id}/versions/{vid}/restore",
            post(restore_version_handler),
        )
        .route(
            "/documents/{id}/ai/propose",
            post(ai_propose_handler).layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route("/documents/{id}/ai/commit", post(ai_commit_handler))
        .route(
            "/documents/{id}/mcp-proposals",
            get(list_mcp_proposals_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals/{pid}/decide",
            post(decide_mcp_proposal_handler),
        )
        .route("/documents/{id}/export", post(export_document_handler))
        .route(
            "/documents/{id}/workbench/terraform",
            get(workbench_terraform_handler),
        )
        .route(
            "/documents/{id}/workbench/pricing",
            get(workbench_pricing_handler),
        )
        .route(
            "/documents/{id}/workbench/simulate",
            post(workbench_simulate_handler),
        )
        .route("/documents/{id}/review", get(review_document_handler))
        .route(
            "/documents/{id}/iac/validate",
            post(validate_document_iac_handler),
        )
        .route("/documents/{id}/drift/compare", post(drift_compare_handler))
        .route("/discovery/preview", post(discovery_preview_handler))
        .route("/import/drawio", post(import_drawio_handler))
        .route("/import/iac-preview", post(import_iac_preview_handler))
        .route("/catalog/search", get(catalog_search_handler))
        .route("/catalog/sync", post(catalog_sync_handler))
        .route("/catalog/icons/{*asset_path}", get(catalog_icon_handler))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            security_guard,
        ))
        .layer(DefaultBodyLimit::max(DEFAULT_MAX_BODY_BYTES));

    Router::new()
        .route("/", get(index_bootstrap_handler))
        .route("/assets/{*asset_path}", get(static_asset_handler))
        .nest("/api/v1", api_routes)
        .with_state(state)
}

async fn static_asset_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(asset_path): AxumPath<String>,
) -> Response {
    let rel = format!("assets/{asset_path}");
    let Ok(safe_rel) = validate_archive_entry_path(&rel) else {
        return StatusCode::FORBIDDEN.into_response();
    };

    let content_type = match asset_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "wasm" => "application/wasm",
        "json" | "map" => "application/json; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    };

    if let Some(web_dir) = state.static_web_dir.clone() {
        let safe_clone = safe_rel.clone();
        let read_res = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
            let canon_root = std::fs::canonicalize(&web_dir).ok()?;
            let candidate = std::fs::canonicalize(canon_root.join(&safe_clone)).ok()?;
            if !candidate.starts_with(&canon_root) || !candidate.is_file() {
                return None;
            }
            std::fs::read(&candidate).ok()
        })
        .await;
        if let Ok(Some(bytes)) = read_res {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ],
                bytes,
            )
                .into_response();
        }
    }

    if let Some(bytes) = embedded_web::embedded_asset(safe_rel.as_str()) {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response();
    }

    StatusCode::NOT_FOUND.into_response()
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn index_bootstrap_handler(State(state): State<Arc<ServerState>>) -> Response {
    // Inject ephemeral per-process session token ONLY into volatile JS memory (never localStorage).
    // Always disable HTTP caching on index.html so browser reloads pick up both the active
    // session token and newly built Vite hashed JS/CSS bundle URLs without white-screening.
    let no_cache_headers = [
        (header::CACHE_CONTROL, "no-store, no-cache, must-revalidate"),
        (header::PRAGMA, "no-cache"),
    ];
    let bootstrap_script = format!(
        "<script>window.__P2A_BOOTSTRAP__={{apiVersion:\"{API_CONTRACT_VERSION}\",token:\"{}\"}};</script>",
        state.session_token
    );
    if let Some(dir) = &state.static_web_dir {
        let index_path = dir.join("index.html");
        if let Ok(Ok(raw)) =
            tokio::task::spawn_blocking(move || std::fs::read_to_string(&index_path)).await
        {
            let injected = if raw.contains("</head>") {
                raw.replacen("</head>", &format!("{bootstrap_script}</head>"), 1)
            } else {
                format!("{bootstrap_script}{raw}")
            };
            return (no_cache_headers, Html(injected)).into_response();
        }
    }
    if let Some(raw) = embedded_web::embedded_index_html() {
        let injected = if raw.contains("</head>") {
            raw.replacen("</head>", &format!("{bootstrap_script}</head>"), 1)
        } else {
            format!("{bootstrap_script}{raw}")
        };
        return (no_cache_headers, Html(injected)).into_response();
    }
    (
        no_cache_headers,
        Html(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>prompt2aws Local Canvas</title>{bootstrap_script}</head><body><div id=\"root\">prompt2aws local server running (build frontend/web to load full canvas UI).</div></body></html>"
        )),
    )
        .into_response()
}

async fn health_handler(State(state): State<Arc<ServerState>>) -> Json<serde_json::Value> {
    let catalog = state.catalog();
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "status": "ok",
        "network_state": NetworkState::LocalOnly,
        "catalog_asset_mode": catalog.asset_mode().as_str(),
        "catalog_total_icons": catalog.catalog().icons.len(),
        "catalog_release_date": catalog.catalog().source.release_date,
    }))
}

async fn list_documents_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let docs = tokio::task::spawn_blocking(move || {
        let svc = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        svc.list_documents()
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "documents": docs
    })))
}

async fn get_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let doc = tokio::task::spawn_blocking(move || {
        let svc = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        svc.open_document(&id)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    let Some(doc) = doc else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "DOC_NOT_FOUND",
            "document not found",
            false,
        ));
    };

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc
    })))
}

async fn save_document_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SaveDocumentRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let (summary, version) = tokio::task::spawn_blocking(move || {
        let svc = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        svc.save_document(
            req.expected_document_revision,
            &req.document,
            &ApprovalActor::WebUser,
            req.summary.as_deref().unwrap_or("Saved from local canvas"),
            now,
        )
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    state.emit_event(
        "document_saved",
        serde_json::json!({ "document_id": summary.id, "revision": summary.document_revision }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": summary,
        "version": version
    })))
}

async fn layout_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let rendered = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id)? else {
            return Ok(None);
        };
        let layout_svc = LayoutService::new(&wiring.catalog);
        let res = layout_svc.render_architecture(&doc, &RenderArchitectureRequest::default())?;
        Ok(Some((doc, res)))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    let Some((doc, res)) = rendered else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "DOC_NOT_FOUND",
            "document not found",
            false,
        ));
    };

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "document": doc,
        "validation": res.validation,
        "layouts": res.layouts
    })))
}

async fn apply_layout_patch_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyLayoutPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let res = ws.apply_layout_command(
            &id,
            req.expected_document_revision,
            &req.patch,
            &ApprovalActor::WebUser,
            now,
        )?;
        let layout_svc = LayoutService::new(&wiring.catalog);
        let rendered = layout_svc.render_architecture(
            &res.document,
            &RenderArchitectureRequest {
                page_id: Some(req.patch.target_page_id.clone()),
                ..Default::default()
            },
        )?;
        Ok((res, rendered))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    state.emit_event(
        "layout_updated",
        serde_json::json!({
            "document_id": applied.summary.id,
            "revision": applied.summary.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": applied.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": applied.summary,
        "version": applied.version,
        "layouts": layout.layouts
    })))
}

async fn list_versions_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let versions = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        ws.list_versions(&id)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "versions": versions
    })))
}

async fn restore_version_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
    Json(req): Json<RestoreVersionRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let restored = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        ws.restore_version(
            &id,
            &vid,
            req.expected_document_revision,
            &ApprovalActor::WebUser,
            req.approved,
            now,
        )
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    state.emit_event(
        "version_restored",
        serde_json::json!({
            "document_id": restored.document.meta.id,
            "revision": restored.document.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": restored.document,
        "version": restored.version
    })))
}

async fn ai_propose_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiProposeRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let doc_id = id.clone();
    let doc = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        ws.open_document(&doc_id)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "DOC_NOT_FOUND",
            "document not found",
            false,
        )
    })?;

    let image_attachments = match req.image {
        Some(img_dto) => vec![img_dto.into_validated_port()?],
        None => Vec::new(),
    };

    let page_id = req.page_id.unwrap_or_else(|| {
        doc.pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "page_main".to_string())
    });

    let (provider, effective_model) = state.resolve_ai_provider_for_request(
        req.model_profile_id.as_deref(),
        req.provider.as_deref(),
        req.model,
    )?;

    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ai-{now}"));
    let state_for_progress = Arc::clone(&state);
    let progress_sink = FnProgressSink(move |ev| {
        if let Ok(payload) = serde_json::to_value(ev) {
            state_for_progress.emit_event("ai_progress", payload);
        }
    });

    let ai_svc = AiArchitectureService::new(&state.wiring.catalog, &state.wiring.policy);
    let preview = ai_svc
        .patch_topology_with_progress(
            provider.as_ref(),
            &doc,
            &PatchTopologyRequest {
                page_id,
                user_prompt: req.prompt,
                selection: req.selection.into(),
                request_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: req.max_heal_rounds.unwrap_or(3),
                    model: effective_model,
                    image_attachments,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
            },
            &NeverCancelled,
            &progress_sink,
        )
        .await
        .map_err(ApiError::from_app)?;

    let mut token = if preview.status == SemanticHealStatus::ReadyForApproval {
        AiArchitectureService::issue_approval_token(&preview, ApprovalActor::WebUser).ok()
    } else {
        None
    };
    if let Some(ref mut tok) = token {
        state.wiring.token_guard.sign(tok);
    }

    let proposal_id = preview.provenance.proposal_id.clone();
    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": proposal_id,
        "document_id": preview.provenance.document_id,
        "status": preview.status,
        "provenance": preview.provenance,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "preview_layout": preview.layout_preview,
        "requires_approval": preview.requires_approval,
        "committed": false
    });

    if let Ok(mut map) = state.proposals.write() {
        if map.len() >= 64 {
            if let Some(oldest) = map.keys().next().cloned() {
                map.remove(&oldest);
            }
        }
        map.insert(
            preview.provenance.proposal_id.clone(),
            CachedProposal { preview, token },
        );
    }

    Ok(Json(resp))
}

async fn ai_commit_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AiCommitRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !req.approved {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "APP_APPROVAL_REQUIRED",
            "explicit approved=true is required to commit AI proposal",
            false,
        ));
    }

    let cached = state
        .proposals
        .write()
        .ok()
        .and_then(|mut map| map.remove(&req.proposal_id))
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "PROPOSAL_NOT_FOUND",
                "proposal not found or already consumed (tokens are one-time)",
                false,
            )
        })?;

    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let (committed, version) = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let ai_svc = AiArchitectureService::new(&wiring.catalog, &wiring.policy);
        ws.commit_approved_proposal(
            &ai_svc,
            &id,
            &cached.preview,
            req.expected_document_revision,
            req.expected_topology_fingerprint,
            ApprovalActor::WebUser,
            cached.token,
            now,
        )
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    state.emit_event(
        "ai_committed",
        serde_json::json!({
            "document_id": committed.document.meta.id,
            "revision": committed.document.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": committed.document,
        "audit_event": committed.audit_event,
        "version": version
    })))
}

async fn export_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ExportRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let format = match req.format.trim().to_ascii_lowercase().as_str() {
        "svg" => ExportFormat::Svg,
        "png" => ExportFormat::Png,
        "drawio" => ExportFormat::Drawio,
        "mermaid" => ExportFormat::Mermaid,
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_FORMAT",
                format!("unsupported export format '{other}'"),
                false,
            ));
        }
    };
    let theme = match req.theme.as_deref().unwrap_or("aws_official") {
        "minimal_bw" => ThemePreset::MinimalBw,
        "dark" => ThemePreset::Dark,
        _ => ThemePreset::AwsOfficial,
    };

    let wiring = Arc::clone(&state.wiring);
    let catalog = state.catalog();
    let assets = state.icon_provider();
    let exported = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id)? else {
            return Ok(None);
        };
        let svc = ExportArchitectureService::new(&catalog);
        let res = svc.export(
            &doc,
            &ExportArchitectureRequest {
                format,
                page_id: req.page_id,
                validator_options: ValidatorOptions {
                    strict_aws: req.strict_aws,
                    ..Default::default()
                },
                theme,
                png_scale: req.scale.unwrap_or(1.0),
                ..Default::default()
            },
            &assets,
        )?;
        Ok(Some(res))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
    .map_err(ApiError::from_app)?;

    let Some(res) = exported else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "DOC_NOT_FOUND",
            "document not found",
            false,
        ));
    };

    let content = match res.output.as_str() {
        Ok(text) => serde_json::json!({ "encoding": "utf-8", "data": text }),
        Err(_) => {
            use base64::Engine as _;
            serde_json::json!({
                "encoding": "base64",
                "data": base64::engine::general_purpose::STANDARD.encode(&res.output.bytes)
            })
        }
    };

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "format": res.output.format,
        "mime_type": res.output.mime_type,
        "fidelity": res.output.fidelity,
        "provenance": res.output.provenance,
        "warnings": res.output.warnings,
        "content": content
    })))
}

async fn import_drawio_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ImportDrawioRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let imported = tokio::task::spawn_blocking(move || {
        let svc = ImportArchitectureService::new(&wiring.catalog);
        svc.import_drawio(
            req.xml.as_bytes(),
            &DrawioImportOptions {
                document_id: req
                    .document_id
                    .unwrap_or_else(|| "imported-drawio".to_string()),
                page_name: req.page_name.unwrap_or_else(|| "Page-1".to_string()),
            },
            ValidatorOptions::default(),
        )
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })?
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

async fn catalog_search_handler(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<CatalogSearchQuery>,
) -> Json<serde_json::Value> {
    let limit = query.limit.unwrap_or(28).clamp(1, 1000);
    let catalog = state.catalog();
    let trimmed = query.q.trim();
    let hits = if trimmed.is_empty() {
        catalog.browse(limit)
    } else {
        catalog.search(trimmed, limit)
    };
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "asset_mode": catalog.asset_mode().as_str(),
        "total_icons": catalog.catalog().icons.len(),
        "release_date": catalog.catalog().source.release_date,
        "content_hash": catalog.catalog().content_hash,
        "results": hits
    }))
}

async fn catalog_sync_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target_dir = state
        .live_catalog_root
        .read()
        .ok()
        .and_then(|g| g.clone())
        .or_else(default_icon_cache_dir)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CATALOG_CACHE_PATH",
                "could not resolve local AWS icon cache directory",
                false,
            )
        })?;

    let target_clone = target_dir.clone();
    let (reloaded, summary) =
        tokio::task::spawn_blocking(move || sync_official_aws_icons(&target_clone))
            .await
            .map_err(|err| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SERVER_JOIN",
                    err.to_string(),
                    false,
                )
            })?
            .map_err(|msg| {
                ApiError::new(StatusCode::BAD_GATEWAY, "CATALOG_SYNC_FAILED", msg, true)
            })?;

    state.reload_catalog(reloaded, target_dir);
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

async fn catalog_icon_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(asset_path): AxumPath<String>,
) -> Response {
    let Ok(normalized) = validate_archive_entry_path(&asset_path) else {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "SECURITY_PATH_TRAVERSAL",
            "invalid icon asset path",
            false,
        )
        .into_response();
    };
    let provider = state.icon_provider();
    let bytes = tokio::task::spawn_blocking(move || {
        use p2a_export::IconAssetProvider as _;
        provider.load_svg_bytes(&normalized)
    })
    .await
    .ok()
    .flatten();

    match bytes {
        Some(svg) => ([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response(),
        None => ApiError::new(
            StatusCode::NOT_FOUND,
            "ICON_NOT_FOUND",
            "icon asset not found in local catalog cache",
            false,
        )
        .into_response(),
    }
}
