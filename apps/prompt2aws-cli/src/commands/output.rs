//! Shared CLI document loading, schema error formatting, and workspace-safe output writing.

use std::fs;
use std::path::Path;

use p2a_application::{AiProposalPreview, ExportOutput};
use p2a_schema::{parse_json, parse_yaml, ArchitectureDocument, SchemaError};

use crate::commands::CliFailure;
use crate::composition::CliRuntime;

pub fn load_document(path: &Path) -> Result<ArchitectureDocument, String> {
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

/// Writes an export artifact to `path` via workspace-safe atomic storage, or prints text formats to stdout.
///
/// Binary formats require an explicit `--out` path so stdout is never polluted.
pub fn write_output_artifact(
    runtime: &CliRuntime,
    output: &ExportOutput,
    path: Option<&Path>,
) -> Result<(), CliFailure> {
    match path {
        Some(target) => runtime
            .write_file_atomic(target, &output.bytes)
            .map(|_| ())
            .map_err(CliFailure::runtime),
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

pub fn print_proposal_diagnostics(preview: &AiProposalPreview) {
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
