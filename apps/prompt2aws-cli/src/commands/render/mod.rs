//! `layout` and `render` CLI subcommands.

mod formats;
mod multipage_export;
mod output;
mod proposal_preview;
mod zip_bundle;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clap::Args;
use p2a_application::RenderArchitectureRequest;
use p2a_layout::{render_debug_svg, LayoutOptions};
use p2a_ports::NeverCancelled;
use p2a_schema::ArchitectureDocument;

use crate::commands::input::{parse_document_bytes, InputTarget, InputTargetArgs};
use crate::commands::output::load_document_with_global;
use crate::commands::watch::{
    run_doc_watch_with_ctrl_c, run_watch_with_ctrl_c, WatchLoopOptions, DEFAULT_WATCH_DEBOUNCE_MS,
    DEFAULT_WATCH_INTERVAL_MS, MAX_WATCH_DEBOUNCE_MS, MAX_WATCH_INTERVAL_MS, MIN_WATCH_DEBOUNCE_MS,
    MIN_WATCH_INTERVAL_MS,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliOutputWriter, CliReadAccess};

pub use formats::{CliExportFormat, EdgeRoutingArg, ThemePresetArg};
use multipage_export::{run_all_pages_export, run_all_pages_multi_export};
use output::{
    emit_layout_stdout, map_layout_app_error, print_validation_warnings, run_canonical_doc_export,
    run_single_page_export, run_zip_bundle_export, write_render_manifest,
};
use proposal_preview::{
    derive_multi_format_out_path, load_proposal_preview_document, RenderTargetArgs,
    ResolvedRenderTarget,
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
    pub target: RenderTargetArgs,
    /// Output format (supports comma-separated list e.g. `svg,png`).
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = [CliExportFormat::Svg])]
    pub format: Vec<CliExportFormat>,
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
    /// PNG / PDF raster scale in 1..=4 (only `1.0` permitted for non-PNG/PDF formats).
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
    /// Emit a machine-readable JSON report alongside the artifact (requires `--out` or `--out-dir`).
    #[arg(long = "json-report", visible_alias = "json")]
    pub json_report: bool,
    /// Watch the input file or `--doc <ID>` for changes and re-render automatically (offline polling).
    #[arg(long)]
    pub watch: bool,
    /// Watch polling interval in milliseconds (`200..=5000`).
    #[arg(long, default_value_t = DEFAULT_WATCH_INTERVAL_MS, value_parser = clap::value_parser!(u64).range(MIN_WATCH_INTERVAL_MS..=MAX_WATCH_INTERVAL_MS))]
    pub interval_ms: u64,
    /// Watch settle debounce window in milliseconds (`50..=2000`) before rebuilding (`C-P1-4`).
    #[arg(long, default_value_t = DEFAULT_WATCH_DEBOUNCE_MS, value_parser = clap::value_parser!(u64).range(MIN_WATCH_DEBOUNCE_MS..=MAX_WATCH_DEBOUNCE_MS))]
    pub debounce_ms: u64,
    /// Write a deterministic SHA-256 provenance manifest JSON file after rendering.
    #[arg(long, value_name = "PATH")]
    pub manifest: Option<PathBuf>,
}

