//! SARIF 2.1.0 and multi-page SVG/PNG ZIP bundle export helpers for `p2a_export_architecture` (`P2-2`, `S2-7`).

use std::io::{Cursor, Write as _};

use p2a_application::{
    CanonicalExportFormat, DocumentExportRequest, DocumentQueries, ExportArchitectureRequest,
    ExportFormat, GovernanceDriftFacade, GovernanceReportService, MultipageBundleRequest,
    RenderExportFacade, ReviewDocumentRequest, DETERMINISTIC_ZIP_DOS_DATE_TIME,
    MONTHLY_BUDGET_ENFORCED,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::budget::whitelist_provenance;
use crate::handlers::proposal_store::open_document_or_not_found;
use crate::rpc_framing::{unix_now_secs, ToolExecError};
use crate::state::McpPolicyView;
use crate::tools::{EdgeRoutingArg, ExportArchitectureArgs, ThemePresetArg};

/// Narrow dependencies for `p2a_export_architecture` (`S4-2`).
pub(crate) struct ExportArchitectureDeps<'a> {
    pub queries: DocumentQueries<'a>,
    pub render_export: RenderExportFacade<'a>,
    pub governance: GovernanceDriftFacade<'a>,
    pub policy_guard: McpPolicyView<'a>,
    pub actor: &'a ApprovalActor,
}

const EXPORTER_VERSION: &str = "p2a-export/1";

pub(crate) struct BundledExportResult {
    pub format: String,
    pub bytes: Vec<u8>,
    pub provenance: Value,
}

pub(crate) struct ZipBundleExportOptions<'a> {
    pub bundle_fmt: &'a str,
    pub theme: ThemePreset,
    pub scale: f32,
    pub strict_aws: bool,
}

pub(crate) fn export_sarif_output(
    governance: &GovernanceDriftFacade<'_>,
    queries: &DocumentQueries<'_>,
    policy_guard: McpPolicyView<'_>,
    doc: &ArchitectureDocument,
) -> Result<BundledExportResult, ToolExecError> {
    let policy = policy_guard.effective_policy();
    let waivers = policy_guard.resolve_trusted_waivers(doc.document_revision, None)?;
    let now = unix_now_secs();
    let bundle = governance
        .review_document_with_budget_policy(ReviewDocumentRequest {
            doc,
            policy_budget_usd: policy.governance_monthly_budget_usd,
            request_budget_usd: None,
            waivers,
            now_epoch_secs: now,
            strict_guardrails: false,
            include_not_applicable: false,
        })
        .map_err(ToolExecError::from_app_err)?;
    let artifact_uri = GovernanceReportService::doc_artifact_uri(&doc.meta.id);
    let sarif_doc = governance.reports().build_bundle_sarif(
        &bundle,
        &artifact_uri,
        policy.governance_monthly_budget_usd,
        MONTHLY_BUDGET_ENFORCED,
    );
    let bytes = serde_json::to_vec_pretty(&sarif_doc).map_err(|e| {
        ToolExecError::internal("SERIALIZE_ERROR", format!("SARIF serialize failed: {e}"))
    })?;
    let provenance = build_bundle_provenance(queries, doc, "sarif", &bytes)?;
    Ok(BundledExportResult {
        format: "sarif".to_string(),
        bytes,
        provenance,
    })
}

