//! Bounded `--dir` batch document validation (`C2-3`).

use std::path::Path;

use p2a_application::{redact_chat_text, RenderArchitectureRequest};
use p2a_schema::{ArchitectureDocument, ValidationReport};

use crate::commands::eca_batch::scan_p2a_directory_bounded;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

pub(crate) fn validate_against_runtime(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    strict_aws: bool,
) -> ValidationReport {
    let mut render_req = RenderArchitectureRequest::default();
    render_req.validator_options.strict_aws = strict_aws;
    render_req.validator_options.include_best_practices = true;
    runtime
        .services
        .validator
        .validate_document(doc, render_req.validator_options)
}

pub(crate) fn run_validate_dir(
    dir: &Path,
    strict_aws: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let entries = scan_p2a_directory_bounded(dir)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut files_json = Vec::with_capacity(entries.len());

    for entry in &entries {
        match &entry.outcome {
            Ok(doc) => {
                let report = validate_against_runtime(&runtime, doc, strict_aws);
                let ok = !report.has_errors();
                if ok {
                    passed += 1;
                } else {
                    failed += 1;
                }
                if json {
                    files_json.push(serde_json::json!({
                        "path": entry.rel_uri,
                        "ok": ok,
                        "document_id": doc.meta.id,
                        "error_count": report.errors().count(),
                        "warning_count": report.warnings().count(),
                        "issues": report.issues,
                    }));
                } else if ok {
                    println!(
                        "OK: {} (doc='{}', warnings={})",
                        entry.rel_uri,
                        doc.meta.id,
                        report.warnings().count()
                    );
                } else {
                    println!(
                        "FAIL: {} (doc='{}', errors={}, warnings={})",
                        entry.rel_uri,
                        doc.meta.id,
                        report.errors().count(),
                        report.warnings().count()
                    );
                    if !global.suppress_stderr_text() {
                        for err in report.errors() {
                            eprintln!(
                                "ERROR   [{}] {} @ {}: {}",
                                err.code, entry.rel_uri, err.path, err.message
                            );
                        }
                    }
                }
            }
            Err(err_msg) => {
                failed += 1;
                let clean = redact_chat_text(err_msg);
                if json {
                    files_json.push(serde_json::json!({
                        "path": entry.rel_uri,
                        "ok": false,
                        "error": clean,
                    }));
                } else {
                    println!("FAIL: {} (read/parse error)", entry.rel_uri);
                    if !global.suppress_stderr_text() {
                        eprintln!("ERROR   [BATCH_READ_ERROR] {}: {}", entry.rel_uri, clean);
                    }
                }
            }
        }
    }

    if json {
        let payload = serde_json::json!({
            "files_scanned": entries.len(),
            "passed": passed,
            "failed": failed,
            "files": files_json,
        });
        let pretty = serde_json::to_string_pretty(&payload).map_err(|err| {
            CliFailure::runtime(format!("failed to serialize batch validation JSON: {err}"))
        })?;
        println!("{pretty}");
    } else {
        println!(
            "Batch validate: files_scanned={} passed={} failed={}",
            entries.len(),
            passed,
            failed
        );
    }

    if failed > 0 {
        return Err(CliFailure::validation(format!(
            "batch validation failed for {failed} of {} file(s)",
            entries.len()
        )));
    }
    Ok(())
}
