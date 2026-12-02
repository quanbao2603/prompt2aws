mod cache_store;
mod net_guard;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use p2a_catalog::{
    compute_uncovered_services, discover_aws_icon_archive_url, parse_aws_icon_zip,
    ArchiveParseOptions, ArchiveProvenance, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use p2a_schema::json_schema::{
    ai_wire_request_json_schema, curated_rules_json_schema, document_json_schema,
    generated_catalog_json_schema, layout_patch_json_schema, schema_to_pretty_json,
    simulation_run_json_schema, topology_patch_json_schema,
};
use p2a_schema::{
    fingerprint_full, fingerprint_layout, fingerprint_topology, parse_json, parse_yaml,
    to_canonical_json, to_canonical_yaml, ArchitectureDocument, SchemaError,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::cache_store::{
    default_cache_dir, load_catalog_registry, write_staged_catalog, WriteOutcome,
};
use crate::net_guard::{fetch_https_bounded, MAX_ARCHIVE_BYTES, MAX_HTML_BYTES};

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws",
    version,
    about = "AWS-first semantic architecture CLI (schema, catalog sync, AWS scope validator)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Validate a .p2a.yaml or .p2a.json document across schema, catalog, AWS scope, and best practices.
    Validate {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Enforce strict AWS scope checks (e.g. VPC boundary and catalog_ref required for AWS services).
        #[arg(long)]
        strict_aws: bool,
        /// Optional explicit catalog directory containing catalog.generated.json + assets.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit machine-readable JSON report to stdout.
        #[arg(long)]
        json: bool,
    },
    /// Print canonical topology, layout, and full SHA-256 fingerprints.
    Fingerprint {
        /// Path to the architecture document file.
        file: PathBuf,
    },
    /// Print a deterministically canonicalized representation of a document.
    Format {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Target output format.
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },
    /// Export generated JSON Schema projections derived from canonical Rust types.
    ExportJsonSchema {
        /// Which schema contract to emit.
        #[arg(value_enum, default_value_t = SchemaTarget::Document)]
        target: SchemaTarget,
    },
    /// Manage AWS Architecture Icons catalog (sync, update cache, search, inspect).
    Icons {
        #[command(subcommand)]
        command: IconsCommands,
    },
}

#[derive(Debug, Subcommand)]
enum IconsCommands {
    /// Build-time / repository sync: parse an AWS icon ZIP archive and write catalog + SVGs to --out.
    Sync {
        /// Local AWS icon package ZIP file (offline mode).
        #[arg(long, conflicts_with = "url")]
        archive: Option<PathBuf>,
        /// Explicit HTTPS URL of an official AWS icon package ZIP.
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
        /// Explicit HTTPS URL of an official AWS icon package ZIP.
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
        /// Optional explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
    },
    /// Display loaded catalog origin, capability mode, counts, and curated rule coverage.
    Info {
        /// Optional explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SchemaTarget {
    Document,
    TopologyPatch,
    LayoutPatch,
    AiWireRequest,
    GeneratedCatalog,
    CuratedRules,
    SimulationRun,
}

fn load_document(path: &Path) -> Result<ArchitectureDocument, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read '{}': {err}", path.display()))?;

    let is_json = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));

    let parsed = if is_json {
        parse_json(&raw)
    } else {
        parse_yaml(&raw)
    };
    parsed.map_err(format_schema_error)
}

fn format_schema_error(err: SchemaError) -> String {
    match err {
        SchemaError::ValidationFailed { report } => {
            let mut lines = vec![format!(
                "validation failed with {} error(s):",
                report.errors().count()
            )];
            for issue in &report.issues {
                lines.push(format!(
                    "  [{:?}] {} @ {}: {}",
                    issue.severity, issue.code, issue.path, issue.message
                ));
            }
            lines.join("\n")
        }
        other => other.to_string(),
    }
}