pub fn run_layout(args: LayoutArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_compute_runtime(global)?;
    let writer = args
        .debug_svg
        .as_deref()
        .map(|_| composition_builders::build_output_writer(global))
        .transpose()?;
    let approved_svg = match (writer.as_ref(), args.debug_svg.as_deref()) {
        (Some(w), Some(path)) => {
            Some(w.prepare_output_file(path, args.yes, false, "write debug SVG")?)
        }
        _ => None,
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
        .read_services()
        .render_architecture(&doc, &request, &NeverCancelled)
        .map_err(|err| map_layout_app_error(err, global.suppress_stderr_text()))?;

    print_validation_warnings(
        &rendered.validation.warnings().cloned().collect::<Vec<_>>(),
        runtime.is_quiet(),
    );

    if let (Some(w), Some(svg_path)) = (writer.as_ref(), approved_svg.as_deref()) {
        let first = rendered.layouts.first().ok_or_else(|| {
            CliFailure::runtime("document produced zero pages for debug SVG output")
        })?;
        let svg_text = render_debug_svg(first);
        w.write_file_atomic(svg_path, svg_text.as_bytes())?;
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

#[derive(Clone, Copy)]
struct RenderTargets<'a> {
    writer: Option<&'a CliOutputWriter>,
    outs: &'a [PathBuf],
    dir: Option<&'a Path>,
    manifest: Option<&'a Path>,
}

fn render_loaded_document(
    runtime: &dyn CliReadAccess,
    doc: &ArchitectureDocument,
    args: &RenderArgs,
    targets: RenderTargets<'_>,
    suppress_stderr: bool,
) -> Result<(), CliFailure> {
    let mut last_meta = None;
    if args.all_pages && args.format.len() > 1 {
        if let (Some(w), Some(dir)) = (targets.writer, targets.dir) {
            last_meta = Some(run_all_pages_multi_export(runtime, w, doc, args, dir)?);
        }
    }
    if last_meta.is_none() {
        for (idx, &fmt) in args.format.iter().enumerate() {
            let out_target = targets
                .writer
                .zip(targets.outs.get(idx).map(PathBuf::as_path));
            let meta = if let (Some(w), Some(dir)) = (targets.writer, targets.dir) {
                run_all_pages_export(runtime, w, doc, args, fmt, dir)?
            } else if let Some((bundle_format, page_format, ext)) = fmt.as_zip_bundle() {
                run_zip_bundle_export(
                    runtime,
                    doc,
                    args,
                    out_target,
                    bundle_format,
                    page_format,
                    ext,
                )?
            } else if let Some(canonical_fmt) = fmt.as_canonical_doc() {
                run_canonical_doc_export(
                    runtime,
                    doc,
                    args,
                    fmt,
                    out_target,
                    canonical_fmt,
                    suppress_stderr,
                )?
            } else {
                run_single_page_export(runtime, doc, args, fmt, out_target, suppress_stderr)?
            };
            last_meta = Some(meta);
        }
    }
    if let (Some(w), Some(manifest_path), Some(meta)) =
        (targets.writer, targets.manifest, last_meta.as_ref())
    {
        write_render_manifest(w, doc, args, meta, manifest_path)?;
    }
    Ok(())
}

pub fn run_render(
    args: RenderArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.format.is_empty() {
        return Err(CliFailure::usage(
            "--format must specify at least one output format",
        ));
    }
    if args.all_pages && args.format.len() > 1 {
        let unique: BTreeSet<_> = args.format.iter().map(|format| format.as_str()).collect();
        if unique.len() != args.format.len() {
            return Err(CliFailure::usage("duplicate output format in --format"));
        }
    }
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

    let needs_binary_out = args.format.iter().any(|f| {
        matches!(
            f,
            CliExportFormat::SvgZip
                | CliExportFormat::PngZip
                | CliExportFormat::Png
                | CliExportFormat::Pdf
                | CliExportFormat::PdfMultipage
        )
    });
    if needs_binary_out && args.out.is_none() && !args.all_pages {
        return Err(CliFailure::runtime(
            "binary output (png, pdf, pdf-multipage, svg-zip, png-zip) requires --out <PATH>",
        ));
    }
    if args.format.len() > 1 && args.out.is_none() && args.out_dir.is_none() {
        return Err(CliFailure::usage(
            "multi-format `--format` requires `--out <PATH>` (derived per extension) or `--all-pages --out-dir <DIR>`",
        ));
    }

    if args.json_report && args.out.is_none() && args.out_dir.is_none() {
        return Err(CliFailure::usage(
            "--json-report requires --out <PATH> (or --all-pages --out-dir <DIR>) when exporting artifact formats so stdout stays machine-readable",
        ));
    }

    if args.watch && args.out.is_none() && args.out_dir.is_none() {
        return Err(CliFailure::runtime(
            "--watch requires --out <PATH> or --all-pages --out-dir <DIR>",
        ));
    }

    let resolved_target = args.target.resolve()?;
    if args.watch
        && !matches!(
            resolved_target,
            ResolvedRenderTarget::Input(InputTarget::File(_) | InputTarget::Doc(_))
        )
    {
        return Err(CliFailure::runtime(
            "--watch requires a workspace file path <FILE> or `--doc <ID>`",
        ));
    }

    let runtime = composition_builders::build_compute_runtime(global)?;
    let writer = ((!args.all_pages && args.out.is_some())
        || args.out_dir.is_some()
        || args.manifest.is_some())
    .then(|| composition_builders::build_output_writer(global))
    .transpose()?;
    let mut approved_outs = Vec::new();
    if !args.all_pages {
        if let (Some(w), Some(base_out)) = (writer.as_ref(), args.out.as_deref()) {
            if args.format.len() == 1 {
                approved_outs.push(w.prepare_output_file(
                    base_out,
                    args.yes,
                    false,
                    "write rendered output",
                )?);
            } else {
                for &fmt in &args.format {
                    let derived = derive_multi_format_out_path(base_out, fmt);
                    approved_outs.push(w.prepare_output_file(
                        &derived,
                        args.yes,
                        false,
                        "write rendered output",
                    )?);
                }
            }
        }
    }
    let approved_dir = match (writer.as_ref(), args.out_dir.as_deref()) {
        (Some(w), Some(dir)) => {
            Some(w.prepare_output_dir(dir, args.yes, false, "write multi-page export directory")?)
        }
        _ => None,
    };
    let approved_manifest = match (writer.as_ref(), args.manifest.as_deref()) {
        (Some(w), Some(path)) => Some(w.prepare_output_file(
            path,
            args.yes,
            false,
            "write render provenance manifest",
        )?),
        _ => None,
    };
    if let Some(man_p) = approved_manifest.as_deref() {
        if approved_outs.iter().any(|p| p == man_p) {
            return Err(CliFailure::runtime(
                "--out and --manifest must point to distinct file paths",
            ));
        }
    }

    let targets = RenderTargets {
        writer: writer.as_ref(),
        outs: &approved_outs,
        dir: approved_dir.as_deref(),
        manifest: approved_manifest.as_deref(),
    };
    let suppress_stderr = global.suppress_stderr_text();
    if args.watch {
        match resolved_target {
            ResolvedRenderTarget::Input(InputTarget::File(path)) => {
                let watch_path = path.to_path_buf();
                return run_watch_with_ctrl_c(
                    WatchLoopOptions {
                        path: &watch_path,
                        interval_ms: args.interval_ms,
                        debounce_ms: args.debounce_ms,
                        is_validate_mode: false,
                        suppress_stderr_text: suppress_stderr,
                    },
                    tokio_rt,
                    |bytes| {
                        let doc = parse_document_bytes(bytes, Some(&watch_path))?;
                        render_loaded_document(&runtime, &doc, &args, targets, suppress_stderr)
                    },
                );
            }
            ResolvedRenderTarget::Input(InputTarget::Doc(doc_id)) => {
                return run_doc_watch_with_ctrl_c(
                    doc_id,
                    global,
                    args.interval_ms,
                    false,
                    suppress_stderr,
                    tokio_rt,
                    |doc| render_loaded_document(&runtime, doc, &args, targets, suppress_stderr),
                );
            }
            _ => unreachable_watch_guard()?,
        }
    }

    let doc = match resolved_target {
        ResolvedRenderTarget::Input(input_target) => {
            load_document_with_global(input_target, global)?
        }
        ResolvedRenderTarget::Proposal(pid) => load_proposal_preview_document(pid, global)?,
    };
    render_loaded_document(&runtime, &doc, &args, targets, suppress_stderr)
}

fn unreachable_watch_guard() -> Result<(), CliFailure> {
    Err(CliFailure::runtime(
        "--watch requires a workspace file path <FILE> or `--doc <ID>`",
    ))
}
