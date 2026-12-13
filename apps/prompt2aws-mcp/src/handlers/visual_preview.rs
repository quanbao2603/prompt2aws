//! Bounded offline PNG visual preview tool (`p2a_render_preview_image`) and binary resource (`M2-1`).
//!
//! Strictly zero-mutation (`ReadOnlyCompute`, zero DB/audit writes, zero filesystem writes),
//! bounded by a `McpSharedState` concurrency semaphore, pixel cap, cancellation checks,
//! and complete serialized JSON-RPC 2.0 frame size (`<= MAX_RESPONSE_BYTES` = 512 KiB).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use p2a_application::render_export_service::{PngPreviewRequest, PngPreviewResult};
use p2a_application::ExportArchitectureService;
use p2a_ports::CancellationCheck;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};
use tokio::sync::OwnedSemaphorePermit;

use crate::handlers::documents::{parse_edge_routing, parse_theme_preset};
use crate::protocol::budget::{
    try_build_binary_resource_frame, try_build_multimodal_tool_frame, MAX_RESPONSE_BYTES,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::tool_router::ToolReplyPayload;
use crate::protocol::{McpExecutionContext, McpSharedState};
use crate::tools::RenderPreviewImageArgs;

pub(crate) const MAX_CONCURRENT_PREVIEW_RENDERS: usize = 2;
const PREVIEW_SEMAPHORE_POLL_MS: u64 = 15;
const PREVIEW_SEMAPHORE_WAIT_MS: u64 = 2_000;

impl McpExecutionContext {
    pub(crate) fn tool_render_preview_image(
        &self,
        args: RenderPreviewImageArgs,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<ToolReplyPayload, ToolExecError> {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        let requested_scale = parse_preview_scale(args.scale)?;
        let theme = parse_theme_preset(args.theme.as_deref())?;
        let edge_routing = parse_edge_routing(args.edge_routing.as_deref())?;
        let page_id = args
            .page_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let _permit = acquire_preview_permit(&self.shared, cancel)?;
        let (doc, source_kind, proposal_id) =
            self.resolve_preview_target(args.document_id.as_deref(), args.proposal_id.as_deref())?;
        let ladder = build_preview_scale_ladder(requested_scale);
        let mut last_oversized = 0usize;

        for (idx, &scale) in ladder.iter().enumerate() {
            let rendered = match self.render_preview_png_at_scale(
                &doc,
                page_id.clone(),
                theme,
                edge_routing,
                scale,
                cancel,
            ) {
                Ok(r) => r,
                Err(err)
                    if err.code == "EXPORT_LIMIT_EXCEEDED"
                        && err.message.contains("max_output_pixels")
                        && idx + 1 < ladder.len() =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            };

            let summary = json!({
                "source_kind": source_kind,
                "document_id": doc.meta.id,
                "proposal_id": proposal_id,
                "document_revision": doc.document_revision,
                "page_id": rendered.layout.page_id,
                "theme": theme,
                "edge_routing": edge_routing,
                "scale_requested": requested_scale,
                "scale_used": rendered.scale_used,
                "scaled_down": (rendered.scale_used - requested_scale).abs() > 0.001,
                "width": rendered.width_px,
                "height": rendered.height_px,
                "byte_len": rendered.output.bytes.len(),
                "mime_type": "image/png"
            });
            match try_build_multimodal_tool_frame(
                req_id,
                summary,
                &rendered.output.bytes,
                "image/png",
            ) {
                Ok(frame) => return Ok(ToolReplyPayload::PrebuiltMultimodal(frame)),
                Err(bytes) => last_oversized = bytes,
            }
        }

        Err(preview_too_large_error(last_oversized))
    }

    pub(crate) fn render_preview_png_resource(
        &self,
        doc_id: &str,
        uri: &str,
        query: &BTreeMap<String, String>,
        req_id: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled().into_rpc_pair());
        }
        let explicit_scale = match query.get("scale") {
            Some(raw) => Some(raw.trim().parse::<f32>().map_err(|_| {
                ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    "invalid 'scale' query parameter; expected float in 0.5..=2.0",
                )
                .into_rpc_pair()
            })?),
            None => None,
        };
        let requested_scale =
            parse_preview_scale(explicit_scale).map_err(ToolExecError::into_rpc_pair)?;
        let theme = parse_theme_preset(query.get("theme").map(String::as_str))
            .map_err(ToolExecError::into_rpc_pair)?;
        let edge_routing = parse_edge_routing(query.get("edge_routing").map(String::as_str))
            .map_err(ToolExecError::into_rpc_pair)?;
        let page_id = query
            .get("page_id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let _permit =
            acquire_preview_permit(&self.shared, cancel).map_err(ToolExecError::into_rpc_pair)?;
        let doc = self
            .open_document_or_not_found(doc_id)
            .map_err(ToolExecError::into_rpc_pair)?;
        let ladder = build_preview_scale_ladder(requested_scale);
        let mut last_oversized = 0usize;

        for (idx, &scale) in ladder.iter().enumerate() {
            let rendered = match self.render_preview_png_at_scale(
                &doc,
                page_id.clone(),
                theme,
                edge_routing,
                scale,
                cancel,
            ) {
                Ok(r) => r,
                Err(err)
                    if err.code == "EXPORT_LIMIT_EXCEEDED"
                        && err.message.contains("max_output_pixels")
                        && idx + 1 < ladder.len() =>
                {
                    continue;
                }
                Err(err) => return Err(err.into_rpc_pair()),
            };

            match try_build_binary_resource_frame(req_id, uri, "image/png", &rendered.output.bytes)
            {
                Ok(frame) => return Ok(frame),
                Err(bytes) => last_oversized = bytes,
            }
        }

        Err(preview_too_large_error(last_oversized).into_rpc_pair())
    }

    fn resolve_preview_target(
        &self,
        raw_doc_id: Option<&str>,
        raw_prop_id: Option<&str>,
    ) -> Result<(ArchitectureDocument, &'static str, Option<String>), ToolExecError> {
        let doc_id = normalize_optional_target_id(raw_doc_id, "document_id")?;
        let prop_id = normalize_optional_target_id(raw_prop_id, "proposal_id")?;
        match (doc_id, prop_id) {
            (Some(did), None) => {
                let doc = self.open_document_or_not_found(did)?;
                Ok((doc, "live_document", None))
            }
            (None, Some(pid)) => {
                let now = unix_now_secs();
                let bundle = self
                    .shared
                    .services
                    .runtime_runs
                    .preview_mcp_proposal_workspace(None, pid, now)
                    .map_err(ToolExecError::from_app_err)?;
                match bundle.status.as_str() {
                    "expired" => {
                        return Err(ToolExecError::policy_denied(
                            "PROPOSAL_EXPIRED",
                            format!("proposal '{pid}' has expired"),
                        ));
                    }
                    "pending_approval" | "approved_by_human" => {}
                    other => {
                        return Err(ToolExecError::conflict(
                            "PROPOSAL_ALREADY_DECIDED",
                            format!("proposal '{pid}' cannot be previewed (status='{other}')"),
                        ));
                    }
                }
                if !bundle.is_pre_document_draft {
                    let live_doc = self.open_document_or_not_found(&bundle.document_id)?;
                    let live_fp = fingerprint_topology(&live_doc)
                        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
                    if live_doc.document_revision != bundle.base_revision
                        || live_fp != bundle.fingerprint
                    {
                        return Err(ToolExecError::conflict(
                            "PROPOSAL_STALE",
                            format!(
                                "proposal '{pid}' is stale against live document '{}' (base_revision={}, live_revision={})",
                                bundle.document_id, bundle.base_revision, live_doc.document_revision
                            ),
                        ));
                    }
                } else if self
                    .shared
                    .services
                    .workspace()
                    .open_document(&bundle.document_id)
                    .map_err(ToolExecError::from_app_err)?
                    .is_some()
                {
                    return Err(ToolExecError::conflict(
                        "PROPOSAL_STALE",
                        format!(
                            "pre-document proposal '{pid}' is stale: document '{}' already exists in workspace",
                            bundle.document_id
                        ),
                    ));
                }
                let doc = bundle.proposed_document.ok_or_else(|| {
                    ToolExecError::invalid_input(
                        "PROPOSAL_HAS_NO_DIAGRAM",
                        format!(
                            "proposal '{pid}' (kind '{}') has no diagram topology to render",
                            bundle.kind
                        ),
                    )
                })?;
                Ok((doc, "proposal", Some(pid.to_string())))
            }
            _ => Err(ToolExecError::invalid_input(
                "INVALID_PREVIEW_TARGET",
                "provide exactly one of 'document_id' or 'proposal_id' (mutually exclusive)",
            )),
        }
    }

    fn render_preview_png_at_scale(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<String>,
        theme: ThemePreset,
        edge_routing: EdgeRoutingStyle,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ToolExecError> {
        let snap = self.shared.services.catalog.snapshot();
        let assets = self.shared.services.catalog.icon_asset_provider();
        let req = PngPreviewRequest {
            page_id,
            theme,
            edge_routing,
            scale,
            ..Default::default()
        };
        ExportArchitectureService::new(&snap)
            .export_png_preview_cancellable(doc, &req, &assets, cancel)
            .map_err(ToolExecError::from_app_err)
    }
}

fn normalize_optional_target_id<'a>(
    raw: Option<&'a str>,
    field: &str,
) -> Result<Option<&'a str>, ToolExecError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Err(ToolExecError::invalid_input(
                    "INVALID_PREVIEW_TARGET",
                    format!("'{field}' must not be blank when supplied"),
                ))
            } else {
                Ok(Some(trimmed))
            }
        }
    }
}

