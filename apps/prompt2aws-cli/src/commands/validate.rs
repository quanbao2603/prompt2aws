//! `validate`, `fingerprint`, and `format` CLI subcommands.

use clap::{Args, ValueEnum};
use p2a_application::RenderArchitectureRequest;
use p2a_schema::{
    fingerprint_full, fingerprint_layout, fingerprint_topology, to_canonical_json,
    to_canonical_yaml, SchemaError,
};

use crate::commands::input::{load_document_from_target, InputTargetArgs};
use crate::commands::output::format_schema_error;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct ValidateArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Enforce strict AWS scope checks (e.g. VPC boundary and catalog_ref required for AWS services).
    #[arg(long)]
    pub strict_aws: bool,
    /// Emit machine-readable JSON report to stdout.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct FingerprintArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
}

#[derive(Debug, Args)]
pub struct FormatArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Target output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Yaml,
    Json,
}

pub fn run_validate(args: ValidateArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let mut render_req = RenderArchitectureRequest::default();
    render_req.validator_options.strict_aws = args.strict_aws;
    render_req.validator_options.include_best_practices = true;
    let report = runtime
        .services
        .validator
        .validate_document(&doc, render_req.validator_options);
    let asset_mode_str = runtime.services.catalog.asset_mode_str();

    if args.json {
        let payload = serde_json::json!({
            "ok": !report.has_errors(),
            "document_id": doc.meta.id,
            "schema_version": doc.schema_version,
            "spec_revision": doc.spec_revision,
            "catalog_origin": runtime.catalog_origin(),
            "catalog_asset_mode": asset_mode_str,
            "error_count": report.errors().count(),
            "warning_count": report.warnings().count(),
            "issues": report.issues,
        });
        let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
            CliFailure::runtime(format!("failed to serialize validation JSON: {err}"))
        })?;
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

    if !runtime.is_quiet() {
        for warning in report.warnings() {
            eprintln!(
                "WARNING [{}] @ {}: {}",
                warning.code, warning.path, warning.message
            );
        }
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
        asset_mode_str
    );
    Ok(())
}

pub fn run_fingerprint(args: FingerprintArgs, _global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let report = p2a_schema::validate_document(&doc);
    if report.has_errors() {
        return Err(CliFailure::validation(format_schema_error(
            SchemaError::ValidationFailed { report },
        )));
    }
    let topo = fingerprint_topology(&doc)
        .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let layout =
        fingerprint_layout(&doc).map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let full =
        fingerprint_full(&doc).map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let payload = serde_json::json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topo,
        "layout_fingerprint": layout,
        "full_fingerprint": full,
    });
    let pretty = serde_json::to_string_pretty(&payload)
        .map_err(|err| CliFailure::runtime(format!("failed to format fingerprint JSON: {err}")))?;
    println!("{pretty}");
    Ok(())
}

pub fn run_format(args: FormatArgs, _global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_from_target(input_target)?;
    let report = p2a_schema::validate_document(&doc);
    if report.has_errors() {
        return Err(CliFailure::validation(format_schema_error(
            SchemaError::ValidationFailed { report },
        )));
    }
    let rendered = match args.format {
        OutputFormat::Yaml => to_canonical_yaml(&doc),
        OutputFormat::Json => to_canonical_json(&doc),
    }
    .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    print!("{rendered}");
    Ok(())
}
