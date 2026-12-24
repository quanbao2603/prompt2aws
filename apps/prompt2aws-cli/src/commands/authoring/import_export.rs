//! `import` (Draw.io) and `export-json-schema` CLI subcommands.

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use p2a_application::{DrawioImportOptions, MermaidImportOptions};
use p2a_layout::layout_result_json_schema;
use p2a_schema::json_schema::{
    ai_wire_request_json_schema, curated_rules_json_schema, document_json_schema,
    generated_catalog_json_schema, layout_patch_json_schema, schema_to_pretty_json,
    simulation_run_json_schema, topology_patch_json_schema,
};
use p2a_schema::to_canonical_yaml;

use crate::commands::formatting::serialize_canonical_for_path;
use crate::commands::iac::{run_iac_import_args, IacImportRequest, IacSourceKindArg};
use crate::commands::input::format_schema_error;
use crate::commands::input::{read_bounded_file_bytes, MAX_DOC_INPUT_BYTES};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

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
        /// Emit a machine-readable JSON report to stdout (requires --out).
        #[arg(long = "json-report", visible_alias = "json")]
        json_report: bool,
    },
    /// Import a Mermaid flowchart / sequenceDiagram into a canonical .p2a.yaml preview document.
    Mermaid {
        /// Path to the Mermaid `.mmd` / `.md` file.
        file: PathBuf,
        /// Output document path (defaults to stdout; overwriting an existing file or external write requires --yes).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting an existing file at --out or writing outside workspace (AGENTS.md §8).
        #[arg(long)]
        yes: bool,
        /// Document id assigned to the imported document.
        #[arg(long, default_value = "imported-mermaid")]
        document_id: String,
        /// Page name assigned to the imported document.
        #[arg(long, default_value = "Mermaid Import")]
        page_name: String,
        /// Enforce strict AWS scope validation on the imported preview.
        #[arg(long)]
        strict_aws: bool,
        /// Emit a machine-readable JSON report to stdout (requires --out).
        #[arg(long = "json-report", visible_alias = "json")]
        json_report: bool,
    },
    /// Import Terraform HCL files or directory into a canonical `.p2a.yaml` preview (`C-P1-4`).
    Terraform {
        /// Path to `.tf` file or directory.
        path: PathBuf,
        /// Dry-run preview only (skips writing --out file).
        #[arg(long)]
        dry_run: bool,
        /// Optional output path for preview `.p2a.yaml`/`.p2a.json`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting existing --out or writing outside workspace.
        #[arg(long)]
        yes: bool,
        /// Emit JSON preview envelope.
        #[arg(long = "json-report", visible_alias = "json")]
        json: bool,
    },
    /// Import Terraform `show -json` state/plan into a canonical `.p2a.yaml` preview (`C-P1-4`).
    Tfjson {
        /// Path to Terraform JSON file.
        path: PathBuf,
        /// Dry-run preview only (skips writing --out file).
        #[arg(long)]
        dry_run: bool,
        /// Optional output path for preview `.p2a.yaml`/`.p2a.json`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting existing --out or writing outside workspace.
        #[arg(long)]
        yes: bool,
        /// Emit JSON preview envelope.
        #[arg(long = "json-report", visible_alias = "json")]
        json: bool,
    },
    /// Import CloudFormation or CDK template into a canonical `.p2a.yaml` preview (`C-P1-4`).
    Cfn {
        /// Path to CloudFormation/CDK template file.
        path: PathBuf,
        /// Dry-run preview only (skips writing --out file).
        #[arg(long)]
        dry_run: bool,
        /// Optional output path for preview `.p2a.yaml`/`.p2a.json`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting existing --out or writing outside workspace.
        #[arg(long)]
        yes: bool,
        /// Emit JSON preview envelope.
        #[arg(long = "json-report", visible_alias = "json")]
        json: bool,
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
            if json_report && out.is_none() {
                return Err(CliFailure::usage(
                    "--json-report requires --out <PATH> when exporting artifact formats so stdout stays machine-readable",
                ));
            }
            let runtime = composition_builders::build_compute_runtime(global)?;
            let writer = out
                .as_deref()
                .map(|_| composition_builders::build_output_writer(global))
                .transpose()?;
            let approved_out = match (writer.as_ref(), out.as_deref()) {
                (Some(w), Some(path)) => Some(w.prepare_output_file(
                    path,
                    yes,
                    false,
                    "write imported Draw.io document",
                )?),
                _ => None,
            };
            let bytes = read_bounded_file_bytes(&file, MAX_DOC_INPUT_BYTES, "Draw.io file")?;

            let result = runtime
                .read_services()
                .import_drawio_preview(
                    &bytes,
                    &DrawioImportOptions {
                        document_id,
                        page_name,
                        ..DrawioImportOptions::default()
                    },
                    strict_aws,
                    true,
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

            let canonical = match approved_out.as_deref() {
                Some(path) => serialize_canonical_for_path(&result.import.document, path)?,
                None => to_canonical_yaml(&result.import.document)
                    .map_err(|err| CliFailure::validation(format_schema_error(err)))?,
            };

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
                println!("{pretty}");
            }

            match (writer.as_ref(), approved_out.as_deref()) {
                (Some(w), Some(path)) => {
                    w.write_file_atomic(path, canonical.as_bytes())?;
                }
                _ => print!("{canonical}"),
            }

            Ok(())
        }
        ImportCommands::Mermaid {
            file,
            out,
            yes,
            document_id,
            page_name,
            strict_aws,
            json_report,
        } => {
            if json_report && out.is_none() {
                return Err(CliFailure::usage(
                    "--json-report requires --out <PATH> when exporting artifact formats so stdout stays machine-readable",
                ));
            }
            let runtime = composition_builders::build_compute_runtime(global)?;
            let writer = out
                .as_deref()
                .map(|_| composition_builders::build_output_writer(global))
                .transpose()?;
            let approved_out = match (writer.as_ref(), out.as_deref()) {
                (Some(w), Some(path)) => Some(w.prepare_output_file(
                    path,
                    yes,
                    false,
                    "write imported Mermaid document",
                )?),
                _ => None,
            };
            let bytes = read_bounded_file_bytes(&file, MAX_DOC_INPUT_BYTES, "Mermaid file")?;
            let input = String::from_utf8(bytes)
                .map_err(|_| CliFailure::validation("Mermaid file must be valid UTF-8"))?;

            let result = runtime
                .read_services()
                .import_mermaid_preview(
                    &input,
                    &MermaidImportOptions {
                        document_id,
                        page_name,
                        ..MermaidImportOptions::default()
                    },
                    strict_aws,
                    true,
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

            let canonical = match approved_out.as_deref() {
                Some(path) => serialize_canonical_for_path(&result.import.document, path)?,
                None => to_canonical_yaml(&result.import.document)
                    .map_err(|err| CliFailure::validation(format_schema_error(err)))?,
            };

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
                println!("{pretty}");
            }

            match (writer.as_ref(), approved_out.as_deref()) {
                (Some(w), Some(path)) => {
                    w.write_file_atomic(path, canonical.as_bytes())?;
                }
                _ => print!("{canonical}"),
            }

            Ok(())
        }
        ImportCommands::Terraform {
            path,
            dry_run,
            out,
            yes,
            json,
        } => run_iac_import_args(
            IacImportRequest {
                path: &path,
                kind: IacSourceKindArg::Terraform,
                dry_run,
                out: out.as_deref(),
                yes,
                json,
            },
            global,
        ),
        ImportCommands::Tfjson {
            path,
            dry_run,
            out,
            yes,
            json,
        } => run_iac_import_args(
            IacImportRequest {
                path: &path,
                kind: IacSourceKindArg::Tfjson,
                dry_run,
                out: out.as_deref(),
                yes,
                json,
            },
            global,
        ),
        ImportCommands::Cfn {
            path,
            dry_run,
            out,
            yes,
            json,
        } => run_iac_import_args(
            IacImportRequest {
                path: &path,
                kind: IacSourceKindArg::Cloudformation,
                dry_run,
                out: out.as_deref(),
                yes,
                json,
            },
            global,
        ),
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