fn parse_preview_scale(raw: Option<f32>) -> Result<f32, ToolExecError> {
    let scale = raw.unwrap_or(1.0);
    if !scale.is_finite() || !(0.5..=2.0).contains(&scale) {
        return Err(ToolExecError::invalid_input(
            "UNSUPPORTED_OPTION",
            "preview png scale factor must be finite and within 0.5..=2.0",
        ));
    }
    Ok(scale)
}

pub(crate) fn build_preview_scale_ladder(requested: f32) -> Vec<f32> {
    let mut ladder = vec![requested];
    for step in [0.75_f32, 0.5_f32] {
        if step < requested - 0.001 {
            ladder.push(step);
        }
    }
    ladder
}

fn acquire_preview_permit(
    shared: &McpSharedState,
    cancel: &dyn CancellationCheck,
) -> Result<OwnedSemaphorePermit, ToolExecError> {
    acquire_from_semaphore(
        &shared.preview_semaphore,
        cancel,
        Duration::from_millis(PREVIEW_SEMAPHORE_WAIT_MS),
    )
}

fn acquire_from_semaphore(
    semaphore: &std::sync::Arc<tokio::sync::Semaphore>,
    cancel: &dyn CancellationCheck,
    max_wait: Duration,
) -> Result<OwnedSemaphorePermit, ToolExecError> {
    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        if let Ok(permit) = semaphore.clone().try_acquire_owned() {
            return Ok(permit);
        }
        if started.elapsed() >= max_wait {
            return Err(ToolExecError::new(
                "PREVIEW_RENDER_BUSY",
                "preview renderer concurrency limit reached; retry shortly",
                true,
                -32000,
            ));
        }
        std::thread::sleep(Duration::from_millis(PREVIEW_SEMAPHORE_POLL_MS));
    }
}

