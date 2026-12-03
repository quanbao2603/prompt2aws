//! Sprint 1 (T1.1) `/api/v1` endpoints: AI generate, YAML/JSON import, sample creation,
//! manual TopologyPatch, Terraform/Pricing/Simulation/Discovery workbench, RAM-only BYOK,
//! and bounded SSE event stream (`v1.0-to-100-percent-production-plan.md` §1 T1.1).

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_core::Stream;
use p2a_ai::{SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    estimate_architecture_cost_offline, AiArchitectureService, CloudDiscoveryService,
    GenerateTopologyRequest, LayoutService, RenderArchitectureRequest, WorkspaceDocumentService,
};
use p2a_iac::generate_terraform_bundle;
use p2a_infrastructure::{build_ai_provider_by_name, build_cloud_discovery_by_target};
use p2a_layout::LayoutOptions;
use p2a_ports::{ApprovalActor, DiscoveryRequest, NeverCancelled, RuntimeRunRepository};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_json_with_report,
    parse_yaml_with_report, ArchitectureDocument,
};
use p2a_simulation::{simulate_architecture, SimulationConfig};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::dto::{
    AiGenerateRequestDto, ApiError, ApplyTopologyPatchRequestDto, CreateFromSampleRequestDto,
    DecideMcpProposalRequestDto, DiscoveryPreviewRequestDto, ImportYamlRequestDto,
    SessionByokRequestDto, SimulateRequestDto, API_CONTRACT_VERSION,
};
use crate::state::{CachedProposal, ServerState, MAX_CONCURRENT_SSE_STREAMS};

const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `POST /api/v1/documents/from-sample` — Creates a local SQLite document from a built-in Golden Fixture.
pub async fn create_from_sample_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<CreateFromSampleRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let raw_yaml = match req.sample_id.trim().to_ascii_lowercase().as_str() {
        "aws_workload_discovery" | "golden1" | "aws" => SAMPLE_AWS_WORKLOAD,
        "logical_architecture" | "golden2" | "logical" => SAMPLE_LOGICAL_ARCH,
        "shorthand_single_page" | "golden3" | "shorthand" => SAMPLE_SHORTHAND,
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "UNKNOWN_SAMPLE",
                format!(
                    "unknown sample_id '{other}'; expected aws_workload_discovery | logical_architecture | shorthand_single_page"
                ),
                false,
            ));
        }
    };

    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let custom_id = req.document_id;
    let custom_title = req.title;
    let (doc, summary, version, rendered) = tokio::task::spawn_blocking(move || {
        let (mut doc, _) = parse_yaml_with_report(raw_yaml).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                err.code(),
                err.to_string(),
                false,
            )
        })?;
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        if let Some(id) = custom_id.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        } else if ws.open_document(&doc.meta.id).ok().flatten().is_some() {
            doc.meta.id = format!("{}_{}", doc.meta.id, now % 100_000);
        }
        if let Some(title) = custom_title.filter(|s| !s.trim().is_empty()) {
            doc.meta.title = title;
        }
        doc.document_revision = 0;
        let doc = canonicalize_document(&doc);
        let (summary, version) = ws
            .save_document(
                None,
                &doc,
                &ApprovalActor::WebUser,
                "Loaded AWS sample",
                now,
            )
            .map_err(ApiError::from_app)?;
        let layout = LayoutService::new(&wiring.catalog)
            .render_architecture(&doc, &RenderArchitectureRequest::default())
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((doc, summary, version, layout))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();
    state.emit_event(
        "document_created",
        serde_json::json!({ "document_id": summary.id, "revision": summary.document_revision }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": summary,
        "version": version,
        "validation": rendered.validation,
        "layouts": rendered.layouts
    })))
}

/// `POST /api/v1/documents/import-yaml` — Parses, validates (with DocumentLimits), and optionally saves a `.p2a.yaml`/`.p2a.json` payload.
pub async fn import_yaml_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ImportYamlRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let res = tokio::task::spawn_blocking(move || {
        let is_json = req
            .format
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case("json"));
        let (mut doc, migration) = if is_json {
            parse_json_with_report(&req.content)
        } else {
            parse_yaml_with_report(&req.content)
        }
        .map_err(|err| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                err.code(),
                err.to_string(),
                false,
            )
        })?;

        if let Some(id) = req.document_id_override.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        }
        doc = canonicalize_document(&doc);

        let validator = ArchitectureValidator::new(&wiring.catalog);
        let validation = validator.validate(&doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "APP_VALIDATION_BLOCKED",
                format!(
                    "imported document failed validation with {} error(s)",
                    validation.errors().count()
                ),
                false,
            ));
        }

        let mut saved_summary = None;
        let mut saved_version = None;
        if req.save {
            let ws = WorkspaceDocumentService::new(
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                &wiring.policy,
            );
            if ws.open_document(&doc.meta.id).ok().flatten().is_some() {
                doc.meta.id = format!("{}_{}", doc.meta.id, now % 100_000);
            }
            doc.document_revision = 0;
            let (sum, ver) = ws
                .save_document(
                    None,
                    &doc,
                    &ApprovalActor::WebUser,
                    "Imported .p2a.yaml from web canvas",
                    now,
                )
                .map_err(ApiError::from_app)?;
            saved_summary = Some(sum);
            saved_version = Some(ver);
        }

        Ok::<_, ApiError>((doc, migration, validation, saved_summary, saved_version))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    let (doc, migration, validation, saved_summary, saved_version) = res;
    if let Some(ref sum) = saved_summary {
        state.emit_event(
            "document_imported",
            serde_json::json!({ "document_id": sum.id, "revision": sum.document_revision }),
        );
    }

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc,
        "migration": migration,
        "validation": validation,
        "summary": saved_summary,
        "version": saved_version,
        "saved": saved_summary.is_some()
    })))
}

