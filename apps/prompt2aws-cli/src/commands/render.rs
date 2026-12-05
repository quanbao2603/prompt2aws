//! `layout` and `render` CLI subcommands.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::{
    ApplicationError, ExportArchitectureRequest, ExportFormat, RenderArchitectureRequest,
};
use p2a_layout::{render_debug_svg, LayoutOptions, LayoutResult};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::ThemePreset;

use crate::commands::output::{load_document, write_output_artifact};
use crate::commands::CliFailure;
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct LayoutArgs {
    /// Path to the architecture document file.
    pub file: PathBuf,
    /// Specific page ID to lay out (defaults to all pages).
    #[arg(long)]
    pub page: Option<String>,
    /// Enforce strict AWS scope validation before layout.
    #[arg(long)]
    pub strict_aws: bool,
    /// Optional explicit catalog directory containing catalog.generated.json + assets.
    #[arg(long)]
    pub catalog: Option<PathBuf>,
    /// Emit LayoutResult JSON to stdout.
    #[arg(long)]
    pub json: bool,
    /// Emit hard/soft quality metrics and exit with code 1 if any hard invariant is violated.
    #[arg(long)]
    pub metrics: bool,
    /// Write an opt-in debug wireframe SVG to the specified file path (not production export).
    #[arg(long)]
    pub debug_svg: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct RenderArgs {
    /// Path to the architecture document file.
    pub file: PathBuf,
    /// Output format.
    #[arg(long, value_enum, default_value_t = CliExportFormat::Svg)]
    pub format: CliExportFormat,
    /// Specific page ID to render (defaults to the first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Output file path (defaults to stdout for text formats).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// PNG raster scale in 1..=4.
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// Theme preset applied to SVG/PNG output.
    #[arg(long, value_enum, default_value_t = ThemePresetArg::AwsOfficial)]
    pub theme: ThemePresetArg,
    /// Enforce strict AWS scope validation before rendering.
    #[arg(long)]
    pub strict_aws: bool,
    /// Optional explicit catalog directory containing catalog.generated.json + assets.
    #[arg(long)]
    pub catalog: Option<PathBuf>,
    /// Emit a machine-readable JSON report alongside the artifact.
    #[arg(long)]
    pub json_report: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliExportFormat {
    Svg,
    Png,
    Drawio,
    Mermaid,
}

impl From<CliExportFormat> for ExportFormat {
    fn from(value: CliExportFormat) -> Self {
        match value {
            CliExportFormat::Svg => Self::Svg,
            CliExportFormat::Png => Self::Png,
            CliExportFormat::Drawio => Self::Drawio,
            CliExportFormat::Mermaid => Self::Mermaid,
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
    match err {
        ApplicationError::ValidationBlocked { report } => {
            for issue in report.errors() {
                eprintln!(
                    "ERROR   [{}] @ {}: {}",
                    issue.code, issue.path, issue.message
                );
            }
            CliFailure::validation(format!(
                "validation blocked layout with {} error(s)",
                report.errors().count()
            ))
        }
        ApplicationError::Layout(e) => CliFailure::runtime(format!("[{}] {}", e.error_code(), e)),
        ApplicationError::Export(e) => CliFailure::runtime(format!("[{}] {}", e.error_code(), e)),
        ApplicationError::PageNotFound { page_id } => CliFailure::validation(format!(
            "requested page '{page_id}' was not found in the document"
        )),
        other => CliFailure::runtime(format!("[{}] {}", other.error_code(), other)),
    }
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

pub fn run_layout(args: LayoutArgs) -> Result<(), CliFailure> {
    let doc = load_document(&args.file).map_err(CliFailure::runtime)?;
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::read_only(args.catalog.as_deref()))
            .map_err(CliFailure::runtime)?;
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

    for warning in rendered.validation.warnings() {
        eprintln!(
            "WARNING [{}] @ {}: {}",
            warning.code, warning.path, warning.message
        );
    }

    if let Some(svg_path) = args.debug_svg.as_deref() {
        let first = rendered.layouts.first().ok_or_else(|| {
            CliFailure::runtime("document produced zero pages for debug SVG output")
        })?;
        let svg_text = render_debug_svg(first);
        runtime
            .write_file_atomic(svg_path, svg_text.as_bytes())
            .map_err(CliFailure::runtime)?;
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

pub fn run_render(args: RenderArgs) -> Result<(), CliFailure> {
    let doc = load_document(&args.file).map_err(CliFailure::runtime)?;
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::read_only(args.catalog.as_deref()))
            .map_err(CliFailure::runtime)?;

    let mut request = ExportArchitectureRequest {
        format: args.format.into(),
        page_id: args.page,
        layout_options: LayoutOptions::default(),
        theme: args.theme.into(),
        edge_routing: p2a_schema::layout::EdgeRoutingStyle::Orthogonal,
        png_scale: args.scale,
        ..Default::default()
    };
    request.validator_options.strict_aws = args.strict_aws;
    request.validator_options.include_best_practices = true;

    let rendered = runtime
        .services
        .export_architecture(&doc, &request, &NeverCancelled)
        .map_err(|err| match &err {
            ApplicationError::ValidationBlocked { report } => {
                for issue in report.errors() {
                    eprintln!(
                        "ERROR   [{}] @ {}: {}",
                        issue.code, issue.path, issue.message
                    );
                }
                CliFailure::validation(format!(
                    "validation blocked export with {} error(s)",
                    report.errors().count()
                ))
            }
            other => CliFailure::runtime(format!("[{}] {other}", other.error_code())),
        })?;

    for warning in rendered.validation.warnings() {
        eprintln!(
            "WARNING [{}] @ {}: {}",
            warning.code, warning.path, warning.message
        );
    }
    for warning in &rendered.output.warnings {
        eprintln!("WARNING [{}]: {}", warning.code, warning.message);
    }

    write_output_artifact(&runtime, &rendered.output, args.out.as_deref())?;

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
            .map_err(|err| CliFailure::runtime(format!("failed serializing report JSON: {err}")))?;
        eprintln!("{pretty}");
    }

    Ok(())
}
