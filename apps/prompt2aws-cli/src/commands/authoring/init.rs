//! `init` CLI subcommand: instantiate built-in canonical AWS templates without creating a DB (`CLI-2`).

use std::path::PathBuf;

use clap::Args;
use p2a_application::SampleDocumentService;
use p2a_schema::{canonicalize_document, to_canonical_json, to_canonical_yaml};

use crate::commands::config::SampleKeyArg;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders;

#[derive(Debug, Args)]
pub struct InitArgs {
    /// List all available built-in sample template keys and exit.
    #[arg(long)]
    pub list_samples: bool,
    /// Built-in sample template key (default: blank).
    #[arg(long, value_enum, default_value_t = SampleKeyArg::Blank)]
    pub sample: SampleKeyArg,
    /// Optional document ID override.
    #[arg(long)]
    pub id: Option<String>,
    /// Optional document title override.
    #[arg(long)]
    pub title: Option<String>,
    /// Optional output file path (.p2a.yaml or .p2a.json; defaults to stdout).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Approve overwriting an existing --out file or writing outside workspace.
    #[arg(long)]
    pub yes: bool,
    /// Emit JSON (or JSON sample catalog when combined with --list-samples).
    #[arg(long)]
    pub json: bool,
}

pub fn run_init(args: InitArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    if args.list_samples {
        let keys = SampleDocumentService::list_sample_keys();
        if args.json {
            let entries: Vec<_> = keys
                .iter()
                .filter_map(|k| {
                    SampleDocumentService::parse_sample(k)
                        .ok()
                        .map(|(spec, doc)| {
                            serde_json::json!({
                                "key": spec.key,
                                "title": doc.meta.title,
                                "description": doc.meta.description,
                                "is_example": spec.is_example,
                            })
                        })
                })
                .collect();
            let pretty = serde_json::to_string_pretty(&serde_json::json!({ "samples": entries }))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            for k in keys {
                if let Ok((spec, doc)) = SampleDocumentService::parse_sample(k) {
                    println!(
                        "{:<26} {} - {}",
                        spec.key,
                        doc.meta.title,
                        doc.meta.description.as_deref().unwrap_or("")
                    );
                }
            }
        }
        return Ok(());
    }

    let writer = args
        .out
        .as_deref()
        .map(|_| composition_builders::build_output_writer(global))
        .transpose()?;
    let approved_out = match (writer.as_ref(), args.out.as_deref()) {
        (Some(w), Some(path)) => {
            Some(w.prepare_output_file(path, args.yes, false, "write initialized document")?)
        }
        _ => None,
    };

    let (_spec, mut doc) = SampleDocumentService::parse_sample(args.sample.as_str())
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if let Some(id) = args.id.filter(|s| !s.trim().is_empty()) {
        doc.meta.id = id;
    }
    if let Some(title) = args.title.filter(|s| !s.trim().is_empty()) {
        doc.meta.title = title;
    }
    let doc = canonicalize_document(&doc);

    let emit_json = args.json
        || args
            .out
            .as_deref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let rendered = if emit_json {
        to_canonical_json(&doc)
    } else {
        to_canonical_yaml(&doc)
    }
    .map_err(|err| CliFailure::runtime(err.to_string()))?;

    match (writer.as_ref(), approved_out.as_deref()) {
        (Some(w), Some(path)) => {
            w.write_file_atomic(path, rendered.as_bytes())?;
        }
        _ => print!("{rendered}"),
    }
    Ok(())
}
