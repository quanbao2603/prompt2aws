mod catalog_io;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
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

use crate::catalog_io::{default_cache_dir, execute_sync, load_catalog_registry};

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws",
    version,
    about = "AWS-first semantic architecture CLI (Stage 1: schema, catalog sync & AWS scope validation)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Parse and validate a .p2a.yaml or .p2a.json document (Schema + Catalog + AWS Scope + Best Practices).
    Validate {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Enforce strict AWS VPC boundary and catalog_ref rules as blocking errors.
        #[arg(long)]
        strict_aws: bool,
        /// Explicit catalog directory containing catalog.generated.json (overrides cache & embedded baseline).
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Output machine-readable JSON validation report.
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
    /// Manage official AWS Architecture Icons catalog (sync, runtime cache update, search, info).
    Icons {
        #[command(subcommand)]
        command: IconsCommand,
    },
}

#[derive(Debug, Subcommand)]
enum IconsCommand {
    /// Sync official AWS icon archive into a target directory (build-time / CI).
    Sync {
        /// Local AWS icon package ZIP archive (offline mode).
        #[arg(long)]
        archive: Option<PathBuf>,
        /// Explicit HTTPS archive URL (must satisfy SSRF allowlist).
        #[arg(long)]
        url: Option<String>,
        /// Output directory for catalog.generated.json and icons/.
        #[arg(long)]
        out: PathBuf,
    },
    /// Update the local runtime icon cache (~/.prompt2aws/icons or P2A_CACHE_DIR/icons).
    Update {
        /// Local AWS icon package ZIP archive (offline mode).
        #[arg(long)]
        archive: Option<PathBuf>,
        /// Explicit HTTPS archive URL (must satisfy SSRF allowlist).
        #[arg(long)]
        url: Option<String>,
    },
    /// Search AWS services, resources, categories, or acronyms (e.g. s3, ec2, lambda).
    Search {
        /// Search query (entry_id, alias, acronym, slug, or display name).
        query: String,
        /// Maximum number of results to display.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
    },
    /// Display active catalog provenance, asset capability mode, and curated rule coverage.
    Info {
        /// Explicit catalog directory.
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

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Commands::Validate {
            file,
            strict_aws,
            catalog,
            json,
        } => {
            let doc = load_document(&file)?;
            let registry = load_catalog_registry(catalog.as_deref())?;
            let validator = ArchitectureValidator::new(&registry);
            let report = validator.validate(&doc, ValidatorOptions { strict_aws });

            if json {
                let payload = serde_json::json!({
                    "document_id": doc.meta.id,
                    "schema_version": doc.schema_version,
                    "spec_revision": doc.spec_revision,
                    "valid": !report.has_errors(),
                    "error_count": report.errors().count(),
                    "warning_count": report.warnings().count(),
                    "issues": report.issues,
                });
                let pretty = serde_json::to_string_pretty(&payload)
                    .map_err(|err| format!("failed formatting validation JSON: {err}"))?;
                println!("{pretty}");
                if report.has_errors() {
                    return Err(format!(
                        "validation failed with {} blocking error(s)",
                        report.errors().count()
                    ));
                }
                return Ok(());
            }

            for err in report.errors() {
                eprintln!("ERROR [{}] @ {}: {}", err.code, err.path, err.message);
            }
            for warn in report.warnings() {
                eprintln!("WARNING [{}] @ {}: {}", warn.code, warn.path, warn.message);
            }

            if report.has_errors() {
                return Err(format!(
                    "validation failed with {} blocking error(s) and {} warning(s)",
                    report.errors().count(),
                    report.warnings().count()
                ));
            }

            println!(
                "OK: '{}' (schema_version={}, spec_revision={}, pages={}, warnings={})",
                doc.meta.id,
                doc.schema_version,
                doc.spec_revision,
                doc.pages.len(),
                report.warnings().count()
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
        Commands::Icons { command } => run_icons(command),
    }
}

fn run_icons(command: IconsCommand) -> Result<(), String> {
    match command {
        IconsCommand::Sync { archive, url, out } => {
            let report = execute_sync(archive.as_deref(), url.as_deref(), &out)?;
            print_sync_report(&report);
            Ok(())
        }
        IconsCommand::Update { archive, url } => {
            let cache_dir = default_cache_dir()?;
            let report = execute_sync(archive.as_deref(), url.as_deref(), &cache_dir)?;
            print_sync_report(&report);
            Ok(())
        }
        IconsCommand::Search {
            query,
            limit,
            catalog,
        } => {
            let registry = load_catalog_registry(catalog.as_deref())?;
            let hits = registry.search(&query, limit);
            if hits.is_empty() {
                println!("No catalog icons matching '{query}'.");
                let suggestions = registry.suggest_similar(&query, 3);
                if !suggestions.is_empty() {
                    println!("Did you mean: {}", suggestions.join(", "));
                }
                return Ok(());
            }
            for icon in hits {
                let aka = icon
                    .aka
                    .as_deref()
                    .map(|a| format!(" [{a}]"))
                    .unwrap_or_default();
                let rule_tag = match registry.rule_for(&icon.id) {
                    Some(p2a_catalog::ResolvedRule::Curated(r)) => format!("curated:{:?}", r.scope),
                    Some(p2a_catalog::ResolvedRule::Fallback(_)) => "fallback".to_string(),
                    None => "none".to_string(),
                };
                println!("{}  |  {}{}  |  {}", icon.id, icon.name, aka, rule_tag);
            }
            Ok(())
        }
        IconsCommand::Info { catalog } => {
            let registry = load_catalog_registry(catalog.as_deref())?;
            let cov = registry.rule_coverage();
            let payload = serde_json::json!({
                "origin": registry.origin(),
                "asset_mode": registry.asset_mode(),
                "schema_version": registry.catalog().schema_version,
                "release_date": registry.catalog().source.release_date,
                "content_hash": registry.catalog().content_hash,
                "counts": registry.catalog().counts,
                "rule_coverage": cov,
            });
            let pretty = serde_json::to_string_pretty(&payload)
                .map_err(|err| format!("failed formatting catalog info JSON: {err}"))?;
            println!("{pretty}");
            Ok(())
        }
    }
}

fn print_sync_report(report: &catalog_io::SyncExecutionReport) {
    if report.unchanged {
        println!(
            "Catalog in '{}' is already up to date ({}); nothing written.",
            report.target_dir.display(),
            report.output.catalog.content_hash
        );
        return;
    }
    let c = &report.output.catalog.counts;
    println!(
        "Synced AWS icon catalog to '{}': {} categories, {} services, {} resources, {} groups",
        report.target_dir.display(),
        c.categories,
        c.services,
        c.resources,
        c.groups
    );
    println!(
        "  archive_sha256: {}",
        report.output.catalog.source.archive_sha256
    );
    println!("  content_hash:   {}", report.output.catalog.content_hash);
    if !report.uncovered_service_ids.is_empty() {
        println!(
            "  uncovered services (fallback mode, {}): {}",
            report.uncovered_service_ids.len(),
            report
                .uncovered_service_ids
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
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
