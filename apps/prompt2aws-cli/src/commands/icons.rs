//! `icons` CLI subcommands (`sync`, `update`, `search`, `info`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Subcommand;
use p2a_ai::{AiProgressEvent, AiProgressSink, AiProgressStage};
use p2a_application::ApplicationError;
use p2a_ports::CancellationCheck;
use p2a_schema::catalog::CatalogCounts;

use crate::commands::icons_status::{run_icons_status, IconsStatusArgs};
use crate::commands::input::resolve_and_check_no_reparse;
use crate::commands::progress::{run_cancellable_async, StderrProgressSink};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Subcommand)]
pub enum IconsCommands {
    /// Build-time / repository sync: parse an AWS icon ZIP archive and write catalog + SVGs to --out.
    Sync {
        /// Local AWS icon package ZIP file (offline mode).
        #[arg(long, conflicts_with = "url")]
        archive: Option<PathBuf>,
        /// Explicit HTTPS URL (only official AWS Architecture Icons landing page is supported).
        #[arg(long, conflicts_with = "archive")]
        url: Option<String>,
        /// Target directory to write catalog.generated.json and icons/ SVGs.
        #[arg(long)]
        out: PathBuf,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Runtime update: refresh the local user cache (~/.prompt2aws/icons).
    Update {
        /// Local AWS icon package ZIP file (offline mode).
        #[arg(long, conflicts_with = "url")]
        archive: Option<PathBuf>,
        /// Explicit HTTPS URL (only official AWS Architecture Icons landing page is supported).
        #[arg(long, conflicts_with = "archive")]
        url: Option<String>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Import an offline AWS Architecture Icons ZIP archive into local cache or `--out` (`C-P1-3`).
    Import {
        /// Path to the local AWS Architecture Icons ZIP file (regular non-symlink file).
        archive: PathBuf,
        /// Optional destination directory (defaults to `~/.prompt2aws/icons`).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Search catalog entries by alias, AWS acronym (e.g. s3, ec2), slug, or name.
    Search {
        /// Query string (e.g. "s3", "neptune", "lambda").
        query: String,
        /// Maximum number of results to display.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Display loaded catalog origin, capability mode, counts, and curated rule coverage.
    Info {
        /// Emit human-readable summary instead of JSON.
        #[arg(long, conflicts_with = "json")]
        human: bool,
        /// Emit machine-readable JSON output (default when `--human` is omitted).
        #[arg(long, conflicts_with = "human")]
        json: bool,
    },
    /// Inspect active/cached catalog status and optionally verify SHA-256 content_hash (`C3-3`).
    Status(IconsStatusArgs),
}

struct SyncReportView<'a> {
    unchanged: bool,
    destination: &'a str,
    archive_sha256: &'a str,
    content_hash: &'a str,
    release_date: Option<&'a str>,
    counts: &'a CatalogCounts,
    svg_assets_count: usize,
    uncovered_services: &'a [String],
}

fn emit_sync_report(report: &SyncReportView<'_>, json: bool) -> Result<(), CliFailure> {
    if json {
        let payload = serde_json::json!({
            "unchanged": report.unchanged,
            "destination": report.destination,
            "archive_sha256": report.archive_sha256,
            "content_hash": report.content_hash,
            "release_date": report.release_date,
            "counts": report.counts,
            "svg_assets_count": report.svg_assets_count,
            "uncovered_services": report.uncovered_services,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(format!("failed serializing sync JSON: {err}")))?;
        println!("{pretty}");
        return Ok(());
    }
    if report.unchanged {
        println!(
            "Catalog is already up to date ({}); nothing written.",
            report.content_hash
        );
        return Ok(());
    }
    println!("Synced AWS icon catalog to '{}'", report.destination);
    println!("  archive_sha256: {}", report.archive_sha256);
    println!("  content_hash:   {}", report.content_hash);
    if let Some(date) = report.release_date {
        println!("  release_date:   {date}");
    }
    println!(
        "  counts:         categories={}, services={}, resources={}, groups={} ({} SVGs)",
        report.counts.categories,
        report.counts.services,
        report.counts.resources,
        report.counts.groups,
        report.svg_assets_count
    );
    if !report.uncovered_services.is_empty() {
        println!(
            "  uncovered_services ({}): {}",
            report.uncovered_services.len(),
            report
                .uncovered_services
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

fn emit_icon_progress(sink: &StderrProgressSink, stage: AiProgressStage, msg: &str) {
    sink.on_progress(AiProgressEvent::new("cli-icons", "icons", stage, 1, 1, msg));
}

fn run_icons_sync_command(
    global: &GlobalCliArgs,
    target_dir: Option<&Path>,
    archive: Option<&Path>,
    url: Option<&str>,
    json: bool,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let progress = StderrProgressSink::new(global.suppress_stderr_text());
    if let Some(dir) = target_dir {
        let cwd = std::env::current_dir()
            .map_err(|err| CliFailure::runtime(format!("failed resolving cwd: {err}")))?;
        let _ = resolve_and_check_no_reparse(dir, &cwd)?;
    }
    if let Some(local_archive) = archive {
        let dest = match target_dir {
            Some(dir) => dir.to_path_buf(),
            None => composition::resolve_default_icon_cache_dir().map_err(CliFailure::runtime)?,
        };
        emit_icon_progress(
            &progress,
            AiProgressStage::Parsing,
            &format!(
                "importing local AWS icon archive '{}'",
                local_archive.display()
            ),
        );
        let summary = composition::sync_icons_from_local_archive(local_archive, &dest)
            .map_err(CliFailure::runtime)?;
        emit_icon_progress(
            &progress,
            AiProgressStage::Ready,
            "icon catalog import complete",
        );
        let destination = summary.target_dir.display().to_string();
        return emit_sync_report(
            &SyncReportView {
                unchanged: summary.unchanged,
                destination: &destination,
                archive_sha256: &summary.archive_sha256,
                content_hash: &summary.content_hash,
                release_date: summary.release_date.as_deref(),
                counts: &summary.counts,
                svg_assets_count: summary.svg_assets_count,
                uncovered_services: &summary.uncovered_services,
            },
            json,
        );
    }

    if let Some(explicit_url) = url {
        if explicit_url.trim() != composition::official_aws_icons_page_url() {
            return Err(CliFailure::runtime(format!(
                "custom --url download is disabled in the CLI; omit --url to sync official AWS Architecture Icons via the shared SSRF-guarded catalog port, or download the ZIP and pass --archive <path> (got '{explicit_url}')"
            )));
        }
    }

    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::for_icon_sync(global, target_dir))?;
    emit_icon_progress(
        &progress,
        AiProgressStage::CallingProvider,
        "synchronizing official AWS Architecture Icons catalog (Ctrl+C to cancel)",
    );
    let (summary, _, _) = run_cancellable_async(tokio_rt, None, |cancel| {
        let services = Arc::clone(&runtime.services);
        async move {
            tokio::task::spawn_blocking(move || {
                let c: &dyn CancellationCheck = cancel.as_ref();
                services.catalog.sync_official_icons(c)
            })
            .await
            .map_err(|err| ApplicationError::InvalidInput {
                code: "ICON_SYNC_TASK_FAILED",
                message: format!("icon sync task join error: {err}"),
            })?
        }
    })
    .inspect_err(|err| {
        emit_icon_progress(&progress, AiProgressStage::Failed, &err.message);
    })?;
    emit_icon_progress(
        &progress,
        AiProgressStage::Ready,
        "icon catalog sync complete",
    );
    let snap = runtime.services.catalog.snapshot();
    let uncovered = snap.uncovered_service_ids();

    emit_sync_report(
        &SyncReportView {
            unchanged: summary.unchanged,
            destination: &summary.cache_location,
            archive_sha256: &summary.archive_sha256,
            content_hash: &summary.content_hash,
            release_date: summary.release_date.as_deref(),
            counts: &snap.catalog().counts,
            svg_assets_count: summary.svg_assets_count,
            uncovered_services: &uncovered,
        },
        json,
    )
}

pub fn run_icons(
    command: IconsCommands,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match command {
        IconsCommands::Sync {
            archive,
            url,
            out,
            json,
        } => run_icons_sync_command(
            global,
            Some(&out),
            archive.as_deref(),
            url.as_deref(),
            json,
            tokio_rt,
        ),
        IconsCommands::Update { archive, url, json } => run_icons_sync_command(
            global,
            None,
            archive.as_deref(),
            url.as_deref(),
            json,
            tokio_rt,
        ),
        IconsCommands::Import { archive, out, json } => {
            run_icons_sync_command(global, out.as_deref(), Some(&archive), None, json, tokio_rt)
        }
        IconsCommands::Search { query, limit, json } => {
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
            let hits = runtime.services.catalog.search(&query, limit);
            if json {
                let items: Vec<_> = hits
                    .iter()
                    .map(|e| {
                        serde_json::json!({
                            "id": e.id,
                            "name": e.name,
                            "full_name": e.full_name,
                            "slug": e.slug,
                            "aka": e.aka,
                            "category": e.category,
                            "kind": e.kind,
                        })
                    })
                    .collect();
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "query": query,
                    "count": items.len(),
                    "results": items,
                }))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else if hits.is_empty() {
                println!("No catalog entries matched '{query}'.");
            } else {
                for entry in hits {
                    let aka = entry
                        .aka
                        .as_deref()
                        .map(|a| format!(" [{a}]"))
                        .unwrap_or_default();
                    println!("{:<68} {}{}", entry.id, entry.name, aka);
                }
            }
            Ok(())
        }
        IconsCommands::Info { human, json } => {
            let _ = json;
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
            let registry = runtime.services.catalog.snapshot();
            let c = registry.catalog();
            let uncovered = registry.uncovered_service_ids();
            if human {
                println!(
                    "Catalog origin : {}\nAsset mode     : {}\nOffline ready  : {}\nContent hash   : {}\nCounts         : categories={}, services={}, resources={}, groups={}\nCurated rules  : {} (uncovered={}, {:?})",
                    runtime.catalog_origin(),
                    registry.asset_mode().as_str(),
                    registry.asset_mode().supports_offline_rendering(),
                    c.content_hash,
                    c.counts.categories,
                    c.counts.services,
                    c.counts.resources,
                    c.counts.groups,
                    registry.rules().services.len(),
                    uncovered.len(),
                    registry.coverage_status()
                );
            } else {
                let payload = serde_json::json!({
                    "origin": runtime.catalog_origin(),
                    "asset_mode": registry.asset_mode().as_str(),
                    "offline_rendering_ready": registry.asset_mode().supports_offline_rendering(),
                    "schema_version": c.schema_version,
                    "release_date": c.source.release_date,
                    "content_hash": c.content_hash,
                    "counts": c.counts,
                    "curated_rule_count": registry.rules().services.len(),
                    "uncovered_service_count": uncovered.len(),
                    "coverage_status": format!("{:?}", registry.coverage_status()),
                });
                let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
                    CliFailure::runtime(format!("failed to format info JSON: {err}"))
                })?;
                println!("{pretty}");
            }
            Ok(())
        }
        IconsCommands::Status(args) => run_icons_status(args, global),
    }
}