fn preview_too_large_error(actual_bytes: usize) -> ToolExecError {
    ToolExecError::new(
        "PREVIEW_IMAGE_TOO_LARGE",
        format!(
            "PREVIEW_IMAGE_TOO_LARGE: rendered PNG JSON-RPC frame ({actual_bytes} bytes) exceeds {MAX_RESPONSE_BYTES} byte limit even at scale 0.5; use p2a_export_architecture to export a PNG or SVG file to the workspace"
        ),
        false,
        -32000,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use p2a_ports::AtomicCancelFlag;
    use serde_json::json;

    use super::{
        acquire_from_semaphore, build_preview_scale_ladder, preview_too_large_error,
        MAX_CONCURRENT_PREVIEW_RENDERS,
    };
    use crate::protocol::budget::{
        try_build_binary_resource_frame, try_build_multimodal_tool_frame, MAX_RESPONSE_BYTES,
    };

    #[test]
    fn frame_budget_measures_complete_json_rpc_not_raw_340k_heuristic() {
        // 395 KiB raw PNG * 4/3 base64 > 512 KiB complete JSON-RPC frame, even under naive 400k.
        let raw_bytes = vec![0x89_u8; 395_000];
        let req_id = json!(42);
        let tool_err = try_build_multimodal_tool_frame(
            &req_id,
            json!({ "width": 100, "height": 100 }),
            &raw_bytes,
            "image/png",
        );
        assert!(tool_err.is_err());
        assert!(tool_err.err().is_some_and(|n| n > MAX_RESPONSE_BYTES));

        let res_err = try_build_binary_resource_frame(
            &req_id,
            "p2a://documents/doc/preview.png",
            "image/png",
            &raw_bytes,
        );
        assert!(res_err.is_err());
        assert!(res_err.err().is_some_and(|n| n > MAX_RESPONSE_BYTES));

        let err = preview_too_large_error(600_000);
        assert_eq!(err.code, "PREVIEW_IMAGE_TOO_LARGE");
        assert!(err.message.contains("p2a_export_architecture"));
        assert_eq!(build_preview_scale_ladder(2.0), vec![2.0, 0.75, 0.5]);
        assert_eq!(build_preview_scale_ladder(0.75), vec![0.75, 0.5]);
    }

    #[test]
    fn preview_semaphore_bounds_concurrency_and_honors_cancel() {
        let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PREVIEW_RENDERS));
        let p1 = sem.clone().try_acquire_owned();
        let p2 = sem.clone().try_acquire_owned();
        assert_eq!(MAX_CONCURRENT_PREVIEW_RENDERS, 2);
        assert!(p1.is_ok() && p2.is_ok());

        let cancel = AtomicCancelFlag::new();
        let busy = acquire_from_semaphore(&sem, &cancel, Duration::from_millis(35));
        assert!(busy
            .as_ref()
            .is_err_and(|e| e.code == "PREVIEW_RENDER_BUSY"));

        cancel.cancel();
        let cancelled = acquire_from_semaphore(&sem, &cancel, Duration::from_secs(1));
        assert!(cancelled.as_ref().is_err_and(|e| e.code == "CANCELLED"));

        drop(p1);
        drop(p2);
    }
}
