//! Shared CLI document loading, schema error formatting, and structured output emission.

use std::path::Path;

use p2a_application::{AiProposalPreview, ExportOutput};
use p2a_schema::{ArchitectureDocument, SchemaError};

use crate::commands::input::{load_document_from_path, load_document_from_target, InputTarget};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliWorkspaceReadAccess as _};

pub fn load_document(path: &Path) -> Result<ArchitectureDocument, CliFailure> {
    load_document_from_path(path)
}

/// Loads an `ArchitectureDocument` from `FILE`, `-` (bounded stdin), or `--doc ID` (`ReadExisting`).
pub fn load_document_with_global(
    target: InputTarget<'_>,
    global: &GlobalCliArgs,
) -> Result<ArchitectureDocument, CliFailure> {
    match target {
        InputTarget::File(_) | InputTarget::Stdin => load_document_from_target(target),
        InputTarget::Doc(id) => {
            let ro = composition::build_read_only_runtime(global)?;
            match ro.db_state() {
                CliDbState::Ready { .. } | CliDbState::InMemory => {}
                CliDbState::NotInitialized => {
                    return Err(CliFailure::runtime(format!(
                        "document '{id}' not found (workspace database not initialized)"
                    )));
                }
                CliDbState::MigrationRequired { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} requires migration to v{expected}"
                    )));
                }
                CliDbState::FutureMigration { current, expected } => {
                    return Err(CliFailure::runtime(format!(
                        "database schema v{current} is newer than supported v{expected}"
                    )));
                }
            }
            ro.workspace_read_services()
                .open_document(id)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))
        }
    }
}

pub fn format_schema_error(err: SchemaError) -> String {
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

/// Prints text export formats to stdout or rejects binary formats lacking `--out`.
pub fn emit_output_stdout(output: &ExportOutput) -> Result<(), CliFailure> {
    match output.as_str() {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(_) => Err(CliFailure::runtime(format!(
            "{} output is binary; pass --out <path>",
            output.format
        ))),
    }
}

pub fn print_proposal_diagnostics(preview: &AiProposalPreview, quiet: bool) {
    if quiet {
        return;
    }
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
}

pub fn build_ai_starter_document(document_id: &str, page_id: &str) -> ArchitectureDocument {
    let starter = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: p2a_schema::DocumentMeta {
            id: document_id.to_string(),
            title: "Generated AWS Architecture".to_string(),
            description: Some("Generated via prompt2aws semantic AI engine".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["ai-generated".to_string()],
        },
        pages: vec![p2a_schema::ArchitecturePage {
            id: page_id.to_string(),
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
