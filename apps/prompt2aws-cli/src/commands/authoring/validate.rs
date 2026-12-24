//! `validate`, `fingerprint`, and `format` CLI subcommands (`CLI-0`, `C2-2`, `C2-3`).

use clap::{Args, ValueEnum};
use p2a_application::redact_chat_text;
use p2a_schema::{
    fingerprint_full, fingerprint_layout, fingerprint_topology, to_canonical_json,
    to_canonical_yaml, ArchitectureDocument, SchemaError, ValidationReport,
};

use super::validate_batch::run_validate_dir;
use crate::commands::formatting::format_utc_iso;
use crate::commands::input::format_schema_error;
use crate::commands::input::{
    load_document_from_path, parse_document_bytes, read_bounded_file_bytes,
    read_bounded_stdin_bytes, BatchInputTarget, BatchInputTargetArgs, InputTarget, InputTargetArgs,
    MAX_DOC_INPUT_BYTES,
};
use crate::commands::output::load_document_with_global;
use crate::commands::output::validate_against_runtime;
use crate::commands::watch::run_validate_dir_watch;
use crate::commands::watch::{
    run_doc_watch_with_ctrl_c, run_watch_with_ctrl_c, WatchLoopOptions, DEFAULT_WATCH_DEBOUNCE_MS,
    DEFAULT_WATCH_INTERVAL_MS, MAX_WATCH_DEBOUNCE_MS, MAX_WATCH_INTERVAL_MS, MIN_WATCH_DEBOUNCE_MS,
    MIN_WATCH_INTERVAL_MS,
};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess};

#[derive(Debug, Args)]
pub struct ValidateArgs {
    #[command(flatten)]
    pub target: BatchInputTargetArgs,
    /// Enforce strict AWS scope checks (e.g. VPC boundary and catalog_ref required for AWS services).
    #[arg(long)]
    pub strict_aws: bool,
    /// Emit machine-readable JSON report to stdout.
    #[arg(long)]
    pub json: bool,
    /// Watch the input file for changes and re-validate automatically (offline polling).
    #[arg(long)]
    pub watch: bool,
    /// Watch polling interval in milliseconds (`200..=5000`).
    #[arg(long, default_value_t = DEFAULT_WATCH_INTERVAL_MS, value_parser = clap::value_parser!(u64).range(MIN_WATCH_INTERVAL_MS..=MAX_WATCH_INTERVAL_MS))]
    pub interval_ms: u64,
    /// Watch settle debounce window in milliseconds (`50..=2000`) before re-validating (`C-P1-4`).
    #[arg(long, default_value_t = DEFAULT_WATCH_DEBOUNCE_MS, value_parser = clap::value_parser!(u64).range(MIN_WATCH_DEBOUNCE_MS..=MAX_WATCH_DEBOUNCE_MS))]
    pub debounce_ms: u64,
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
    /// Check if input is already canonically formatted (`exit 1` if formatting differs).
    #[arg(long)]
    pub check: bool,
    /// Rewrite the file atomically in place when formatting differs (rejects `--doc` and `-`).
    #[arg(long)]
    pub in_place: bool,
    /// Confirm overwriting `--in-place` without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Yaml,
    Json,
}

fn build_validate_json_value(
    runtime: &dyn CliReadAccess,
    doc: &ArchitectureDocument,
    report: &ValidationReport,
) -> serde_json::Value {
    let asset_mode_str = runtime.read_services().catalog_asset_mode_str();
    serde_json::json!({
        "ok": !report.has_errors(),
        "document_id": doc.meta.id,
        "schema_version": doc.schema_version,
        "spec_revision": doc.spec_revision,
        "catalog_origin": runtime.catalog_origin(),
        "catalog_asset_mode": asset_mode_str,
        "error_count": report.errors().count(),
        "warning_count": report.warnings().count(),
        "issues": report.issues,
    })
}

