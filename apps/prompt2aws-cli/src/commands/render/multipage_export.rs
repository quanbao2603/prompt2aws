//! Multi-page directory export handlers for `render --all-pages` (single and multi-format).

use std::path::Path;

use p2a_application::ExportFormat;
use p2a_schema::ArchitectureDocument;

use super::output::{emit_json_report, RenderedArtifactMeta};
use super::zip_bundle::{export_all_pages_dir, export_all_pages_multi_dir, MultiPageBundleParams};
use super::{CliExportFormat, RenderArgs};
use crate::commands::CliFailure;
use crate::composition_builders::{CliOutputWriter, CliReadAccess};

fn single_page_bundle_spec(
    format: CliExportFormat,
) -> Result<(&'static str, ExportFormat, &'static str, &'static str), CliFailure> {
    let page_fmt = format.as_single_page().ok_or_else(|| {
        CliFailure::runtime(
            "--all-pages supports single-page formats (svg, png, pdf, drawio, mermaid)",
        )
    })?;
    Ok(match page_fmt {
        ExportFormat::Svg => ("svg-dir", page_fmt, "svg", "svg"),
        ExportFormat::Png => ("png-dir", page_fmt, "png", "png"),
        ExportFormat::Pdf => ("pdf-dir", page_fmt, "pdf", "pdf"),
        ExportFormat::Drawio => ("drawio-dir", page_fmt, "drawio", "drawio"),
        ExportFormat::Mermaid => ("mermaid-dir", page_fmt, "mmd", "mermaid"),
    })
}

fn build_bundle_params(
    args: &RenderArgs,
    bundle_format: &'static str,
    page_format: ExportFormat,
    ext: &'static str,
) -> Result<MultiPageBundleParams, CliFailure> {
    Ok(MultiPageBundleParams {
        bundle_format,
        page_format,
        ext,
        theme: args.theme.parse_with_facade()?,
        edge_routing: args.edge_routing.parse_with_facade()?,
        explicit_scale: args.scale,
        scale: args.scale.unwrap_or(1.0),
        strict_aws: args.strict_aws,
    })
}

pub(crate) fn run_all_pages_export(
    runtime: &dyn CliReadAccess,
    writer: &CliOutputWriter,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    format: CliExportFormat,
    dir: &Path,
) -> Result<RenderedArtifactMeta, CliFailure> {
    let (bundle_format, page_fmt, ext, _) = single_page_bundle_spec(format)?;
    let params = build_bundle_params(args, bundle_format, page_fmt, ext)?;
    let summary = export_all_pages_dir(runtime, writer, doc, &params, dir)?;
    emit_json_report(
        args.json_report,
        serde_json::json!({
            "format": bundle_format,
            "out_dir": dir,
            "page_count": summary.page_count,
            "total_bytes": summary.byte_len,
            "fidelity": summary.fidelity,
            "warnings": summary.warnings,
        }),
    )?;
    Ok(RenderedArtifactMeta {
        format: bundle_format,
        page_id: "*".to_string(),
        artifact_sha256: summary.sha256,
        artifact_bytes: summary.byte_len,
        catalog_content_hash: runtime.read_services().catalog_summary().content_hash,
    })
}

pub(crate) fn run_all_pages_multi_export(
    runtime: &dyn CliReadAccess,
    writer: &CliOutputWriter,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    dir: &Path,
) -> Result<RenderedArtifactMeta, CliFailure> {
    let mut specs = Vec::with_capacity(args.format.len());
    for &fmt in &args.format {
        let (bundle_format, page_fmt, ext, subdir) = single_page_bundle_spec(fmt)?;
        specs.push((
            subdir,
            build_bundle_params(args, bundle_format, page_fmt, ext)?,
        ));
    }
    let summary = export_all_pages_multi_dir(runtime, writer, doc, &specs, dir)?;
    let exports_json: Vec<serde_json::Value> = summary
        .entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "format": e.format,
                "subdir": e.subdir,
                "page_count": e.summary.page_count,
                "total_bytes": e.summary.byte_len,
                "fidelity": e.summary.fidelity,
                "warnings": e.summary.warnings,
            })
        })
        .collect();
    emit_json_report(
        args.json_report,
        serde_json::json!({
            "format": "multi-dir",
            "out_dir": dir,
            "exports": exports_json,
            "total_bytes": summary.total_bytes,
            "warnings": summary.warnings,
        }),
    )?;
    Ok(RenderedArtifactMeta {
        format: "multi-dir",
        page_id: "*".to_string(),
        artifact_sha256: summary.sha256,
        artifact_bytes: summary.total_bytes,
        catalog_content_hash: runtime.read_services().catalog_summary().content_hash,
    })
}
