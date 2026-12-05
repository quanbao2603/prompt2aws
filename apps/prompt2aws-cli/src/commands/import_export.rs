//! `import` (Draw.io) and `export-json-schema` CLI subcommands.

use std::fs;
use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{DrawioImportOptions, RenderArchitectureRequest};
use p2a_layout::layout_result_json_schema;
use p2a_schema::json_schema::{
    ai_wire_request_json_schema, curated_rules_json_schema, document_json_schema,
    generated_catalog_json_schema, layout_patch_json_schema, schema_to_pretty_json,
    simulation_run_json_schema, topology_patch_json_schema,
};
use p2a_schema::to_canonical_yaml;

use crate::commands::output::format_schema_error;
use crate::commands::CliFailure;
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

#[derive(Debug, Subcommand)]
pub enum ImportCommands {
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

#[derive(Debug, Args)]
pub struct ExportJsonSchemaArgs {
    /// Which schema contract to emit.
    #[arg(value_enum, default_value_t = SchemaTarget::Document)]
    pub target: SchemaTarget,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SchemaTarget {
    Document,
    TopologyPatch,
    LayoutPatch,
    LayoutResult,
    AiWireRequest,
    GeneratedCatalog,
    CuratedRules,
    SimulationRun,
}

pub fn run_import(command: ImportCommands) -> Result<(), CliFailure> {
    match command {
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
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::read_only(catalog.as_deref()))
                    .map_err(CliFailure::runtime)?;
            let mut render_req = RenderArchitectureRequest::default();
            render_req.validator_options.strict_aws = strict_aws;
            render_req.validator_options.include_best_practices = true;

            let result = runtime
                .services
                .import_drawio_preview(
                    &bytes,
                    &DrawioImportOptions {
                        document_id,
                        page_name,
                        ..DrawioImportOptions::default()
                    },
                    render_req.validator_options,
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
                    CliRuntime::validate_output_path(path).map_err(CliFailure::runtime)?;
                    if path.exists() && !yes {
                        return Err(CliFailure::validation(format!(
                            "import preview requires approval (--yes) before overwriting existing '{}'",
                            path.display()
                        )));
                    }
                    runtime
                        .write_file_atomic(path, canonical.as_bytes())
                        .map_err(CliFailure::runtime)?;
                }
                None => print!("{canonical}"),
            }

            Ok(())
        }
    }
}

pub fn run_export_json_schema(args: ExportJsonSchemaArgs) -> Result<(), CliFailure> {
    let schema = match args.target {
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
