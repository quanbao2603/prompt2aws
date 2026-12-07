//! `layout` and `render` CLI subcommands.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::{
    ApplicationError, CanonicalExportFormat, DocumentExportRequest, ExportArchitectureRequest,
    ExportFormat, RenderArchitectureRequest,
};
use p2a_layout::{render_debug_svg, LayoutOptions, LayoutResult};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};

use crate::commands::input::InputTargetArgs;
use crate::commands::output::{load_document_with_global, write_output_artifact};
use crate::commands::zip_bundle::{export_all_pages_dir, export_zip_bundle, MultiPageBundleParams};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct LayoutArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to lay out (defaults to all pages).
    #[arg(long)]
    pub page: Option<String>,
    /// Enforce strict AWS scope validation before layout.
    #[arg(long)]
    pub strict_aws: bool,
    /// Emit LayoutResult JSON to stdout.
    #[arg(long)]
    pub json: bool,
    /// Emit hard/soft quality metrics and exit with code 1 if any hard invariant is violated.
    #[arg(long)]
    pub metrics: bool,
    /// Write an opt-in debug wireframe SVG to the specified file path (not production export).
    #[arg(long)]
    pub debug_svg: Option<PathBuf>,
    /// Approve overwriting existing --debug-svg or writing outside workspace.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RenderArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Output format.
    #[arg(long, value_enum, default_value_t = CliExportFormat::Svg)]
    pub format: CliExportFormat,
    /// Specific page ID to render (defaults to the first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Export every page individually into `--out-dir` with `manifest.json`.
    #[arg(long)]
    pub all_pages: bool,
    /// Output directory for `--all-pages` atomic staged export.
    #[arg(long)]
    pub out_dir: Option<PathBuf>,
    /// Output file path (defaults to stdout for text formats).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Approve overwriting existing `--out` / `--out-dir` or writing outside workspace.
    #[arg(long)]
    pub yes: bool,
    /// PNG raster scale in 1..=4 (only `1.0` permitted for non-PNG formats).
    #[arg(long)]
    pub scale: Option<f32>,
    /// Edge routing style applied to SVG / PNG exports.
    #[arg(long, value_enum, default_value_t = EdgeRoutingArg::Orthogonal)]
    pub edge_routing: EdgeRoutingArg,
    /// Theme preset applied to SVG / PNG / bundle output.
    #[arg(long, value_enum, default_value_t = ThemePresetArg::AwsOfficial)]
    pub theme: ThemePresetArg,
    /// Enforce strict AWS scope validation before rendering.
    #[arg(long)]
    pub strict_aws: bool,
    /// Emit a machine-readable JSON report alongside the artifact.
    #[arg(long)]
    pub json_report: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliExportFormat {
    Svg,
    Png,
    Drawio,
    #[value(name = "drawio-multipage")]
    DrawioMultipage,
    Mermaid,
    Yaml,
    Json,
    #[value(name = "svg-zip")]
    SvgZip,
    #[value(name = "png-zip")]
    PngZip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum EdgeRoutingArg {
    Orthogonal,
    #[value(name = "smooth-step", alias = "smooth_step")]
    SmoothStep,
    Bezier,
    Straight,
}

impl From<EdgeRoutingArg> for EdgeRoutingStyle {
    fn from(value: EdgeRoutingArg) -> Self {
        match value {
            EdgeRoutingArg::Orthogonal => Self::Orthogonal,
            EdgeRoutingArg::SmoothStep => Self::SmoothStep,
            EdgeRoutingArg::Bezier => Self::Bezier,
            EdgeRoutingArg::Straight => Self::Straight,
        }
    }
}

impl CliExportFormat {
    fn as_single_page(self) -> Option<ExportFormat> {
        match self {
            Self::Svg => Some(ExportFormat::Svg),
            Self::Png => Some(ExportFormat::Png),
            Self::Drawio => Some(ExportFormat::Drawio),
            Self::Mermaid => Some(ExportFormat::Mermaid),
            Self::DrawioMultipage | Self::Yaml | Self::Json | Self::SvgZip | Self::PngZip => None,
        }
    }

    fn as_canonical_doc(self) -> Option<CanonicalExportFormat> {
        match self {
            Self::DrawioMultipage => Some(CanonicalExportFormat::DrawioMultipage),
            Self::Yaml => Some(CanonicalExportFormat::Yaml),
            Self::Json => Some(CanonicalExportFormat::Json),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ThemePresetArg {
    AwsOfficial,
    MinimalBw,
    Dark,
}

impl From<ThemePresetArg> for ThemePreset {
    fn from(value: ThemePresetArg) -> Self {
        match value {
            ThemePresetArg::AwsOfficial => Self::AwsOfficial,
            ThemePresetArg::MinimalBw => Self::MinimalBw,
            ThemePresetArg::Dark => Self::Dark,
        }
    }
}

fn map_layout_app_error(err: ApplicationError) -> CliFailure {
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

fn emit_layout_stdout(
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

pub fn run_layout(args: LayoutArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let approved_svg = match args.debug_svg.as_deref() {
        Some(path) => {
            Some(runtime.prepare_output_file(path, args.yes, false, "write debug SVG")?)
        }
        None => None,
    };
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;

    let mut request = RenderArchitectureRequest {
        page_id: args.page,
        layout_options: LayoutOptions::default(),
        ..Default::default()
    };
    request.validator_options.strict_aws = args.strict_aws;
    request.validator_options.include_best_practices = true;

    let rendered = runtime
        .services
        .render_architecture(&doc, &request, &NeverCancelled)
        .map_err(map_layout_app_error)?;

    if !runtime.is_quiet() {
        for warning in rendered.validation.warnings() {
            eprintln!(
                "WARNING [{}] @ {}: {}",
                warning.code, warning.path, warning.message
            );
        }
    }

    if let Some(svg_path) = approved_svg.as_deref() {
        let first = rendered.layouts.first().ok_or_else(|| {
            CliFailure::runtime("document produced zero pages for debug SVG output")
        })?;
        let svg_text = render_debug_svg(first);
        runtime.write_file_atomic(svg_path, svg_text.as_bytes())?;
    }

    let hard_violations: usize = rendered
        .layouts
        .iter()
        .map(|l| l.quality.hard.total_violations())
        .sum();
    emit_layout_stdout(&doc.meta.id, &rendered.layouts, args.json, args.metrics)?;

    if args.metrics && hard_violations > 0 {
        return Err(CliFailure::validation(format!(
            "layout quality audit detected {hard_violations} hard invariant violation(s)"
        )));
    }
    Ok(())
}

fn print_validation_warnings(warnings: &[p2a_schema::ValidationIssue], quiet: bool) {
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

pub fn run_render(args: RenderArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    if args.all_pages && args.out_dir.is_none() {
        return Err(CliFailure::runtime("--all-pages requires --out-dir <DIR>"));
    }
    if !args.all_pages && args.out_dir.is_some() {
        return Err(CliFailure::runtime("--out-dir requires --all-pages"));
    }
    if args.all_pages && args.out.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --all-pages with --out; pass --out-dir <DIR>",
        ));
    }
    if args.all_pages && args.page.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --all-pages with --page",
        ));
    }

    if matches!(
        args.format,
        CliExportFormat::SvgZip | CliExportFormat::PngZip | CliExportFormat::Png
    ) && args.out.is_none()
        && !args.all_pages
    {
        return Err(CliFailure::runtime(
            "binary output (png, svg-zip, png-zip) requires --out <PATH>",
        ));
    }

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let approved_out = if !args.all_pages {
        match args.out.as_deref() {
            Some(path) => {
                Some(runtime.prepare_output_file(path, args.yes, false, "write rendered output")?)
            }
            None => None,
        }
    } else {
        None
    };
    let approved_dir = match args.out_dir.as_deref() {
        Some(dir) => Some(runtime.prepare_output_dir(
            dir,
            args.yes,
            false,
            "write multi-page export directory",
        )?),
        None => None,
    };

    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;

    if let Some(dir) = approved_dir.as_deref() {
        let page_fmt = args.format.as_single_page().ok_or_else(|| {
            CliFailure::runtime(
                "--all-pages supports single-page formats (svg, png, drawio, mermaid)",
            )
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
            export_all_pages_dir(&runtime, &doc, &params, dir)?;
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
        return Ok(());
    }

    if let Some((bundle_format, page_format, ext)) = match args.format {
        CliExportFormat::SvgZip => Some(("svg-zip", ExportFormat::Svg, "svg")),
        CliExportFormat::PngZip => Some(("png-zip", ExportFormat::Png, "png")),
        _ => None,
    } {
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
        let target = approved_out.as_deref().ok_or_else(|| {
            CliFailure::runtime(format!(
                "{bundle_format} output is binary ZIP; pass --out <path>"
            ))
        })?;
        let (pages, zip_bytes, fidelity, warnings) =
            export_zip_bundle(&runtime, &doc, &params, target)?;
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
        return Ok(());
    }

    if let Some(canonical_fmt) = args.format.as_canonical_doc() {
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
            .export_document_with_scale(&doc, &req, args.scale.unwrap_or(1.0), &NeverCancelled)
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
        if let Some(target) = approved_out.as_deref() {
            runtime.write_file_atomic(target, &rendered.output.bytes)?;
        } else {
            write_output_artifact(&runtime, &rendered.output, None, args.yes)?;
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
        return Ok(());
    }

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
                    &doc,
                    &request,
                    Some(explicit_scale),
                    &NeverCancelled,
                )
                .map_err(map_layout_app_error)?;
        }
    }

    let rendered = runtime
        .services
        .export_architecture(&doc, &request, &NeverCancelled)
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

    if let Some(target) = approved_out.as_deref() {
        runtime.write_file_atomic(target, &rendered.output.bytes)?;
    } else {
        write_output_artifact(&runtime, &rendered.output, None, args.yes)?;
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