fn load_archive_bytes(
    archive: Option<&Path>,
    url: Option<&str>,
) -> Result<(Vec<u8>, Option<String>), String> {
    if let Some(local_path) = archive {
        let bytes = fs::read(local_path).map_err(|err| {
            format!(
                "failed reading local archive '{}': {err}",
                local_path.display()
            )
        })?;
        return Ok((bytes, None));
    }

    let archive_url = if let Some(explicit_url) = url {
        explicit_url.to_string()
    } else {
        let html_bytes = fetch_https_bounded(OFFICIAL_AWS_ICONS_PAGE_URL, MAX_HTML_BYTES)?;
        let html = String::from_utf8_lossy(&html_bytes);
        discover_aws_icon_archive_url(&html).ok_or_else(|| {
            format!(
                "could not discover official Icon-package_*.zip link on '{OFFICIAL_AWS_ICONS_PAGE_URL}'; pass --url or --archive"
            )
        })?
    };

    let bytes = fetch_https_bounded(&archive_url, MAX_ARCHIVE_BYTES)?;
    Ok((bytes, Some(archive_url)))
}

fn run_icons_sync_to(
    target_dir: &Path,
    archive: Option<&Path>,
    url: Option<&str>,
) -> Result<(), String> {
    let (bytes, archive_url) = load_archive_bytes(archive, url)?;
    let provenance = ArchiveProvenance {
        page_url: Some(OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
        archive_url,
        retrieved_at: None,
    };

    let output = parse_aws_icon_zip(&bytes, provenance, ArchiveParseOptions::default())
        .map_err(|err| format!("archive sync failed: {err}"))?;

    let outcome = write_staged_catalog(target_dir, &output)?;
    let embedded = p2a_catalog::CatalogRegistry::from_embedded()
        .map_err(|err| format!("failed loading curated rules: {err}"))?;
    let uncovered = compute_uncovered_services(&output.catalog, embedded.rules());

    match outcome {
        WriteOutcome::Unchanged => {
            println!(
                "Catalog is already up to date ({}); nothing written.",
                output.catalog.content_hash
            );
        }
        WriteOutcome::Written => {
            println!("Synced AWS icon catalog to '{}'", target_dir.display());
            println!("  archive_sha256: {}", output.catalog.source.archive_sha256);
            println!("  content_hash:   {}", output.catalog.content_hash);
            if let Some(date) = &output.catalog.source.release_date {
                println!("  release_date:   {date}");
            }
            println!(
                "  counts:         categories={}, services={}, resources={}, groups={} ({} SVGs)",
                output.catalog.counts.categories,
                output.catalog.counts.services,
                output.catalog.counts.resources,
                output.catalog.counts.groups,
                output.assets.len()
            );
            if !uncovered.is_empty() {
                println!(
                    "  uncovered_services ({}): {}",
                    uncovered.len(),
                    uncovered
                        .iter()
                        .take(10)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
    Ok(())
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Commands::Validate {
            file,
            strict_aws,
            catalog,
            json,
        } => {
            let doc = load_document(&file)?;
            let (registry, origin) = load_catalog_registry(catalog.as_deref())?;
            let validator = ArchitectureValidator::new(&registry);
            let report = validator.validate(
                &doc,
                ValidatorOptions {
                    strict_aws,
                    include_best_practices: true,
                },
            );

            if json {
                let payload = serde_json::json!({
                    "ok": !report.has_errors(),
                    "document_id": doc.meta.id,
                    "schema_version": doc.schema_version,
                    "spec_revision": doc.spec_revision,
                    "catalog_origin": origin.describe(),
                    "catalog_asset_mode": registry.asset_mode().as_str(),
                    "error_count": report.errors().count(),
                    "warning_count": report.warnings().count(),
                    "issues": report.issues,
                });
                let pretty = serde_json::to_string_pretty(&payload)
                    .map_err(|err| format!("failed to serialize validation JSON: {err}"))?;
                println!("{pretty}");
                return if report.has_errors() {
                    Err(format!(
                        "validation failed with {} error(s)",
                        report.errors().count()
                    ))
                } else {
                    Ok(())
                };
            }

            for warning in report.warnings() {
                eprintln!(
                    "WARNING [{}] @ {}: {}",
                    warning.code, warning.path, warning.message
                );
            }

            if report.has_errors() {
                for err in report.errors() {
                    eprintln!("ERROR   [{}] @ {}: {}", err.code, err.path, err.message);
                }
                return Err(format!(
                    "validation failed with {} error(s) and {} warning(s)",
                    report.errors().count(),
                    report.warnings().count()
                ));
            }

            println!(
                "OK: '{}' (schema_version={}, spec_revision={}, pages={}, warnings={}, catalog={})",
                doc.meta.id,
                doc.schema_version,
                doc.spec_revision,
                doc.pages.len(),
                report.warnings().count(),
                registry.asset_mode().as_str()
            );
            Ok(())
        }
        Commands::Fingerprint { file } => {
            let doc = load_document(&file)?;
            let report = p2a_schema::validate_document(&doc);
            if report.has_errors() {
                return Err(format_schema_error(SchemaError::ValidationFailed {
                    report,
                }));
            }
            let topo = fingerprint_topology(&doc).map_err(format_schema_error)?;
            let layout = fingerprint_layout(&doc).map_err(format_schema_error)?;
            let full = fingerprint_full(&doc).map_err(format_schema_error)?;
            let payload = serde_json::json!({
                "document_id": doc.meta.id,
                "document_revision": doc.document_revision,
                "topology_fingerprint": topo,
                "layout_fingerprint": layout,
                "full_fingerprint": full,
            });
            let pretty = serde_json::to_string_pretty(&payload)
                .map_err(|err| format!("failed to format fingerprint JSON: {err}"))?;
            println!("{pretty}");
            Ok(())
        }
        Commands::Format { file, format } => {
            let doc = load_document(&file)?;
            let report = p2a_schema::validate_document(&doc);
            if report.has_errors() {
                return Err(format_schema_error(SchemaError::ValidationFailed {
                    report,
                }));
            }
            let rendered = match format {
                OutputFormat::Yaml => to_canonical_yaml(&doc),
                OutputFormat::Json => to_canonical_json(&doc),
            }
            .map_err(format_schema_error)?;
            print!("{rendered}");
            Ok(())
        }
        Commands::ExportJsonSchema { target } => {
            let schema = match target {
                SchemaTarget::Document => document_json_schema(),
                SchemaTarget::TopologyPatch => topology_patch_json_schema(),
                SchemaTarget::LayoutPatch => layout_patch_json_schema(),
                SchemaTarget::AiWireRequest => ai_wire_request_json_schema(),
                SchemaTarget::GeneratedCatalog => generated_catalog_json_schema(),
                SchemaTarget::CuratedRules => curated_rules_json_schema(),
                SchemaTarget::SimulationRun => simulation_run_json_schema(),
            };
            let json = schema_to_pretty_json(&schema).map_err(format_schema_error)?;
            println!("{json}");
            Ok(())
        }
        Commands::Icons { command } => match command {
            IconsCommands::Sync { archive, url, out } => {
                run_icons_sync_to(&out, archive.as_deref(), url.as_deref())
            }
            IconsCommands::Update { archive, url } => {
                let cache_dir = default_cache_dir()?;
                run_icons_sync_to(&cache_dir, archive.as_deref(), url.as_deref())
            }
            IconsCommands::Search {
                query,
                limit,
                catalog,
            } => {
                let (registry, _origin) = load_catalog_registry(catalog.as_deref())?;
                let hits = registry.search(&query, limit);
                if hits.is_empty() {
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
            IconsCommands::Info { catalog } => {
                let (registry, origin) = load_catalog_registry(catalog.as_deref())?;
                let c = registry.catalog();
                let uncovered = registry.uncovered_service_ids();
                let payload = serde_json::json!({
                    "origin": origin.describe(),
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
                let pretty = serde_json::to_string_pretty(&payload)
                    .map_err(|err| format!("failed to format info JSON: {err}"))?;
                println!("{pretty}");
                Ok(())
            }
        },
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
