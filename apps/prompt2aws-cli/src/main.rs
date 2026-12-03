mod auth_cmd;
mod cache_store;
mod composition;
mod eca_cmd;
mod net_guard;

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand, ValueEnum};
use p2a_ai::{SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    AiArchitectureService, ApplicationError, CommitProposalRequest, ExportArchitectureRequest,
    ExportArchitectureService, ExportFormat, GenerateTopologyRequest, ImportArchitectureService,
    LayoutService, PatchTopologyRequest, RenderArchitectureRequest,
};
use p2a_catalog::{
    compute_uncovered_services, discover_aws_icon_archive_url, parse_aws_icon_zip,
    ArchiveParseOptions, ArchiveProvenance, OFFICIAL_AWS_ICONS_PAGE_URL,
};
use p2a_export::DrawioImportOptions;
use p2a_layout::{layout_result_json_schema, render_debug_svg, LayoutOptions};
use p2a_ports::{ApprovalActor, DefaultApprovalPolicy, NeverCancelled};
use p2a_schema::json_schema::{
    ai_wire_request_json_schema, curated_rules_json_schema, document_json_schema,
    generated_catalog_json_schema, layout_patch_json_schema, schema_to_pretty_json,
    simulation_run_json_schema, topology_patch_json_schema,
};
use p2a_schema::layout::ThemePreset;
use p2a_schema::AiSelection;
use p2a_schema::{
    fingerprint_full, fingerprint_layout, fingerprint_topology, parse_json, parse_yaml,
    to_canonical_json, to_canonical_yaml, ArchitectureDocument, SchemaError,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::cache_store::{
    default_cache_dir, load_catalog_registry, write_staged_catalog, FilesystemIconAssetProvider,
    WriteOutcome,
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
    /// Validate and compute deterministic compound layout and orthogonal edge routes.
    Layout {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Specific page ID to lay out (defaults to all pages).
        #[arg(long)]
        page: Option<String>,
        /// Enforce strict AWS scope validation before layout.
        #[arg(long)]
        strict_aws: bool,
        /// Optional explicit catalog directory containing catalog.generated.json + assets.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit LayoutResult JSON to stdout.
        #[arg(long)]
        json: bool,
        /// Emit hard/soft quality metrics and exit with code 1 if any hard invariant is violated.
        #[arg(long)]
        metrics: bool,
        /// Write an opt-in debug wireframe SVG to the specified file path (not production export).
        #[arg(long)]
        debug_svg: Option<PathBuf>,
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
    /// Manage BYOK AI provider credentials in the OS Keyring (never writes keys to disk or logs).
    Auth {
        #[command(subcommand)]
        command: auth_cmd::AuthCommands,
    },
    /// Manage AWS Architecture Icons catalog (sync, update cache, search, inspect).
    Icons {
        #[command(subcommand)]
        command: IconsCommands,
    },
    /// Validate, lay out, and export a document to SVG / PNG / Draw.io / Mermaid.
    Render {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Output format.
        #[arg(long, value_enum, default_value_t = CliExportFormat::Svg)]
        format: CliExportFormat,
        /// Specific page ID to render (defaults to the first page).
        #[arg(long)]
        page: Option<String>,
        /// Output file path (defaults to stdout for text formats).
        #[arg(long)]
        out: Option<PathBuf>,
        /// PNG raster scale in 1..=4.
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        /// Theme preset applied to SVG/PNG output.
        #[arg(long, value_enum, default_value_t = ThemePresetArg::AwsOfficial)]
        theme: ThemePresetArg,
        /// Enforce strict AWS scope validation before rendering.
        #[arg(long)]
        strict_aws: bool,
        /// Optional explicit catalog directory containing catalog.generated.json + assets.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit a machine-readable JSON report alongside the artifact.
        #[arg(long)]
        json_report: bool,
    },
    /// Import a Draw.io file and write the resulting canonical document preview.
    Import {
        #[command(subcommand)]
        command: ImportCommands,
    },
    /// Generate a new canonical AWS architecture document from a natural-language prompt.
    Generate {
        /// Architecture prompt (secrets are automatically redacted before outbound calls).
        prompt: String,
        /// AI provider adapter to invoke.
        #[arg(long, value_enum, default_value_t = composition::AiProviderArg::Mock)]
        provider: composition::AiProviderArg,
        /// Optional provider model override.
        #[arg(long)]
        model: Option<String>,
        /// Optional local Ollama endpoint override (loopback only).
        #[arg(long)]
        ollama_endpoint: Option<String>,
        /// Output document path (.p2a.yaml).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Maximum bounded self-healing rounds (1..=5).
        #[arg(long, default_value_t = 3)]
        max_heal: u8,
        /// Explicitly approve committing the validated proposal without interactive prompt.
        #[arg(long)]
        yes: bool,
        /// Preview diff, validation, and layout only without committing or writing files.
        #[arg(long)]
        dry_run: bool,
        /// Optional explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit machine-readable JSON summary to stdout.
        #[arg(long)]
        json_report: bool,
    },
    /// Surgically edit an existing architecture document via semantic AI patch (preserves layout_overrides).
    Edit {
        /// Path to the existing .p2a.yaml or .p2a.json document.
        file: PathBuf,
        /// Edit instruction prompt.
        prompt: String,
        /// AI provider adapter to invoke.
        #[arg(long, value_enum, default_value_t = composition::AiProviderArg::Mock)]
        provider: composition::AiProviderArg,
        /// Optional provider model override.
        #[arg(long)]
        model: Option<String>,
        /// Optional local Ollama endpoint override (loopback only).
        #[arg(long)]
        ollama_endpoint: Option<String>,
        /// Target page ID (defaults to first page).
        #[arg(long)]
        page: Option<String>,
        /// Comma-separated selected node IDs for targeted context.
        #[arg(long)]
        select: Option<String>,
        /// Maximum bounded self-healing rounds (1..=5).
        #[arg(long, default_value_t = 3)]
        max_heal: u8,
        /// Explicitly approve committing the validated proposal without interactive prompt.
        #[arg(long)]
        yes: bool,
        /// Preview diff and validation without modifying the file.
        #[arg(long)]
        dry_run: bool,
        /// Optional explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit machine-readable JSON summary to stdout.
        #[arg(long)]
        json_report: bool,
    },
    /// Read-only AWS / MiniStack resource discovery preview (requires approval before write).
    Discover {
        /// Discovery target: aws | mock | ministack | ministack-live.
        #[arg(long, default_value = "mock")]
        target: String,
        /// AWS region (e.g. us-east-1).
        #[arg(long, default_value = "us-east-1")]
        region: String,
        /// Optional AWS CLI profile name from ~/.aws/credentials (never persisted).
        #[arg(long)]
        profile: Option<String>,
        /// Optional output file path (requires --yes to overwrite).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Preview only without writing files.
        #[arg(long)]
        dry_run: bool,
        /// Explicitly approve writing the discovered document.
        #[arg(long)]
        yes: bool,
        /// Emit JSON summary report.
        #[arg(long)]
        json_report: bool,
    },
    /// Generate offline deterministic Terraform HCL baseline (never runs terraform apply).
    Terraform {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Target output directory for .tf files (omit or use --dry-run to preview).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Preview only without writing .tf files.
        #[arg(long)]
        dry_run: bool,
        /// Approve writing Terraform bundle files.
        #[arg(long)]
        yes: bool,
        /// Emit JSON report.
        #[arg(long)]
        json_report: bool,
    },
    /// Estimate monthly AWS cost offline (never mutates the document).
    Price {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Optional AWS region override.
        #[arg(long)]
        region: Option<String>,
        /// Emit JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Run bounded, deterministic local discrete-event simulation (never mutates the document).
    Simulate {
        /// Path to the architecture document file.
        file: PathBuf,
        /// Deterministic RNG seed.
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Maximum discrete events budget (1..=500000).
        #[arg(long, default_value_t = 50_000)]
        max_events: u64,
        /// Number of synthetic requests to inject.
        #[arg(long, default_value_t = 200)]
        requests: u32,
        /// Emit JSON SimulationRun report.
        #[arg(long)]
        json: bool,
    },
    /// Run a 6-pillar AWS Well-Architected & Security/Cost review on a canonical document.
    Review {
        /// Path to `.p2a.yaml` or `.p2a.json`.
        file: PathBuf,
        /// Optional monthly USD budget threshold.
        #[arg(long)]
        budget: Option<f64>,
        /// Output format (markdown or json).
        #[arg(long, value_enum, default_value_t = eca_cmd::ReviewFormat::Markdown)]
        format: eca_cmd::ReviewFormat,
        /// Include NotApplicable rules explicitly for full audit trail.
        #[arg(long)]
        include_na: bool,
    },
    /// Evaluate realtime security & cost guardrails (exits non-zero when blocked).
    Guardrails {
        /// Path to `.p2a.yaml` or `.p2a.json`.
        file: PathBuf,
        /// Enforce strict blocking on Critical and High findings.
        #[arg(long)]
        strict: bool,
        /// Optional monthly USD budget threshold.
        #[arg(long)]
        budget: Option<f64>,
        /// Emit JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Validate or import Terraform HCL, Terraform JSON state/plan, and CloudFormation/CDK templates.
    Iac {
        #[command(subcommand)]
        command: eca_cmd::IacCommands,
    },
    /// Compare diagrams with external IaC sources and generate approval-gated bi-directional proposals.
    Sync {
        #[command(subcommand)]
        command: eca_cmd::SyncCommands,
    },
}

#[derive(Debug, Subcommand)]
enum ImportCommands {
    /// Import a .drawio / .xml file into a canonical .p2a.yaml preview document.
    Drawio {
        /// Path to the Draw.io file.
        file: PathBuf,
        /// Output document path (defaults to stdout; overwriting an existing file requires --yes).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting an existing file at --out (AGENTS.md §8).
        #[arg(long)]
        yes: bool,
        /// Document id assigned to the imported document.
        #[arg(long, default_value = "imported-drawio")]
        document_id: String,
        /// Page name assigned to the imported document.
        #[arg(long, default_value = "Page-1")]
        page_name: String,
        /// Enforce strict AWS scope validation on the imported preview.
        #[arg(long)]
        strict_aws: bool,
        /// Optional explicit catalog directory.
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Emit a machine-readable JSON report to stderr.
        #[arg(long)]
        json_report: bool,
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
enum CliExportFormat {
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
enum OutputFormat {
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ThemePresetArg {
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SchemaTarget {
    Document,
    TopologyPatch,
    LayoutPatch,
    LayoutResult,
    AiWireRequest,
    GeneratedCatalog,
    CuratedRules,
    SimulationRun,
}

#[derive(Debug)]
struct CliFailure {
    code: u8,
    message: String,
}

impl CliFailure {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }

    fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
}

impl From<String> for CliFailure {
    fn from(message: String) -> Self {
        Self::validation(message)
    }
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

fn run(cli: Cli) -> Result<(), CliFailure> {
    match cli.command {
        Commands::Auth { command } => {
            let store = p2a_infrastructure::build_default_secret_store();
            auth_cmd::run_auth_cli(command, store.as_ref()).map_err(CliFailure::runtime)?;
            Ok(())
        }
        Commands::Layout {
            file,
            page,
            strict_aws,
            catalog,
            json,
            metrics,
            debug_svg,
        } => {
            let doc = load_document(&file).map_err(CliFailure::runtime)?;
            let (registry, _origin) =
                load_catalog_registry(catalog.as_deref()).map_err(CliFailure::runtime)?;
            let service = LayoutService::new(&registry);
            let request = RenderArchitectureRequest {
                page_id: page,
                validator_options: ValidatorOptions {
                    strict_aws,
                    include_best_practices: true,
                },
                layout_options: LayoutOptions::default(),
            };

            let rendered = match service.render_architecture(&doc, &request) {
                Ok(res) => res,
                Err(ApplicationError::ValidationBlocked { report }) => {
                    for err in report.errors() {
                        eprintln!("ERROR   [{}] @ {}: {}", err.code, err.path, err.message);
                    }
                    return Err(CliFailure::validation(format!(
                        "validation blocked layout with {} error(s)",
                        report.errors().count()
                    )));
                }
                Err(ApplicationError::Layout(err)) => {
                    return Err(CliFailure::runtime(format!(
                        "[{}] {}",
                        err.error_code(),
                        err
                    )));
                }
                Err(ApplicationError::Export(err)) => {
                    return Err(CliFailure::runtime(format!(
                        "[{}] {}",
                        err.error_code(),
                        err
                    )));
                }
                Err(ApplicationError::PageNotFound { page_id }) => {
                    return Err(CliFailure::validation(format!(
                        "requested page '{page_id}' was not found in the document"
                    )));
                }
                Err(other) => {
                    return Err(CliFailure::runtime(format!(
                        "[{}] {}",
                        other.error_code(),
                        other
                    )));
                }
            };

            for warning in rendered.validation.warnings() {
                eprintln!(
                    "WARNING [{}] @ {}: {}",
                    warning.code, warning.path, warning.message
                );
            }

            if let Some(svg_path) = debug_svg.as_deref() {
                validate_safe_output_path(svg_path)?;
                if let Some(parent) = svg_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent).map_err(|err| {
                            CliFailure::runtime(format!(
                                "failed creating parent directory '{}': {err}",
                                parent.display()
                            ))
                        })?;
                    }
                }
                let first = rendered.layouts.first().ok_or_else(|| {
                    CliFailure::runtime("document produced zero pages for debug SVG output")
                })?;
                let svg_text = render_debug_svg(first);
                fs::write(svg_path, svg_text).map_err(|err| {
                    CliFailure::runtime(format!(
                        "failed writing debug SVG '{}': {err}",
                        svg_path.display()
                    ))
                })?;
            }

            let hard_violations: usize = rendered
                .layouts
                .iter()
                .map(|l| l.quality.hard.total_violations())
                .sum();

            if json {
                let pretty = if rendered.layouts.len() == 1 {
                    serde_json::to_string_pretty(&rendered.layouts[0])
                } else {
                    serde_json::to_string_pretty(&rendered.layouts)
                }
                .map_err(|err| {
                    CliFailure::runtime(format!("failed serializing layout JSON: {err}"))
                })?;
                println!("{pretty}");
            } else if metrics {
                let payload = serde_json::json!({
                    "document_id": doc.meta.id,
                    "pages": rendered.layouts.iter().map(|l| serde_json::json!({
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
                for l in &rendered.layouts {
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

            if metrics && hard_violations > 0 {
                return Err(CliFailure::validation(format!(
                    "layout quality audit detected {hard_violations} hard invariant violation(s)"
                )));
            }
            Ok(())
        }
        Commands::Render {
            file,
            format,
            page,
            out,
            scale,
            theme,
            strict_aws,
            catalog,
            json_report,
        } => {
            let doc = load_document(&file).map_err(CliFailure::runtime)?;
            let (registry, origin) =
                load_catalog_registry(catalog.as_deref()).map_err(CliFailure::runtime)?;
            let assets = FilesystemIconAssetProvider::from_origin(&origin);

            let service = ExportArchitectureService::new(&registry);
            let request = ExportArchitectureRequest {
                format: format.into(),
                page_id: page,
                validator_options: ValidatorOptions {
                    strict_aws,
                    include_best_practices: true,
                },
                layout_options: LayoutOptions::default(),
                theme: theme.into(),
                edge_routing: p2a_schema::layout::EdgeRoutingStyle::Orthogonal,
                png_scale: scale,
            };

            let rendered = service
                .export(&doc, &request, &assets)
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

            write_output_artifact(&rendered.output, out.as_deref())?;

            if json_report {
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
                let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
                    CliFailure::runtime(format!("failed serializing report JSON: {err}"))
                })?;
                eprintln!("{pretty}");
            }

            Ok(())
        }
        Commands::Import { command } => match command {
            ImportCommands::Drawio {
                file,
                out,
                yes,
                document_id,
                page_name,
                strict_aws,
                catalog,
                json_report,
            } => {
                let bytes = fs::read(&file).map_err(|err| {
                    CliFailure::runtime(format!("failed reading '{}': {err}", file.display()))
                })?;
                let (registry, _origin) =
                    load_catalog_registry(catalog.as_deref()).map_err(CliFailure::runtime)?;
                let service = ImportArchitectureService::new(&registry);
                let result = service
                    .import_drawio(
                        &bytes,
                        &DrawioImportOptions {
                            document_id,
                            page_name,
                        },
                        ValidatorOptions {
                            strict_aws,
                            include_best_practices: true,
                        },
                    )
                    .map_err(|err| CliFailure::runtime(format!("[{}] {err}", err.error_code())))?;

                for warning in &result.import.warnings {
                    eprintln!("WARNING [{}]: {}", warning.code, warning.message);
                }
                for issue in result.validation.warnings() {
                    eprintln!(
                        "WARNING [{}] @ {}: {}",
                        issue.code, issue.path, issue.message
                    );
                }

                let canonical =
                    to_canonical_yaml(&result.import.document).map_err(format_schema_error)?;

                if json_report {
                    let payload = serde_json::json!({
                        "fidelity": result.import.fidelity,
                        "requires_approval": result.import.requires_approval,
                        "summary": result.import.summary,
                        "warnings": result.import.warnings,
                        "validation_errors": result.validation.errors().count(),
                        "validation_warnings": result.validation.warnings().count(),
                    });
                    let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
                        CliFailure::runtime(format!("failed serializing report JSON: {err}"))
                    })?;
                    eprintln!("{pretty}");
                }

                match out.as_deref() {
                    Some(path) => {
                        validate_safe_output_path(path)?;
                        if path.exists() && !yes {
                            return Err(CliFailure::validation(format!(
                                "import preview requires approval (--yes) before overwriting existing '{}'",
                                path.display()
                            )));
                        }
                        write_atomic_file(path, canonical.as_bytes())?;
                    }
                    None => print!("{canonical}"),
                }

                Ok(())
            }
        },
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
                    Err(CliFailure::validation(format!(
                        "validation failed with {} error(s)",
                        report.errors().count()
                    )))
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
                return Err(CliFailure::validation(format!(
                    "validation failed with {} error(s) and {} warning(s)",
                    report.errors().count(),
                    report.warnings().count()
                )));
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
                return Err(CliFailure::validation(format_schema_error(
                    SchemaError::ValidationFailed { report },
                )));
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
                return Err(CliFailure::validation(format_schema_error(
                    SchemaError::ValidationFailed { report },
                )));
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
                SchemaTarget::LayoutResult => layout_result_json_schema(),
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
                    .map_err(CliFailure::from)
            }
            IconsCommands::Update { archive, url } => {
                let cache_dir = default_cache_dir()?;
                run_icons_sync_to(&cache_dir, archive.as_deref(), url.as_deref())
                    .map_err(CliFailure::from)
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
        Commands::Generate {
            prompt,
            provider,
            model,
            ollama_endpoint,
            out,
            max_heal,
            yes,
            dry_run,
            catalog,
            json_report,
        } => {
            let (registry, _origin) = load_catalog_registry(catalog.as_deref())?;
            let ai_provider =
                composition::build_ai_provider(provider, model.clone(), ollama_endpoint)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
            let policy = DefaultApprovalPolicy;
            let svc = AiArchitectureService::new(&registry, &policy);
            let now = unix_now_secs();
            let req = GenerateTopologyRequest {
                document_id: "generated-architecture".to_string(),
                document_title: "Generated AWS Architecture".to_string(),
                page_id: "page_main".to_string(),
                page_name: "Main Architecture".to_string(),
                user_prompt: prompt,
                request_id: format!("cli-gen-{now}"),
                actor: ApprovalActor::CliUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: max_heal,
                    model,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
            };
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| CliFailure::runtime(format!("tokio runtime failed: {err}")))?;
            let preview = rt
                .block_on(svc.generate_topology(ai_provider.as_ref(), &req, &NeverCancelled))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;

            handle_ai_preview_output(
                &svc,
                None,
                &preview,
                out.as_deref(),
                yes,
                dry_run,
                json_report,
                now,
            )
        }
        Commands::Edit {
            file,
            prompt,
            provider,
            model,
            ollama_endpoint,
            page,
            select,
            max_heal,
            yes,
            dry_run,
            catalog,
            json_report,
        } => {
            let current_doc = load_document(&file)?;
            let target_page = page.unwrap_or_else(|| {
                current_doc
                    .pages
                    .first()
                    .map(|p| p.id.clone())
                    .unwrap_or_else(|| "page_main".to_string())
            });
            let mut selection = AiSelection::default();
            if let Some(sel) = select {
                selection.node_ids = sel
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            let (registry, _origin) = load_catalog_registry(catalog.as_deref())?;
            let ai_provider =
                composition::build_ai_provider(provider, model.clone(), ollama_endpoint)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
            let policy = DefaultApprovalPolicy;
            let svc = AiArchitectureService::new(&registry, &policy);
            let now = unix_now_secs();
            let req = PatchTopologyRequest {
                page_id: target_page,
                user_prompt: prompt,
                selection,
                request_id: format!("cli-edit-{now}"),
                actor: ApprovalActor::CliUser,
                now_epoch_secs: now,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: max_heal,
                    model,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
            };
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| CliFailure::runtime(format!("tokio runtime failed: {err}")))?;
            let preview = rt
                .block_on(svc.patch_topology(
                    ai_provider.as_ref(),
                    &current_doc,
                    &req,
                    &NeverCancelled,
                ))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;

            handle_ai_preview_output(
                &svc,
                Some(&current_doc),
                &preview,
                Some(&file),
                yes,
                dry_run,
                json_report,
                now,
            )
        }
        Commands::Discover {
            target,
            region,
            profile,
            out,
            dry_run,
            yes,
            json_report,
        } => {
            let (registry, _origin) = load_catalog_registry(None)?;
            let svc = p2a_application::CloudDiscoveryService::new(&registry);
            let adapter = composition::build_cloud_discovery(&target, &region, profile)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| CliFailure::runtime(format!("tokio runtime failed: {err}")))?;
            let preview = rt
                .block_on(svc.discover_preview(
                    adapter.as_ref(),
                    p2a_ports::DiscoveryRequest {
                        region,
                        ..Default::default()
                    },
                    None,
                    "discovered-architecture",
                    &NeverCancelled,
                ))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;

            if let Some(target_path) = out.as_deref() {
                if !dry_run {
                    if !yes {
                        return Err(CliFailure::validation(
                            "discovery import requires explicit --yes approval before writing file",
                        ));
                    }
                    validate_safe_output_path(target_path)?;
                    let yaml = to_canonical_yaml(&preview.proposed_document)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?;
                    write_atomic_file(target_path, yaml.as_bytes())?;
                }
            }
            if json_report || out.is_none() {
                let report = serde_json::json!({
                    "provenance": preview.provenance,
                    "merge_summary": preview.merge_summary,
                    "unknown_resource_ids": preview.unknown_resource_ids,
                    "validation_errors": preview.validation.errors().count(),
                    "requires_approval": preview.requires_approval,
                });
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            }
            Ok(())
        }
        Commands::Terraform {
            file,
            out,
            dry_run,
            yes,
            json_report,
        } => {
            let doc = load_document(&file)?;
            let (registry, _origin) = load_catalog_registry(None)?;
            let bundle = p2a_iac::generate_terraform_bundle(
                &doc,
                &registry,
                None,
                ValidatorOptions::default(),
            )
            .map_err(|err| CliFailure::validation(err.to_string()))?;

            if let Some(dir) = out.as_deref() {
                if !dry_run {
                    if !yes {
                        return Err(CliFailure::validation(
                            "writing Terraform HCL files requires explicit --yes approval (never runs apply)",
                        ));
                    }
                    validate_safe_output_path(dir)?;
                    for (fname, content) in &bundle.files {
                        write_atomic_file(&dir.join(fname), content.as_bytes())?;
                    }
                }
            }
            if json_report || out.is_none() {
                let report = serde_json::json!({
                    "provenance": bundle.provenance,
                    "files": bundle.files.keys().collect::<Vec<_>>(),
                    "mapped_resources": bundle.mapped_resources,
                    "unmapped_ids": bundle.unmapped_ids,
                    "warnings": bundle.warnings,
                    "requires_approval": bundle.requires_approval,
                });
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            }
            Ok(())
        }
        Commands::Price { file, region, json } => {
            let doc = load_document(&file)?;
            let report =
                p2a_application::estimate_architecture_cost_offline(&doc, region.as_deref())
                    .map_err(CliFailure::runtime)?;
            if json {
                let pretty = serde_json::to_string_pretty(&report)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "Estimated monthly AWS cost ({}, {}): ${:.2} (range ${:.2} - ${:.2}) [source: {}]",
                    report.region,
                    report.currency,
                    report.total_monthly_usd_est,
                    report.total_monthly_usd_min,
                    report.total_monthly_usd_max,
                    report.price_source
                );
                if !report.unpriced_node_ids.is_empty() {
                    println!("Unpriced nodes: {}", report.unpriced_node_ids.join(", "));
                }
            }
            Ok(())
        }
        Commands::Simulate {
            file,
            seed,
            max_events,
            requests,
            json,
        } => {
            let doc = load_document(&file)?;
            let run = p2a_simulation::simulate_architecture(
                &doc,
                &p2a_simulation::SimulationConfig {
                    seed,
                    max_events,
                    initial_requests: requests,
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .map_err(|err| CliFailure::validation(err.to_string()))?;
            if json {
                let pretty = serde_json::to_string_pretty(&run)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "Simulation {} status={:?} events={} p50={}ms p95={}ms errors={}",
                    run.run_id,
                    run.status,
                    run.metrics["events_processed"],
                    run.metrics["p50_latency_ms"],
                    run.metrics["p95_latency_ms"],
                    run.metrics["errors"]
                );
            }
            Ok(())
        }
        Commands::Review {
            file,
            budget,
            format,
            include_na,
        } => eca_cmd::handle_review(&file, budget, format, include_na)
            .map_err(CliFailure::validation),
        Commands::Guardrails {
            file,
            strict,
            budget,
            json,
        } => {
            let passed = eca_cmd::handle_guardrails(&file, strict, budget, json)
                .map_err(CliFailure::validation)?;
            if !passed {
                return Err(CliFailure::validation(
                    "architecture guardrails check blocked due to open findings",
                ));
            }
            Ok(())
        }
        Commands::Iac { command } => {
            let passed = eca_cmd::handle_iac_command(command).map_err(CliFailure::validation)?;
            if !passed {
                return Err(CliFailure::validation("IaC validation failed"));
            }
            Ok(())
        }
        Commands::Sync { command } => {
            eca_cmd::handle_sync_command(command).map_err(CliFailure::validation)
        }
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn handle_ai_preview_output(
    svc: &AiArchitectureService<'_>,
    existing_doc: Option<&ArchitectureDocument>,
    preview: &p2a_application::AiProposalPreview,
    out_path: Option<&Path>,
    yes: bool,
    dry_run: bool,
    json_report: bool,
    now_epoch_secs: u64,
) -> Result<(), CliFailure> {
    if let Some(diff) = &preview.diff {
        eprintln!(
            "AI Proposal [{}]: {}",
            preview.provenance.proposal_id, diff.patch_summary
        );
        for line in &diff.bullet_lines {
            eprintln!("  {line}");
        }
    }
    for issue in &preview.validation.issues {
        eprintln!(
            "{:?} [{}] @ {}: {}",
            issue.severity, issue.code, issue.path, issue.message
        );
    }

    if preview.status != SemanticHealStatus::ReadyForApproval {
        if json_report {
            let report = serde_json::json!({
                "status": preview.status,
                "provenance": preview.provenance,
                "rounds_used": preview.rounds_used,
                "validation_errors": preview.validation.errors().count(),
                "committed": false,
            });
            if let Ok(pretty) = serde_json::to_string_pretty(&report) {
                println!("{pretty}");
            }
        }
        return Err(CliFailure::validation(format!(
            "AI proposal did not pass validation/edit-gate (status={:?}, rounds={}); nothing committed",
            preview.status, preview.rounds_used
        )));
    }

    if dry_run {
        if json_report {
            let report = serde_json::json!({
                "status": preview.status,
                "provenance": preview.provenance,
                "rounds_used": preview.rounds_used,
                "diff": preview.diff,
                "requires_approval": preview.requires_approval,
                "committed": false,
                "dry_run": true,
            });
            let pretty = serde_json::to_string_pretty(&report)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        }
        return Ok(());
    }

    let approved = if yes {
        true
    } else {
        eprint!("Apply this AI proposal? [y/N]: ");
        let _ = io::stderr().flush();
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|err| CliFailure::runtime(format!("failed reading confirmation: {err}")))?;
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };

    if !approved {
        return Err(CliFailure::validation(
            "proposal cancelled by user; nothing committed",
        ));
    }

    let token = AiArchitectureService::issue_approval_token(preview, ApprovalActor::CliUser)
        .map_err(|err| CliFailure::validation(err.to_string()))?;

    let base_doc = match existing_doc {
        Some(doc) => doc.clone(),
        None => {
            let starter = ArchitectureDocument {
                schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
                spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
                document_revision: 0,
                meta: p2a_schema::DocumentMeta {
                    id: preview.provenance.document_id.clone(),
                    title: "Generated AWS Architecture".to_string(),
                    description: Some("Generated via prompt2aws semantic AI engine".to_string()),
                    default_region: Some("us-east-1".to_string()),
                    aws_account_alias: None,
                    catalog_ref: None,
                    tags: vec!["ai-generated".to_string()],
                },
                pages: vec![p2a_schema::ArchitecturePage {
                    id: preview.provenance.page_id.clone(),
                    name: "Main Architecture".to_string(),
                    direction: p2a_schema::FlowDirection::Lr,
                    profiles: vec!["aws".to_string()],
                    topology: p2a_schema::Topology::default(),
                    layout_overrides: p2a_schema::layout::LayoutOverrides::default(),
                    projections: Default::default(),
                }],
                profiles: Default::default(),
                extensions: std::collections::BTreeMap::new(),
            };
            p2a_schema::canonicalize_document(&starter)
        }
    };

    let committed = svc
        .commit_proposal(
            &base_doc,
            preview,
            &CommitProposalRequest {
                expected_document_revision: preview.provenance.base_document_revision,
                expected_topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                actor: ApprovalActor::CliUser,
                approval_token: Some(token),
                now_epoch_secs,
            },
        )
        .map_err(|err| CliFailure::validation(err.to_string()))?;

    let yaml = to_canonical_yaml(&committed.document)
        .map_err(|err| CliFailure::runtime(format!("failed serializing document: {err}")))?;

    if let Some(target) = out_path {
        validate_safe_output_path(target)?;
        write_atomic_file(target, yaml.as_bytes())?;
    } else if !json_report {
        print!("{yaml}");
    }

    if json_report {
        let report = serde_json::json!({
            "status": preview.status,
            "provenance": preview.provenance,
            "rounds_used": preview.rounds_used,
            "diff": preview.diff,
            "audit_event": committed.audit_event,
            "committed": true,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}

/// Writes an export artifact to `path`, or prints text formats to stdout.
///
/// Binary formats require an explicit `--out` path so stdout is never polluted.
fn write_output_artifact(
    output: &p2a_export::ExportOutput,
    path: Option<&Path>,
) -> Result<(), CliFailure> {
    match path {
        Some(target) => {
            validate_safe_output_path(target)?;
            write_atomic_file(target, &output.bytes)
        }
        None => match output.as_str() {
            Ok(text) => {
                print!("{text}");
                Ok(())
            }
            Err(_) => Err(CliFailure::runtime(format!(
                "{} output is binary; pass --out <path>",
                output.format
            ))),
        },
    }
}

/// Atomically writes bytes via a sibling temporary file + rename so failures never leave partial files.
fn write_atomic_file(target: &Path, bytes: &[u8]) -> Result<(), CliFailure> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                CliFailure::runtime(format!(
                    "failed creating parent directory '{}': {err}",
                    parent.display()
                ))
            })?;
        }
    }
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output");
    let tmp_path = target.with_file_name(format!(".{file_name}.p2a-tmp"));
    fs::write(&tmp_path, bytes).map_err(|err| {
        CliFailure::runtime(format!(
            "failed staging output '{}': {err}",
            tmp_path.display()
        ))
    })?;
    if target.exists() {
        let _ = fs::remove_file(target);
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CliFailure::runtime(format!(
            "failed finalizing output '{}': {err}",
            target.display()
        )));
    }
    Ok(())
}

fn validate_safe_output_path(path: &Path) -> Result<(), CliFailure> {
    let text = path.to_string_lossy();
    if text.is_empty() || text.chars().any(|c| c.is_control()) {
        return Err(CliFailure::runtime(
            "invalid output path: must be non-empty and free of control characters",
        ));
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("error: {}", failure.message);
            ExitCode::from(failure.code)
        }
    }
}