/// `POST /api/v1/documents/{id}/topology-patch` — Applies a manual semantic `TopologyPatch` via `p2a-application` CAS + validator.
pub async fn apply_topology_patch_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyTopologyPatchRequestDto>,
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
        let res = ws.apply_topology_command(
            &id,
            req.expected_document_revision,
            &req.patch,
            &wiring.catalog,
            &ApprovalActor::CanvasUser,
            now,
        )?;
        let layout = LayoutService::new(&wiring.catalog)
            .render_architecture(&res.document, &RenderArchitectureRequest::default())?;
        Ok::<_, p2a_application::ApplicationError>((res, layout))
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
        "topology_updated",
        serde_json::json!({
            "document_id": applied.summary.id,
            "revision": applied.summary.document_revision,
            "topology_fingerprint": applied.summary.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": applied.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": applied.summary,
        "version": applied.version,
        "validation": applied.validation,
        "layouts": layout.layouts
    })))
}

/// `POST /api/v1/documents/generate` — Generates a brand-new architecture preview from natural language (never auto-commits).
pub async fn ai_generate_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<AiGenerateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let provider_name = req.provider.unwrap_or_else(|| "mock".to_string());
    let provider = build_ai_provider_by_name(
        &provider_name,
        req.model.clone(),
        state.effective_secret_store(),
    )
    .map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            err.code,
            err.to_string(),
            err.is_retryable(),
        )
    })?;

    let now = unix_now_secs();
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ai_arch_{}", now % 1_000_000));
    let doc_title = req
        .document_title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "AI Generated AWS Architecture".to_string());

    let ai_svc = AiArchitectureService::new(&state.wiring.catalog, &state.wiring.policy);
    let preview = ai_svc
        .generate_topology(
            provider.as_ref(),
            &GenerateTopologyRequest {
                document_id: doc_id.clone(),
                document_title: doc_title,
                page_id: "page_main".to_string(),
                page_name: "Main Architecture".to_string(),
                user_prompt: req.prompt,
                request_id: format!("web-gen-{now}"),
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: req.max_heal_rounds.unwrap_or(3).clamp(1, 5),
                    model: req.model,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
            },
            &NeverCancelled,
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

    let topo_fp = preview
        .proposed_document
        .as_ref()
        .and_then(|d| fingerprint_topology(d).ok());

    let resp = serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposal_id": preview.provenance.proposal_id,
        "document_id": doc_id,
        "status": preview.status,
        "rounds_used": preview.rounds_used,
        "traces": preview.traces,
        "provenance": preview.provenance,
        "diff": preview.diff,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "proposed_topology_fingerprint": topo_fp,
        "layout_preview": preview.layout_preview,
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

/// `GET /api/v1/documents/{id}/workbench/terraform` — Pure offline deterministic HCL baseline preview.
pub async fn workbench_terraform_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let bundle = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        generate_terraform_bundle(&doc, &wiring.catalog, None, ValidatorOptions::default()).map_err(
            |err| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "IAC_GENERATION_FAILED",
                    err.to_string(),
                    false,
                )
            },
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
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "bundle": bundle
    })))
}

/// `GET /api/v1/documents/{id}/workbench/pricing` — Offline AWS cost estimate (never mutates doc).
pub async fn workbench_pricing_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let report = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        estimate_architecture_cost_offline(&doc, None)
            .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, "PRICING_ERROR", err, false))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "pricing": report
    })))
}

/// `POST /api/v1/documents/{id}/workbench/simulate` — Bounded deterministic local discrete-event simulation.
pub async fn workbench_simulate_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SimulateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let sim = tokio::task::spawn_blocking(move || {
        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        let cfg = SimulationConfig {
            page_id: req.page_id,
            seed: req.seed.unwrap_or(42),
            initial_requests: req.initial_requests.unwrap_or(200).clamp(1, 50_000),
            max_events: req.max_events.unwrap_or(50_000).clamp(1, 500_000),
            ..Default::default()
        };
        simulate_architecture(&doc, &cfg, &NeverCancelled).map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "SIMULATION_ERROR",
                err.to_string(),
                false,
            )
        })
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "simulation": sim
    })))
}