pub(crate) fn export_zip_bundle_output(
    render_export: &RenderExportFacade<'_>,
    queries: &DocumentQueries<'_>,
    doc: &ArchitectureDocument,
    opts: ZipBundleExportOptions<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<BundledExportResult, ToolExecError> {
    let (page_format, file_extension) = if opts.bundle_fmt == "png_zip" {
        if !opts.scale.is_finite() || !(1.0..=4.0).contains(&opts.scale) {
            return Err(ToolExecError::invalid_input(
                "UNSUPPORTED_OPTION",
                "png_zip scale factor must be finite and within 1.0..=4.0",
            ));
        }
        (ExportFormat::Png, "png".to_string())
    } else {
        (ExportFormat::Svg, "svg".to_string())
    };

    let prepared = render_export
        .prepare_multipage_bundle(
            doc,
            &MultipageBundleRequest {
                bundle_format_label: opts.bundle_fmt.to_string(),
                page_format,
                file_extension,
                theme: opts.theme,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                png_scale: opts.scale,
                strict_aws: opts.strict_aws,
                generated_by: format!("prompt2aws-mcp/{}", env!("CARGO_PKG_VERSION")),
            },
            cancel,
        )
        .map_err(ToolExecError::from_app_err)?;

    let (y, m, d, hh, mm, ss) = DETERMINISTIC_ZIP_DOS_DATE_TIME;
    let deterministic_dt = DateTime::from_date_and_time(y, m, d, hh, mm, ss).unwrap_or_default();
    let opts_zip = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(deterministic_dt);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (filename, bytes) in &prepared.ordered_entries {
            writer
                .start_file(filename, opts_zip)
                .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
            writer
                .write_all(bytes)
                .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
        }
        writer
            .finish()
            .map_err(|e| ToolExecError::internal("EXPORT_ZIP_FAILED", e.to_string()))?;
    }

    let zip_bytes = cursor.into_inner();
    let provenance = build_bundle_provenance(queries, doc, opts.bundle_fmt, &zip_bytes)?;
    Ok(BundledExportResult {
        format: opts.bundle_fmt.to_string(),
        bytes: zip_bytes,
        provenance,
    })
}

