//! Output formatting, artifact writing, and JSON report emission for `layout` and `render`.

use std::path::Path;

use p2a_application::{
    ApplicationError, CanonicalExportFormat, DocumentExportRequest, ExportArchitectureRequest,
    ExportFormat,
};
use p2a_layout::{LayoutOptions, LayoutResult};
use p2a_ports::NeverCancelled;
use p2a_schema::ArchitectureDocument;

use super::{EdgeRoutingArg, RenderArgs};
use crate::commands::output::write_output_artifact;
use crate::commands::zip_bundle::{export_all_pages_dir, export_zip_bundle, MultiPageBundleParams};
use crate::commands::CliFailure;
use crate::composition::CliRuntime;

pub(super) fn map_layout_app_error(err: ApplicationError) -> CliFailure {
    if let ApplicationError::ValidationBlocked { report } = &err {
        for issue in report.errors() {
            eprintln!(
                "ERROR   [{}] @ {}: {}",
                issue.code, issue.path, issue.message
            );
        }
    }
    CliFailure::from_application_error(&err)
}

pub(super) fn emit_layout_stdout(
    document_id: &str,
    layouts: &[LayoutResult],
    json: bool,
    metrics: bool,
) -> Result<(), CliFailure> {
    if json {
        let pretty = if layouts.len() == 1 {
            serde_json::to_string_pretty(&layouts[0])
        } else {
            serde_json::to_string_pretty(layouts)
        }
        .map_err(|err| CliFailure::runtime(format!("failed serializing layout JSON: {err}")))?;
        println!("{pretty}");
    } else if metrics {
        let payload = serde_json::json!({
            "document_id": document_id,
            "pages": layouts.iter().map(|l| serde_json::json!({
                "page_id": l.page_id,
                "layout_version": l.layout_version,
                "options_hash": l.options_hash,
                "topology_fingerprint": l.topology_fingerprint,
                "full_fingerprint": l.full_fingerprint,
                "bounds": l.bounds,
                "stats": l.stats,
                "quality": l.quality,
                "diagnostic_count": l.diagnostics.len(),
            })).collect::<Vec<_>>(),
        });
        let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
            CliFailure::runtime(format!("failed serializing metrics JSON: {err}"))
        })?;
        println!("{pretty}");
    } else {
        for l in layouts {
            println!(
                "LAYOUT OK: page='{}' containers={} nodes={} edges={} bounds={}x{} hard_violations={} crossings={} bends={} diagnostics={}",
                l.page_id,
                l.containers.len(),
                l.nodes.len(),
                l.edges.len(),
                l.bounds.w,
                l.bounds.h,
                l.quality.hard.total_violations(),
                l.quality.soft.edge_crossings,
                l.quality.soft.total_bends,
                l.diagnostics.len(),
            );
        }
    }
    Ok(())
}

pub(super) fn print_validation_warnings(warnings: &[p2a_schema::ValidationIssue], quiet: bool) {
    if quiet {
        return;
    }
    for warning in warnings {
        eprintln!(
            "WARNING [{}] @ {}: {}",
            warning.code, warning.path, warning.message
        );
    }
}

