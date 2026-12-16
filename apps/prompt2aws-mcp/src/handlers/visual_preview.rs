//! Bounded offline PNG visual preview tool (`p2a_render_preview_image`) and binary resource (`M2-1`, `S4-2`).
//!
//! Strictly zero-mutation (`ReadOnlyCompute`, zero DB/audit writes, zero filesystem writes),
//! bounded by `McpProgressTracker`'s concurrency semaphore, pixel cap, cancellation checks,
//! and complete serialized JSON-RPC 2.0 frame size (`<= MAX_RESPONSE_BYTES` = 512 KiB).

use std::collections::BTreeMap;
use std::time::Duration;

use p2a_application::{
    DocumentQueries, PngPreviewRequest, PngPreviewResult, ProposalWorkflowFacade,
    RenderExportFacade,
};
use p2a_ports::CancellationCheck;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::ArchitectureDocument;
use serde_json::{json, Value};
use tokio::sync::OwnedSemaphorePermit;

use crate::handlers::documents::open_document_or_not_found;
use crate::handlers::export_bundle::{parse_edge_routing, parse_theme_preset};
use crate::handlers::visual_preview_target::resolve_preview_target;
use crate::protocol::budget::{
    try_build_binary_resource_frame, try_build_multimodal_tool_frame_for_era, MAX_RESPONSE_BYTES,
};
use crate::protocol::era::ProtocolEra;
use crate::protocol::progress_tracker::McpProgressTracker;
use crate::protocol::rpc_framing::ToolExecError;
use crate::protocol::tool_router::ToolReplyPayload;
use crate::protocol::McpCancelSignal;
use crate::tools::{EdgeRoutingArg, RenderPreviewImageArgs, ThemePresetArg};

#[cfg(test)]
pub(crate) use crate::protocol::progress_tracker::MAX_CONCURRENT_PREVIEW_RENDERS;

const PREVIEW_SEMAPHORE_WAIT_MS: u64 = 2_000;

pub(crate) struct PreviewPngResourceReq<'a> {
    pub doc_id: &'a str,
    pub uri: &'a str,
    pub query: &'a BTreeMap<String, String>,
    pub req_id: &'a Value,
}

pub(crate) async fn acquire_preview_permit_async(
    progress: &McpProgressTracker,
    cancel: &McpCancelSignal,
) -> Result<OwnedSemaphorePermit, ToolExecError> {
    acquire_from_semaphore_async(
        progress.preview_semaphore(),
        cancel,
        Duration::from_millis(PREVIEW_SEMAPHORE_WAIT_MS),
    )
    .await
}

async fn acquire_from_semaphore_async(
    semaphore: &std::sync::Arc<tokio::sync::Semaphore>,
    cancel: &McpCancelSignal,
    max_wait: Duration,
) -> Result<OwnedSemaphorePermit, ToolExecError> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled());
    }
    if let Ok(permit) = semaphore.clone().try_acquire_owned() {
        return Ok(permit);
    }
    tokio::select! {
        biased;
        _ = cancel.notified() => Err(ToolExecError::cancelled()),
        res = semaphore.clone().acquire_owned() => res.map_err(|_| {
            ToolExecError::new(
                "PREVIEW_RENDER_BUSY",
                "preview renderer semaphore closed",
                false,
                -32000,
            )
        }),
        _ = tokio::time::sleep(max_wait) => Err(ToolExecError::new(
            "PREVIEW_RENDER_BUSY",
            "preview renderer concurrency limit reached; retry shortly",
            true,
            -32000,
        )),
    }
}

