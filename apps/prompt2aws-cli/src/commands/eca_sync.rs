//! `sync` (`diff`, `propose`) CLI subcommands (`ECA-6`..`ECA-7`, `CLI-0`).

use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};

use crate::commands::eca_iac::{read_source_concat_bounded, IacSourceKindArg};
use crate::commands::input::load_document_from_path;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SyncDirectionArg {
    DiagramToIac,
    IacToDiagram,
}

#[derive(Debug, Subcommand)]
pub enum SyncCommands {
    /// Compare a canonical diagram against Terraform / TF JSON / CloudFormation source (Drift Report).
    Diff {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram (or `-` for stdin).
        #[arg(long)]
        diagram: PathBuf,
        /// Path to external IaC source file or directory.
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Emit JSON DriftReport.
        #[arg(long)]
        json: bool,
    },
    /// Generate an approval-gated directional sync proposal (Diagram->IaC or IaC->Diagram).
    Propose {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram (or `-` for stdin).
        #[arg(long)]
        diagram: PathBuf,
        /// Path to external IaC source file or directory.
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Sync direction.
        #[arg(long, value_enum, default_value_t = SyncDirectionArg::IacToDiagram)]
        direction: SyncDirectionArg,
    },
}

pub fn run_sync(command: SyncCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    match command {
        SyncCommands::Diff {
            diagram,
            source,
            kind,
            json,
        } => {
            let doc = load_document_from_path(&diagram)?;
            let (source_id, content) = read_source_concat_bounded(&source, kind)?;
            let bundle = runtime
                .services
                .governance
                .compare_diagram_against_iac(
                    &doc,
                    kind.as_str(),
                    &source_id,
                    &content,
                    Default::default(),
                    &format!("epoch:{}", unix_now_secs()),
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&bundle.drift)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                );
            } else {
                println!(
                    "Drift Report ({}): in_sync={} drift_items={} stale_candidates={} requires_approval={}",
                    bundle.drift.report_id,
                    bundle.drift.in_sync_count,
                    bundle.drift.items.len(),
                    bundle.drift.stale_candidates.len(),
                    bundle.drift.requires_approval
                );
                for item in &bundle.drift.items {
                    println!(
                        "  [{:?}] {} ({}) stale={} -> {}",
                        item.kind,
                        item.identity_key,
                        item.resource_type,
                        item.stale_candidate,
                        item.recommended_action
                    );
                }
            }
            Ok(())
        }
        SyncCommands::Propose {
            diagram,
            source,
            kind,
            direction,
        } => {
            let doc = load_document_from_path(&diagram)?;
            let (source_id, content) = read_source_concat_bounded(&source, kind)?;
            let bundle = runtime
                .services
                .governance
                .compare_diagram_against_iac(
                    &doc,
                    kind.as_str(),
                    &source_id,
                    &content,
                    Default::default(),
                    &format!("epoch:{}", unix_now_secs()),
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            match direction {
                SyncDirectionArg::IacToDiagram => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.source_to_diagram_proposal)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    );
                }
                SyncDirectionArg::DiagramToIac => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.diagram_to_iac_proposal)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    );
                }
            }
            Ok(())
        }
    }
}