fn build_bundle_provenance(
    queries: &DocumentQueries<'_>,
    doc: &ArchitectureDocument,
    asset_mode: &str,
    bytes: &[u8],
) -> Result<Value, ToolExecError> {
    let topo_fp = fingerprint_topology(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let full_fp = fingerprint_full(doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
    let summary = queries.catalog_summary();
    let digest = Sha256::digest(bytes);
    Ok(json!({
        "exporter_version": EXPORTER_VERSION,
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "page_id": "all",
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "layout_version": 1u32,
        "options_hash": hex::encode(digest),
        "catalog_content_hash": summary.content_hash,
        "asset_mode": asset_mode,
        "icons_embedded": 0usize,
        "icons_fallback": 0usize,
    }))
}

pub(crate) fn export_architecture(
    deps: ExportArchitectureDeps<'_>,
    args: ExportArchitectureArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let rel_path = deps
        .policy_guard
        .check_export_path(&args.out_relative_path)?;
    let doc = open_document_or_not_found(&deps.queries, &args.document_id)?;
    let theme = args
        .theme
        .map_or(ThemePreset::AwsOfficial, ThemePresetArg::into_preset);
    let edge_routing = args
        .edge_routing
        .map_or(EdgeRoutingStyle::Orthogonal, EdgeRoutingArg::into_style);
    let scale = args.scale.unwrap_or(1.0);
    let fmt_key = args.format.as_str().to_string();

    let (out_format, out_bytes, out_prov) = match fmt_key.as_str() {
        "yaml" | "json" | "drawio_multipage" | "pdf_multipage" => {
            let canon_fmt = match fmt_key.as_str() {
                "yaml" => CanonicalExportFormat::Yaml,
                "json" => CanonicalExportFormat::Json,
                "pdf_multipage" => CanonicalExportFormat::PdfMultipage,
                _ => CanonicalExportFormat::DrawioMultipage,
            };
            if canon_fmt != CanonicalExportFormat::PdfMultipage && theme != ThemePreset::AwsOfficial
            {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    format!("format '{fmt_key}' supports only the default aws_official theme"),
                ));
            }
            if edge_routing != EdgeRoutingStyle::Orthogonal {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    format!("format '{fmt_key}' supports only the default orthogonal edge_routing"),
                ));
            }
            if canon_fmt == CanonicalExportFormat::PdfMultipage
                && (!scale.is_finite() || !(1.0..=4.0).contains(&scale))
            {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    "pdf_multipage scale factor must be finite and within 1.0..=4.0",
                ));
            }
            let res = deps
                .render_export
                .export_document_with_scale(
                    &doc,
                    &DocumentExportRequest {
                        format: canon_fmt,
                        theme,
                        strict_aws: args.strict_aws.unwrap_or(false),
                        block_on_errors: args.block_on_errors.unwrap_or(false),
                        scale,
                    },
                    scale,
                    cancel,
                )
                .map_err(ToolExecError::from_app_err)?;
            (
                res.output.format,
                res.output.bytes,
                json!(res.output.provenance),
            )
        }
        "svg" | "png" | "pdf" | "drawio" | "drawio_xml" | "drawio-xml" | "mermaid" => {
            let format = match fmt_key.as_str() {
                "svg" => ExportFormat::Svg,
                "png" => ExportFormat::Png,
                "pdf" => ExportFormat::Pdf,
                "drawio" | "drawio_xml" | "drawio-xml" => ExportFormat::Drawio,
                _ => ExportFormat::Mermaid,
            };
            if matches!(format, ExportFormat::Png | ExportFormat::Pdf) {
                if !scale.is_finite() || !(1.0..=4.0).contains(&scale) {
                    return Err(ToolExecError::invalid_input(
                        "UNSUPPORTED_OPTION",
                        format!("{fmt_key} scale factor must be finite and within 1.0..=4.0"),
                    ));
                }
            } else if matches!(format, ExportFormat::Mermaid | ExportFormat::Drawio)
                && theme != ThemePreset::AwsOfficial
            {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    format!("format '{fmt_key}' supports only the default aws_official theme"),
                ));
            }
            if format == ExportFormat::Mermaid && edge_routing != EdgeRoutingStyle::Orthogonal {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    format!("format '{fmt_key}' supports only the default orthogonal edge_routing"),
                ));
            }
            let mut req = ExportArchitectureRequest {
                format,
                page_id: args.page_id,
                theme,
                edge_routing,
                ..Default::default()
            };
            req.validator_options.strict_aws = args.strict_aws.unwrap_or(false);
            let out = deps
                .render_export
                .export_architecture_with_scale(&doc, &req, Some(scale), cancel)
                .map_err(ToolExecError::from_app_err)?
                .output;
            (out.format, out.bytes, json!(out.provenance))
        }
        "sarif" => {
            if args.scale.is_some_and(|s| (s - 1.0).abs() > f32::EPSILON) {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    "format 'sarif' does not support custom raster scale",
                ));
            }
            let bundled =
                export_sarif_output(&deps.governance, &deps.queries, deps.policy_guard, &doc)?;
            (bundled.format, bundled.bytes, bundled.provenance)
        }
        "svg_zip" | "png_zip" => {
            if edge_routing != EdgeRoutingStyle::Orthogonal {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_OPTION",
                    format!("format '{fmt_key}' supports only the default orthogonal edge_routing"),
                ));
            }
            let bundled = export_zip_bundle_output(
                &deps.render_export,
                &deps.queries,
                &doc,
                ZipBundleExportOptions {
                    bundle_fmt: fmt_key.as_str(),
                    theme,
                    scale,
                    strict_aws: args.strict_aws.unwrap_or(false),
                },
                cancel,
            )?;
            (bundled.format, bundled.bytes, bundled.provenance)
        }
        other => {
            return Err(ToolExecError::invalid_input(
                "UNSUPPORTED_FORMAT",
                format!("unsupported export format '{other}'"),
            ))
        }
    };

    // Strictly confine output inside workspace allowlist and write atomically.
    // Never return absolute OS filesystem paths; return strictly workspace-relative paths.
    let rel_path = deps
        .policy_guard
        .write_export_bytes(&rel_path, &out_bytes)?;

    deps.policy_guard.audit(
        deps.actor,
        Some(&doc.meta.id),
        "mcp_export_architecture",
        "succeeded",
        json!({
            "format": out_format,
            "relative_path": rel_path,
            "byte_len": out_bytes.len(),
            "theme": theme,
            "edge_routing": edge_routing,
            "scale": scale
        }),
        unix_now_secs(),
    )?;

    Ok(json!({
        "status": "exported",
        "format": out_format,
        "byte_len": out_bytes.len(),
        "theme": theme,
        "edge_routing": edge_routing,
        "scale": scale,
        "relative_path": rel_path,
        "output_path": rel_path,
        "provenance": whitelist_provenance(out_prov)
    }))
}

pub(crate) fn parse_theme_preset(raw: Option<&str>) -> Result<ThemePreset, ToolExecError> {
    RenderExportFacade::parse_theme(raw).map_err(ToolExecError::from_app_err)
}

pub(crate) fn parse_edge_routing(raw: Option<&str>) -> Result<EdgeRoutingStyle, ToolExecError> {
    RenderExportFacade::parse_edge_routing(raw).map_err(ToolExecError::from_app_err)
}