fn emit_single_validate_result(
    runtime: &dyn CliReadAccess,
    doc: &ArchitectureDocument,
    report: &ValidationReport,
    json: bool,
    suppress_errors: bool,
) -> Result<(), CliFailure> {
    if json {
        let payload = build_validate_json_value(runtime, doc, report);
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
        if !suppress_errors {
            for err in report.errors() {
                eprintln!("ERROR   [{}] @ {}: {}", err.code, err.path, err.message);
            }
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
        runtime.read_services().catalog_asset_mode_str()
    );
    Ok(())
}

pub fn run_validate(
    args: ValidateArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    match args.target.resolve()? {
        BatchInputTarget::Dir(dir) => {
            if args.watch {
                run_validate_dir_watch(
                    dir,
                    args.strict_aws,
                    args.json,
                    args.interval_ms,
                    args.debounce_ms,
                    global,
                    tokio_rt,
                )
            } else {
                run_validate_dir(dir, args.strict_aws, args.json, global)
            }
        }
        BatchInputTarget::Single(input_target) => {
            if args.watch {
                let runtime = composition_builders::build_compute_runtime(global)?;
                let suppress_stderr = global.suppress_stderr_text();
                return match input_target {
                    InputTarget::File(path) => {
                        let watch_path = path.to_path_buf();
                        run_watch_with_ctrl_c(
                            WatchLoopOptions {
                                path: &watch_path,
                                interval_ms: args.interval_ms,
                                debounce_ms: args.debounce_ms,
                                is_validate_mode: true,
                                suppress_stderr_text: suppress_stderr,
                            },
                            tokio_rt,
                            |bytes| {
                                let doc = match parse_document_bytes(bytes, Some(&watch_path)) {
                                    Ok(d) => d,
                                    Err(err) if args.json => {
                                        let line = serde_json::json!({
                                            "ok": false,
                                            "error": redact_chat_text(&err.message),
                                            "timestamp": format_utc_iso(unix_now_secs()),
                                        });
                                        println!(
                                            "{}",
                                            serde_json::to_string(&line)
                                                .map_err(|e| CliFailure::runtime(e.to_string()))?
                                        );
                                        return Ok(());
                                    }
                                    Err(err) => return Err(err),
                                };
                                let report = validate_against_runtime(&runtime, &doc, args.strict_aws);
                                if args.json {
                                    let val = build_validate_json_value(&runtime, &doc, &report);
                                    let line = serde_json::to_string(&val)
                                        .map_err(|e| CliFailure::runtime(e.to_string()))?;
                                    println!("{line}");
                                    Ok(())
                                } else {
                                    emit_single_validate_result(
                                        &runtime,
                                        &doc,
                                        &report,
                                        false,
                                        suppress_stderr,
                                    )
                                }
                            },
                        )
                    }
                    InputTarget::Doc(doc_id) => run_doc_watch_with_ctrl_c(
                        doc_id,
                        global,
                        args.interval_ms,
                        true,
                        suppress_stderr,
                        tokio_rt,
                        |doc| {
                            let report = validate_against_runtime(&runtime, doc, args.strict_aws);
                            if args.json {
                                let val = build_validate_json_value(&runtime, doc, &report);
                                let line = serde_json::to_string(&val)
                                    .map_err(|e| CliFailure::runtime(e.to_string()))?;
                                println!("{line}");
                                Ok(())
                            } else {
                                emit_single_validate_result(
                                    &runtime,
                                    doc,
                                    &report,
                                    false,
                                    suppress_stderr,
                                )
                            }
                        },
                    ),
                    InputTarget::Stdin => Err(CliFailure::runtime(
                        "--watch requires a workspace file path <FILE> or `--doc <ID>` (cannot watch stdin '-')",
                    )),
                };
            }

            let doc = load_document_with_global(input_target, global)?;
            let runtime = composition_builders::build_compute_runtime(global)?;
            let report = validate_against_runtime(&runtime, &doc, args.strict_aws);
            emit_single_validate_result(&runtime, &doc, &report, args.json, global.is_json_errors())
        }
    }
}

pub fn run_fingerprint(args: FingerprintArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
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

pub fn run_format(args: FormatArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    if args.check && args.in_place {
        return Err(CliFailure::runtime(
            "cannot combine --check with --in-place",
        ));
    }
    let input_target = args.target.resolve()?;
    if args.in_place && !matches!(input_target, InputTarget::File(_)) {
        return Err(CliFailure::runtime(
            "--in-place requires a file path (cannot modify --doc or stdin '-')",
        ));
    }

    let (doc, raw_file_text) = match input_target {
        InputTarget::Stdin => {
            let bytes = read_bounded_stdin_bytes(MAX_DOC_INPUT_BYTES, "document")?;
            let text = String::from_utf8(bytes).map_err(|err| {
                CliFailure::validation(format!("stdin document is not valid UTF-8: {err}"))
            })?;
            let parsed = parse_document_bytes(text.as_bytes(), None)?;
            (parsed, Some(text))
        }
        InputTarget::File(path) if args.check || args.in_place => {
            let bytes = read_bounded_file_bytes(path, MAX_DOC_INPUT_BYTES, "document")?;
            let text = String::from_utf8(bytes).map_err(|err| {
                CliFailure::validation(format!(
                    "document '{}' is not valid UTF-8: {err}",
                    path.display()
                ))
            })?;
            let parsed = parse_document_bytes(text.as_bytes(), Some(path))?;
            (parsed, Some(text))
        }
        other => (load_document_with_global(other, global)?, None),
    };
    let report = p2a_schema::validate_document(&doc);
    if report.has_errors() {
        return Err(CliFailure::validation(format_schema_error(
            SchemaError::ValidationFailed { report },
        )));
    }
    let orig_fp = fingerprint_topology(&doc)
        .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let rendered = match args.format {
        OutputFormat::Yaml => to_canonical_yaml(&doc),
        OutputFormat::Json => to_canonical_json(&doc),
    }
    .map_err(|err| CliFailure::validation(format_schema_error(err)))?;

    if args.check {
        let matches = match raw_file_text.as_deref() {
            Some(raw) => raw == rendered,
            None => true,
        };
        if !matches {
            return Err(CliFailure::validation(
                "document is not canonically formatted; run `prompt2aws format --in-place`",
            ));
        }
        return Ok(());
    }

    if args.in_place {
        if raw_file_text.as_deref() == Some(rendered.as_str()) {
            return Ok(());
        }
        let InputTarget::File(path) = input_target else {
            return Err(CliFailure::runtime("--in-place requires a file path"));
        };
        let writer = composition_builders::build_output_writer(global)?;
        let approved =
            writer.prepare_output_file(path, args.yes, false, "format document in place")?;
        let disk_doc = load_document_from_path(&approved)?;
        let disk_fp = fingerprint_topology(&disk_doc)
            .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
        if disk_fp != orig_fp {
            return Err(CliFailure::conflict(
                "EDIT_GATE_CONFLICT: file changed on disk during formatting; aborting",
            ));
        }
        writer.write_file_atomic(&approved, rendered.as_bytes())?;
        return Ok(());
    }

    print!("{rendered}");
    Ok(())
}