pub(super) fn run_all_pages_export(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    dir: &Path,
) -> Result<(), CliFailure> {
    let page_fmt = args.format.as_single_page().ok_or_else(|| {
        CliFailure::runtime("--all-pages supports single-page formats (svg, png, drawio, mermaid)")
    })?;
    let (bundle_format, ext) = match page_fmt {
        ExportFormat::Svg => ("svg-dir", "svg"),
        ExportFormat::Png => ("png-dir", "png"),
        ExportFormat::Drawio => ("drawio-dir", "drawio"),
        ExportFormat::Mermaid => ("mermaid-dir", "mmd"),
    };
    let params = MultiPageBundleParams {
        bundle_format,
        page_format: page_fmt,
        ext,
        theme: args.theme.into(),
        edge_routing: args.edge_routing.into(),
        explicit_scale: args.scale,
        scale: args.scale.unwrap_or(1.0),
        strict_aws: args.strict_aws,
    };
    let (pages, total_bytes, fidelity, warnings) =
        export_all_pages_dir(runtime, doc, &params, dir)?;
    if args.json_report {
        let payload = serde_json::json!({
            "format": bundle_format,
            "out_dir": dir,
            "page_count": pages,
            "total_bytes": total_bytes,
            "fidelity": fidelity,
            "warnings": warnings,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}

pub(super) fn run_zip_bundle_export(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    approved_out: Option<&Path>,
    bundle_format: &'static str,
    page_format: ExportFormat,
    ext: &'static str,
) -> Result<(), CliFailure> {
    if args.page.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --page with ZIP bundle formats",
        ));
    }
    let params = MultiPageBundleParams {
        bundle_format,
        page_format,
        ext,
        theme: args.theme.into(),
        edge_routing: args.edge_routing.into(),
        explicit_scale: args.scale,
        scale: args.scale.unwrap_or(1.0),
        strict_aws: args.strict_aws,
    };
    let target = approved_out.ok_or_else(|| {
        CliFailure::runtime(format!(
            "{bundle_format} output is binary ZIP; pass --out <path>"
        ))
    })?;
    let (pages, zip_bytes, fidelity, warnings) = export_zip_bundle(runtime, doc, &params, target)?;
    if args.json_report {
        let payload = serde_json::json!({
            "format": bundle_format,
            "page_count": pages,
            "byte_len": zip_bytes,
            "fidelity": fidelity,
            "warnings": warnings,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}

pub(super) fn run_canonical_doc_export(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    approved_out: Option<&Path>,
    canonical_fmt: CanonicalExportFormat,
) -> Result<(), CliFailure> {
    if args.page.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --page with whole-document export formats",
        ));
    }
    if args.edge_routing != EdgeRoutingArg::Orthogonal
        && canonical_fmt == CanonicalExportFormat::DrawioMultipage
    {
        return Err(CliFailure::runtime(
            "UNSUPPORTED_OPTION: drawio-multipage currently supports only orthogonal edge routing",
        ));
    }
    let req = DocumentExportRequest {
        format: canonical_fmt,
        theme: args.theme.into(),
        strict_aws: args.strict_aws,
        block_on_errors: true,
    };
    let rendered = runtime
        .services
        .export_document_with_scale(doc, &req, args.scale.unwrap_or(1.0), &NeverCancelled)
        .map_err(map_layout_app_error)?;
    print_validation_warnings(
        &rendered.validation.warnings().cloned().collect::<Vec<_>>(),
        runtime.is_quiet(),
    );
    if !runtime.is_quiet() {
        for warning in &rendered.output.warnings {
            eprintln!("WARNING [{}]: {}", warning.code, warning.message);
        }
    }
    if let Some(target) = approved_out {
        runtime.write_file_atomic(target, &rendered.output.bytes)?;
    } else {
        write_output_artifact(runtime, &rendered.output, None, args.yes)?;
    }
    if args.json_report {
        let payload = serde_json::json!({
            "format": rendered.output.format,
            "mime_type": rendered.output.mime_type,
            "byte_len": rendered.output.byte_len(),
            "fidelity": rendered.output.fidelity,
            "provenance": rendered.output.provenance,
            "warnings": rendered.output.warnings,
            "page_count": rendered.layouts.len(),
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        eprintln!("{pretty}");
    }
    Ok(())
}

pub(super) fn run_single_page_export(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    args: RenderArgs,
    approved_out: Option<&Path>,
) -> Result<(), CliFailure> {
    let single_fmt = args
        .format
        .as_single_page()
        .ok_or_else(|| CliFailure::runtime("unsupported single-page export format"))?;
    let mut request = ExportArchitectureRequest {
        format: single_fmt,
        page_id: args.page,
        layout_options: LayoutOptions::default(),
        theme: args.theme.into(),
        edge_routing: args.edge_routing.into(),
        png_scale: args.scale.unwrap_or(1.0),
        ..Default::default()
    };
    request.validator_options.strict_aws = args.strict_aws;
    request.validator_options.include_best_practices = true;

    if let Some(explicit_scale) = args.scale {
        if single_fmt != ExportFormat::Png
            && (!explicit_scale.is_finite() || (explicit_scale - 1.0).abs() > f32::EPSILON)
        {
            runtime
                .services
                .export_architecture_with_scale(
                    doc,
                    &request,
                    Some(explicit_scale),
                    &NeverCancelled,
                )
                .map_err(map_layout_app_error)?;
        }
    }

    let rendered = runtime
        .services
        .export_architecture(doc, &request, &NeverCancelled)
        .map_err(map_layout_app_error)?;

    print_validation_warnings(
        &rendered.validation.warnings().cloned().collect::<Vec<_>>(),
        runtime.is_quiet(),
    );
    if !runtime.is_quiet() {
        for warning in &rendered.output.warnings {
            eprintln!("WARNING [{}]: {}", warning.code, warning.message);
        }
    }

    if let Some(target) = approved_out {
        runtime.write_file_atomic(target, &rendered.output.bytes)?;
    } else {
        write_output_artifact(runtime, &rendered.output, None, args.yes)?;
    }

    if args.json_report {
        let payload = serde_json::json!({
            "format": rendered.output.format,
            "mime_type": rendered.output.mime_type,
            "byte_len": rendered.output.byte_len(),
            "fidelity": rendered.output.fidelity,
            "provenance": rendered.output.provenance,
            "warnings": rendered.output.warnings,
            "layout": {
                "page_id": rendered.layout.page_id,
                "bounds": rendered.layout.bounds,
                "quality": rendered.layout.quality,
            },
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        eprintln!("{pretty}");
    }

    Ok(())
}