/// `POST /api/v1/discovery/preview` — Read-only cloud/MiniStack/mock discovery preview (`requires_approval: true`).
pub async fn discovery_preview_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<DiscoveryPreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target = req.target.unwrap_or_else(|| "mock".to_string());
    let region = req.region.unwrap_or_else(|| "us-east-1".to_string());
    let doc_id = req
        .document_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("discovered_{}", region.replace('-', "_")));

    let adapter = build_cloud_discovery_by_target(&target, &region, None).map_err(|err| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            err.code,
            err.to_string(),
            err.is_retryable(),
        )
    })?;

    let existing_doc = if let Some(merge_id) = req.merge_into_document_id {
        let wiring = Arc::clone(&state.wiring);
        tokio::task::spawn_blocking(move || {
            let ws = WorkspaceDocumentService::new(
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                wiring.repo.as_ref(),
                &wiring.policy,
            );
            ws.open_document(&merge_id)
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
    } else {
        None
    };

    let svc = CloudDiscoveryService::new(&state.wiring.catalog);
    let preview = svc
        .discover_preview(
            adapter.as_ref(),
            DiscoveryRequest {
                region,
                ..Default::default()
            },
            existing_doc.as_ref(),
            &doc_id,
            &NeverCancelled,
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "provenance": preview.provenance,
        "merge_summary": preview.merge_summary,
        "unknown_resource_ids": preview.unknown_resource_ids,
        "partial_failures": preview.partial_failures,
        "validation": preview.validation,
        "proposed_document": preview.proposed_document,
        "layout_preview": preview.layout_preview,
        "requires_approval": preview.requires_approval
    })))
}

/// `GET /api/v1/session/byok` — Returns ONLY boolean provider readiness (NEVER exposes secrets).
pub async fn get_byok_status_handler(
    State(state): State<Arc<ServerState>>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": state.byok_status()
    }))
}

/// `POST /api/v1/session/byok` — Stores or clears a volatile RAM-only BYOK key for this server session.
pub async fn set_byok_session_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SessionByokRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state
        .set_session_secret(&req.provider, req.api_key.as_deref())
        .map_err(|msg| {
            ApiError::new(StatusCode::BAD_REQUEST, "BYOK_INVALID_PROVIDER", msg, false)
        })?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": state.byok_status()
    })))
}

struct SseEventStream {
    rx: tokio::sync::mpsc::Receiver<Event>,
    state: Arc<ServerState>,
}