pub(crate) fn render_preview_image_with_permit(
    queries: &DocumentQueries<'_>,
    proposals: &ProposalWorkflowFacade<'_>,
    render_export: &RenderExportFacade<'_>,
    args: RenderPreviewImageArgs,
    req_id: &Value,
    era: ProtocolEra,
    cancel: &dyn CancellationCheck,
) -> Result<ToolReplyPayload, ToolExecError> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled());
    }
    let requested_scale = parse_preview_scale(args.scale)?;
    let theme = args
        .theme
        .map_or(ThemePreset::AwsOfficial, ThemePresetArg::into_preset);
    let edge_routing = args
        .edge_routing
        .map_or(EdgeRoutingStyle::Orthogonal, EdgeRoutingArg::into_style);
    let page_id = args
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (doc, source_kind, proposal_id) = resolve_preview_target(
        queries,
        proposals,
        args.document_id.as_deref(),
        args.proposal_id.as_deref(),
    )?;
    let ladder = build_preview_scale_ladder(requested_scale);
    let mut last_oversized = 0usize;

    for (idx, &scale) in ladder.iter().enumerate() {
        let rendered = match render_preview_png_at_scale(
            render_export,
            &doc,
            PngPreviewRequest {
                page_id: page_id.clone(),
                theme,
                edge_routing,
                scale,
                ..Default::default()
            },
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
        match try_build_multimodal_tool_frame_for_era(
            req_id,
            era,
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
    queries: &DocumentQueries<'_>,
    render_export: &RenderExportFacade<'_>,
    progress: &McpProgressTracker,
    req: PreviewPngResourceReq<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, (i32, String)> {
    let _permit = try_acquire_preview_permit_nonblocking(progress, cancel)
        .map_err(ToolExecError::into_rpc_pair)?;
    render_preview_png_resource_with_permit(queries, render_export, req, cancel)
}

pub(crate) fn render_preview_png_resource_with_permit(
    queries: &DocumentQueries<'_>,
    render_export: &RenderExportFacade<'_>,
    req: PreviewPngResourceReq<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, (i32, String)> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled().into_rpc_pair());
    }
    let explicit_scale = match req.query.get("scale") {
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
    let theme = parse_theme_preset(req.query.get("theme").map(String::as_str))
        .map_err(ToolExecError::into_rpc_pair)?;
    let edge_routing = parse_edge_routing(req.query.get("edge_routing").map(String::as_str))
        .map_err(ToolExecError::into_rpc_pair)?;
    let page_id = req
        .query
        .get("page_id")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let doc =
        open_document_or_not_found(queries, req.doc_id).map_err(ToolExecError::into_rpc_pair)?;
    let ladder = build_preview_scale_ladder(requested_scale);
    let mut last_oversized = 0usize;

    for (idx, &scale) in ladder.iter().enumerate() {
        let rendered = match render_preview_png_at_scale(
            render_export,
            &doc,
            PngPreviewRequest {
                page_id: page_id.clone(),
                theme,
                edge_routing,
                scale,
                ..Default::default()
            },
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

        match try_build_binary_resource_frame(
            req.req_id,
            req.uri,
            "image/png",
            &rendered.output.bytes,
        ) {
            Ok(frame) => return Ok(frame),
            Err(bytes) => last_oversized = bytes,
        }
    }

    Err(preview_too_large_error(last_oversized).into_rpc_pair())
}

fn render_preview_png_at_scale(
    render_export: &RenderExportFacade<'_>,
    doc: &ArchitectureDocument,
    req: PngPreviewRequest,
    cancel: &dyn CancellationCheck,
) -> Result<PngPreviewResult, ToolExecError> {
    render_export
        .export_png_preview(doc, &req, cancel)
        .map_err(ToolExecError::from_app_err)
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

fn try_acquire_preview_permit_nonblocking(
    progress: &McpProgressTracker,
    cancel: &dyn CancellationCheck,
) -> Result<OwnedSemaphorePermit, ToolExecError> {
    if cancel.is_cancelled() {
        return Err(ToolExecError::cancelled());
    }
    progress
        .preview_semaphore()
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            ToolExecError::new(
                "PREVIEW_RENDER_BUSY",
                "preview renderer concurrency limit reached; retry shortly",
                true,
                -32000,
            )
        })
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
    .with_recovery(
        "Export a workspace PNG or SVG file using p2a_export_architecture instead of an inline preview frame.",
        Some("p2a_export_architecture"),
        Some(json!({ "actual_bytes": actual_bytes, "max_bytes": MAX_RESPONSE_BYTES })),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::json;

    use super::{
        acquire_from_semaphore_async, build_preview_scale_ladder, preview_too_large_error,
        MAX_CONCURRENT_PREVIEW_RENDERS,
    };
    use crate::protocol::budget::{
        try_build_binary_resource_frame, try_build_multimodal_tool_frame, MAX_RESPONSE_BYTES,
    };
    use crate::protocol::McpCancelSignal;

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

    #[tokio::test]
    async fn preview_semaphore_bounds_concurrency_and_honors_cancel() {
        let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PREVIEW_RENDERS));
        let p1 = sem.clone().try_acquire_owned();
        let p2 = sem.clone().try_acquire_owned();
        assert_eq!(MAX_CONCURRENT_PREVIEW_RENDERS, 2);
        assert!(p1.is_ok() && p2.is_ok());

        let cancel = McpCancelSignal::new();
        let busy = acquire_from_semaphore_async(&sem, &cancel, Duration::from_millis(25)).await;
        assert!(busy
            .as_ref()
            .is_err_and(|e| e.code == "PREVIEW_RENDER_BUSY"));

        cancel.cancel();
        let cancelled = acquire_from_semaphore_async(&sem, &cancel, Duration::from_secs(1)).await;
        assert!(cancelled.as_ref().is_err_and(|e| e.code == "CANCELLED"));

        drop(p1);
        drop(p2);
    }
}
