//! Hidden `vision-score` CLI subcommand delegating scoring & Markdown rendering to `p2a_ai::benchmark`.
//!
//! Zero business logic in CLI and zero hexagonal bypass: writes outputs strictly via
//! `CliRuntime::write_file_atomic`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use clap::Args;
use p2a_ai::benchmark::{
    aggregate_suite_report, render_markdown_report, VisionBenchmarkCase, VisionBenchmarkCaseInput,
    VisionBenchmarkManifest, VisionBenchmarkSuiteReport, VisionGroundTruth,
};

use crate::commands::CliFailure;
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct VisionScoreArgs {
    /// Path to JSON file containing an array of `VisionBenchmarkCaseInput` records.
    #[arg(long)]
    pub batch: PathBuf,
    /// Path to `VisionBenchmarkManifest` JSON file.
    #[arg(long)]
    pub manifest: PathBuf,
    /// Output JSON path for the aggregated `VisionBenchmarkSuiteReport`.
    #[arg(long)]
    pub out_json: PathBuf,
    /// Output Markdown path for the rendered benchmark report.
    #[arg(long)]
    pub out_md: PathBuf,
    /// Optional baseline `VisionBenchmarkSuiteReport` JSON for Before-vs-After deltas.
    #[arg(long)]
    pub baseline: Option<PathBuf>,
    /// Benchmark phase label (e.g. `baseline` or `optimized`).
    #[arg(long, default_value = "baseline")]
    pub phase: String,
    /// Optional provider name for report metadata.
    #[arg(long)]
    pub provider: Option<String>,
    /// Optional model ID for report metadata.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional endpoint URL for report metadata.
    #[arg(long)]
    pub endpoint: Option<String>,
}

pub fn run_vision_score(args: VisionScoreArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_only(None))
        .map_err(CliFailure::runtime)?;

    let manifest_raw = fs::read_to_string(&args.manifest).map_err(|err| {
        CliFailure::validation(format!(
            "failed reading manifest '{}': {err}",
            args.manifest.display()
        ))
    })?;
    let manifest: VisionBenchmarkManifest = serde_json::from_str(&manifest_raw).map_err(|err| {
        CliFailure::validation(format!(
            "failed parsing manifest '{}': {err}",
            args.manifest.display()
        ))
    })?;

    let batch_raw = fs::read_to_string(&args.batch).map_err(|err| {
        CliFailure::validation(format!(
            "failed reading batch file '{}': {err}",
            args.batch.display()
        ))
    })?;
    let inputs: Vec<VisionBenchmarkCaseInput> =
        serde_json::from_str(&batch_raw).map_err(|err| {
            CliFailure::validation(format!(
                "failed parsing batch file '{}': {err}",
                args.batch.display()
            ))
        })?;

    let baseline_report = match args.baseline.as_deref() {
        Some(path) => {
            let raw = fs::read_to_string(path).map_err(|err| {
                CliFailure::validation(format!(
                    "failed reading baseline report '{}': {err}",
                    path.display()
                ))
            })?;
            let parsed: VisionBenchmarkSuiteReport = serde_json::from_str(&raw).map_err(|err| {
                CliFailure::validation(format!(
                    "failed parsing baseline report '{}': {err}",
                    path.display()
                ))
            })?;
            Some(parsed)
        }
        None => None,
    };

    let manifest_dir = args.manifest.parent().unwrap_or_else(|| Path::new("."));
    let ground_truths = load_ground_truths(manifest_dir, &manifest)?;

    let suite_report = aggregate_suite_report(
        &manifest,
        &ground_truths,
        &inputs,
        &args.phase,
        args.provider.as_deref(),
        args.model.as_deref(),
        args.endpoint.as_deref(),
    );
    let markdown = render_markdown_report(&suite_report, baseline_report.as_ref());

    let mut json_pretty = serde_json::to_string_pretty(&suite_report)
        .map_err(|err| CliFailure::runtime(format!("failed serializing suite report: {err}")))?;
    json_pretty.push('\n');

    runtime
        .write_file_atomic(&args.out_json, json_pretty.as_bytes())
        .map_err(CliFailure::runtime)?;
    runtime
        .write_file_atomic(&args.out_md, markdown.as_bytes())
        .map_err(CliFailure::runtime)?;

    let summary = serde_json::json!({
        "suite_id": suite_report.suite_id,
        "phase": suite_report.phase,
        "cases_reported": suite_report.cases.len(),
        "out_json": args.out_json.display().to_string(),
        "out_md": args.out_md.display().to_string(),
    });
    if let Ok(pretty) = serde_json::to_string_pretty(&summary) {
        println!("{pretty}");
    }
    Ok(())
}

fn load_ground_truths(
    manifest_dir: &Path,
    manifest: &VisionBenchmarkManifest,
) -> Result<BTreeMap<String, VisionGroundTruth>, CliFailure> {
    let mut map = BTreeMap::new();
    for entry in &manifest.cases {
        let Some(rel) = entry.expected_file.as_deref() else {
            continue;
        };
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
        {
            return Err(CliFailure::validation(format!(
                "invalid expected_file path '{}' in manifest entry '{}'",
                rel, entry.case_id
            )));
        }
        let full_path = manifest_dir.join(rel_path);
        let raw = fs::read_to_string(&full_path).map_err(|err| {
            CliFailure::validation(format!(
                "failed reading ground-truth file '{}': {err}",
                full_path.display()
            ))
        })?;
        let gt = serde_json::from_str::<VisionBenchmarkCase>(&raw)
            .map(|c| c.ground_truth)
            .or_else(|_| serde_json::from_str::<VisionGroundTruth>(&raw))
            .map_err(|err| {
                CliFailure::validation(format!(
                    "failed parsing ground-truth file '{}': {err}",
                    full_path.display()
                ))
            })?;
        map.insert(entry.case_id.clone(), gt);
    }
    Ok(map)
}
