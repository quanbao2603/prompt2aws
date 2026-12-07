//! `import` (Draw.io) and `export-json-schema` CLI subcommands.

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

use crate::commands::input::{read_bounded_file_bytes, MAX_DOC_INPUT_BYTES};
use crate::commands::output::format_schema_error;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Subcommand)]
pub enum ImportCommands {
    /// Import a .drawio / .xml file into a canonical .p2a.yaml preview document.
    Drawio {
        /// Path to the Draw.io file.
        file: PathBuf,
        /// Output document path (defaults to stdout; overwriting an existing file or external write requires --yes).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting an existing file at --out or writing outside workspace (AGENTS.md §8).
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

pub fn run_import(command: ImportCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match command {
        ImportCommands::Drawio {
            file,
            out,
            yes,
            document_id,
            page_name,
            strict_aws,
            json_report,
        } => {
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
            let approved_out = match out.as_deref() {
                Some(path) => Some(runtime.prepare_output_file(
                    path,
                    yes,
                    false,
                    "write imported Draw.io document",
                )?),
                None => None,
            };
            let bytes = read_bounded_file_bytes(&file, MAX_DOC_INPUT_BYTES, "Draw.io file")?;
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
                .map_err(|err| CliFailure::from_application_error(&err))?;

            if !runtime.is_quiet() {
                for warning in &result.import.warnings {
                    eprintln!("WARNING [{}]: {}", warning.code, warning.message);
                }
                for issue in result.validation.warnings() {
                    eprintln!(
                        "WARNING [{}] @ {}: {}",
                        issue.code, issue.path, issue.message
                    );
                }
            }

            let canonical = to_canonical_yaml(&result.import.document)
                .map_err(|err| CliFailure::validation(format_schema_error(err)))?;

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

            match approved_out.as_deref() {
                Some(path) => {
                    runtime.write_file_atomic(path, canonical.as_bytes())?;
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
    let json = schema_to_pretty_json(&schema)
        .map_err(|err| CliFailure::runtime(format_schema_error(err)))?;
    println!("{json}");
    Ok(())
}
