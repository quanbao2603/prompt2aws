//! `layout` and `render` CLI subcommands.

mod formats;
mod output;

use std::path::{Path, PathBuf};

use clap::Args;
use p2a_application::RenderArchitectureRequest;
use p2a_layout::{render_debug_svg, LayoutOptions};
use p2a_ports::NeverCancelled;
use p2a_schema::ArchitectureDocument;

use crate::commands::input::{parse_document_bytes, InputTarget, InputTargetArgs};
use crate::commands::output::load_document_with_global;
use crate::commands::watch::{
    run_watch_with_ctrl_c, DEFAULT_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS, MIN_WATCH_INTERVAL_MS,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

pub use formats::{CliExportFormat, EdgeRoutingArg, ThemePresetArg};
use output::{
    emit_layout_stdout, map_layout_app_error, print_validation_warnings, run_all_pages_export,
    run_canonical_doc_export, run_single_page_export, run_zip_bundle_export, write_render_manifest,
};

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
    /// Watch the input file for changes and re-render automatically (offline polling).
    #[arg(long)]
    pub watch: bool,
    /// Watch polling interval in milliseconds (`200..=5000`).
    #[arg(long, default_value_t = DEFAULT_WATCH_INTERVAL_MS, value_parser = clap::value_parser!(u64).range(MIN_WATCH_INTERVAL_MS..=MAX_WATCH_INTERVAL_MS))]
    pub interval_ms: u64,
    /// Write a deterministic SHA-256 provenance manifest JSON file after rendering.
    #[arg(long, value_name = "PATH")]
    pub manifest: Option<PathBuf>,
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
        .map_err(|err| map_layout_app_error(err, global.suppress_stderr_text()))?;

    print_validation_warnings(
        &rendered.validation.warnings().cloned().collect::<Vec<_>>(),
        runtime.is_quiet(),
    );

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

fn render_loaded_document(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    approved_out: Option<&Path>,
    approved_dir: Option<&Path>,
    approved_manifest: Option<&Path>,
    suppress_stderr: bool,
) -> Result<(), CliFailure> {
    let meta = if let Some(dir) = approved_dir {
        run_all_pages_export(runtime, doc, args, dir)?
    } else if let Some((bundle_format, page_format, ext)) = args.format.as_zip_bundle() {
        run_zip_bundle_export(
            runtime,
            doc,
            args,
            approved_out,
            bundle_format,
            page_format,
            ext,
        )?
    } else if let Some(canonical_fmt) = args.format.as_canonical_doc() {
        run_canonical_doc_export(
            runtime,
            doc,
            args,
            approved_out,
            canonical_fmt,
            suppress_stderr,
        )?
    } else {
        run_single_page_export(runtime, doc, args, approved_out, suppress_stderr)?
    };

    if let Some(manifest_path) = approved_manifest {
        write_render_manifest(runtime, doc, args, &meta, manifest_path)?;
    }
    Ok(())
}

pub fn run_render(
    args: RenderArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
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

    if args.watch && args.out.is_none() && args.out_dir.is_none() {
        return Err(CliFailure::runtime(
            "--watch requires --out <PATH> or --all-pages --out-dir <DIR>",
        ));
    }

    let input_target = args.target.resolve()?;
    if args.watch && !matches!(input_target, InputTarget::File(_)) {
        return Err(CliFailure::runtime(
            "--watch requires a workspace file path <FILE> (cannot watch stdin '-' or --doc <ID>)",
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
    let approved_manifest = match args.manifest.as_deref() {
        Some(path) => Some(runtime.prepare_output_file(
            path,
            args.yes,
            false,
            "write render provenance manifest",
        )?),
        None => None,
    };
    if let (Some(out_p), Some(man_p)) = (approved_out.as_deref(), approved_manifest.as_deref()) {
        if out_p == man_p {
            return Err(CliFailure::runtime(
                "--out and --manifest must point to distinct file paths",
            ));
        }
    }

    let suppress_stderr = global.suppress_stderr_text();
    if args.watch {
        let InputTarget::File(watch_path) = input_target else {
            return Err(CliFailure::runtime(
                "--watch requires a workspace file path <FILE>",
            ));
        };
        let watch_path = watch_path.to_path_buf();
        return run_watch_with_ctrl_c(
            &watch_path,
            args.interval_ms,
            suppress_stderr,
            tokio_rt,
            |bytes| {
                let doc = parse_document_bytes(bytes, Some(&watch_path))?;
                render_loaded_document(
                    &runtime,
                    &doc,
                    &args,
                    approved_out.as_deref(),
                    approved_dir.as_deref(),
                    approved_manifest.as_deref(),
                    suppress_stderr,
                )
            },
        );
    }

    let doc = load_document_with_global(input_target, global)?;
    render_loaded_document(
        &runtime,
        &doc,
        &args,
        approved_out.as_deref(),
        approved_dir.as_deref(),
        approved_manifest.as_deref(),
        suppress_stderr,
    )
}
