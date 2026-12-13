//! `icons` CLI subcommands (`sync`, `update`, `search`, `info`).

use std::path::{Path, PathBuf};

use clap::Subcommand;
use p2a_ports::NeverCancelled;
use p2a_schema::catalog::CatalogCounts;

use crate::commands::icons_status::{run_icons_status, IconsStatusArgs};
use crate::commands::input::resolve_and_check_no_reparse;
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
    },
    /// Runtime update: refresh the local user cache (~/.prompt2aws/icons).
    Update {
        /// Local AWS icon package ZIP file (offline mode).
        #[arg(long, conflicts_with = "url")]
        archive: Option<PathBuf>,
        /// Explicit HTTPS URL (only official AWS Architecture Icons landing page is supported).
        #[arg(long, conflicts_with = "archive")]
        url: Option<String>,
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
        #[arg(long)]
        human: bool,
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

fn print_sync_report(report: &SyncReportView<'_>) {
    if report.unchanged {
        println!(
            "Catalog is already up to date ({}); nothing written.",
            report.content_hash
        );
        return;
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
}

fn run_icons_sync_command(
    global: &GlobalCliArgs,
    target_dir: Option<&Path>,
    archive: Option<&Path>,
    url: Option<&str>,
) -> Result<(), CliFailure> {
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
        let summary = composition::sync_icons_from_local_archive(local_archive, &dest)
            .map_err(CliFailure::runtime)?;
        let destination = summary.target_dir.display().to_string();
        print_sync_report(&SyncReportView {
            unchanged: summary.unchanged,
            destination: &destination,
            archive_sha256: &summary.archive_sha256,
            content_hash: &summary.content_hash,
            release_date: summary.release_date.as_deref(),
            counts: &summary.counts,
            svg_assets_count: summary.svg_assets_count,
            uncovered_services: &summary.uncovered_services,
        });
        return Ok(());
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
    let summary = runtime
        .services
        .catalog
        .sync_official_icons(&NeverCancelled)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let snap = runtime.services.catalog.snapshot();
    let uncovered = snap.uncovered_service_ids();

    print_sync_report(&SyncReportView {
        unchanged: summary.unchanged,
        destination: &summary.cache_location,
        archive_sha256: &summary.archive_sha256,
        content_hash: &summary.content_hash,
        release_date: summary.release_date.as_deref(),
        counts: &snap.catalog().counts,
        svg_assets_count: summary.svg_assets_count,
        uncovered_services: &uncovered,
    });
    Ok(())
}

pub fn run_icons(command: IconsCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match command {
        IconsCommands::Sync { archive, url, out } => {
            run_icons_sync_command(global, Some(&out), archive.as_deref(), url.as_deref())
        }
        IconsCommands::Update { archive, url } => {
            run_icons_sync_command(global, None, archive.as_deref(), url.as_deref())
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
        IconsCommands::Info { human } => {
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