impl Stream for SseEventStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(ev)) => Poll::Ready(Some(Ok(ev))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for SseEventStream {
    fn drop(&mut self) {
        let mut cur = self.state.active_sse_streams.load(Ordering::SeqCst);
        while cur > 0 {
            match self.state.active_sse_streams.compare_exchange(
                cur,
                cur - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }
}

/// `GET /api/v1/documents/{id}/mcp-proposals` — Lists pending proposals persisted by `prompt2aws-mcp` (`T3.2`).
pub async fn list_mcp_proposals_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let runs = tokio::task::spawn_blocking(move || {
        let _ = wiring.repo.purge_expired_runs(now);
        wiring.repo.list_runs(&id, Some("mcp_proposal"), 50)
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
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            err.code,
            err.message,
            false,
        )
    })?;

    let pending: Vec<serde_json::Value> = runs
        .into_iter()
        .filter(|r| r.status == "pending_approval")
        .map(|r| {
            serde_json::json!({
                "proposal_id": r.run_id,
                "document_id": r.document_id,
                "base_revision": r.document_revision,
                "fingerprint": r.fingerprint,
                "status": r.status,
                "created_at_epoch_secs": r.created_at_epoch_secs,
                "expires_at_epoch_secs": r.expires_at_epoch_secs,
                "diff": r.artifact.get("diff").cloned().unwrap_or(serde_json::Value::Null),
                "actor": r.artifact.get("approval_binding").and_then(|t| t.get("actor")).cloned().unwrap_or(serde_json::Value::Null)
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposals": pending
    })))
}

/// `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide` — Web Canvas approves or rejects an MCP proposal (`T3.2`).
pub async fn decide_mcp_proposal_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
    Json(req): Json<DecideMcpProposalRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let decision = req.decision.trim().to_ascii_lowercase();
    if decision != "approve" && decision != "reject" {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_DECISION",
            "decision must be 'approve' or 'reject'",
            false,
        ));
    }

    let wiring = Arc::clone(&state.wiring);
    let now = unix_now_secs();
    let doc_id_clone = doc_id.clone();
    let pid_clone = proposal_id.clone();
    let decision_clone = decision.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        let Some(mut run) = wiring.repo.get_run(&pid_clone).map_err(|e| {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.code, e.message, false)
        })?
        else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "PROPOSAL_NOT_FOUND",
                "MCP proposal not found",
                false,
            ));
        };
        if run.kind != "mcp_proposal" || run.document_id != doc_id_clone {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "PROPOSAL_NOT_FOUND",
                "MCP proposal does not match document",
                false,
            ));
        }
        if run.status != "pending_approval" {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "PROPOSAL_ALREADY_DECIDED",
                format!("proposal already decided (status='{}')", run.status),
                false,
            ));
        }
        if run.expires_at_epoch_secs.is_some_and(|exp| now > exp) {
            return Err(ApiError::new(
                StatusCode::GONE,
                "PROPOSAL_EXPIRED",
                "MCP proposal expired",
                false,
            ));
        }

        if decision_clone == "reject" {
            run.status = "rejected".to_string();
            let _ = wiring.repo.save_run(&run);
            return Ok(serde_json::json!({
                "api_version": API_CONTRACT_VERSION,
                "proposal_id": pid_clone,
                "status": "rejected",
                "committed": false
            }));
        }

        let ws = WorkspaceDocumentService::new(
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            wiring.repo.as_ref(),
            &wiring.policy,
        );
        let Some(live_doc) = ws
            .open_document(&doc_id_clone)
            .map_err(ApiError::from_app)?
        else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "DOC_NOT_FOUND",
                "document not found",
                false,
            ));
        };
        let live_fp = fingerprint_topology(&live_doc).unwrap_or_default();
        if let Some(exp_rev) = req.expected_document_revision {
            if live_doc.document_revision != exp_rev {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "EDIT_GATE_CONFLICT",
                    "document revision changed before approval",
                    false,
                ));
            }
        }
        if live_doc.document_revision != run.document_revision || live_fp != run.fingerprint {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "EDIT_GATE_CONFLICT",
                "document changed since MCP proposal was created",
                false,
            ));
        }

        let proposed_val = run.artifact.get("proposed_doc").cloned().ok_or_else(|| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CORRUPT_PROPOSAL",
                "missing proposed_doc in persisted MCP proposal",
                false,
            )
        })?;
        let mut next_doc: ArchitectureDocument =
            serde_json::from_value(proposed_val).map_err(|e| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "CORRUPT_PROPOSAL",
                    e.to_string(),
                    false,
                )
            })?;
        let summary_text = run
            .artifact
            .get("diff")
            .and_then(|d| d.get("patch_summary"))
            .and_then(|s| s.as_str())
            .unwrap_or("Approved MCP proposal from Web Canvas")
            .to_string();

        run.status = "committed".to_string();
        let _ = wiring.repo.save_run(&run);

        next_doc.document_revision = live_doc.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = ws
            .save_document(
                Some(live_doc.document_revision),
                &next_doc,
                &ApprovalActor::WebUser,
                &summary_text,
                now,
            )
            .map_err(ApiError::from_app)?;

        Ok(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": pid_clone,
            "status": "committed",
            "committed": true,
            "document": next_doc,
            "summary": summary,
            "version": version
        }))
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERVER_JOIN",
            err.to_string(),
            false,
        )
    })??;

    state.emit_event(
        "mcp_proposal_decided",
        serde_json::json!({
            "document_id": doc_id,
            "proposal_id": proposal_id,
            "decision": decision
        }),
    );
    Ok(Json(outcome))
}

/// `GET /api/v1/events` — Bounded SSE stream (`schema_version = 1`, max 16 concurrent streams).
pub async fn sse_events_handler(State(state): State<Arc<ServerState>>) -> Response {
    let prev = state.active_sse_streams.fetch_add(1, Ordering::SeqCst);
    if prev >= MAX_CONCURRENT_SSE_STREAMS {
        state.active_sse_streams.fetch_sub(1, Ordering::SeqCst);
        return ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "SSE_STREAM_LIMIT_REACHED",
            format!("maximum concurrent SSE streams ({MAX_CONCURRENT_SSE_STREAMS}) reached"),
            true,
        )
        .into_response();
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Event>(32);
    let mut bcast = state.events_tx.subscribe();
    let _ = tx.try_send(
        Event::default().event("connected").data(
            serde_json::json!({
                "schema_version": 1,
                "event": "connected",
                "data": { "api_version": API_CONTRACT_VERSION }
            })
            .to_string(),
        ),
    );

    tokio::spawn(async move {
        loop {
            match bcast.recv().await {
                Ok(payload) => {
                    if tx
                        .send(Event::default().event("p2a").data(payload))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    Sse::new(SseEventStream { rx, state })
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
        .into_response()
}
