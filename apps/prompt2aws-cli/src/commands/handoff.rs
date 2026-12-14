//! Companion loopback server discovery and deep-link approval handoff (`C3-1`, `ADR-020`).
//!
//! Strictly `ReadExisting` + zero `Command::new` (`Gate 5`) + zero network probing:
//! reads `.prompt2aws/server-runtime.json` via bounded symlink-safe I/O, validates loopback host,
//! port, schema version, and workspace identity hash, and formats RFC 3986 handoff URLs alongside
//! honest `"liveness_unverified"` status and structured `cli_argv` arrays.

use clap::Args;
use p2a_application::runtime_descriptor::build_web_canvas_handoff_url_with_page;
use p2a_application::{
    compute_workspace_id_hash, redact_chat_text, LoopbackRuntimeDescriptor,
    MAX_RUNTIME_DESCRIPTOR_BYTES, RUNTIME_DESCRIPTOR_LIVENESS_STATUS, RUNTIME_DESCRIPTOR_REL_PATH,
};
use serde_json::Value;

use crate::commands::format_utils::shell_quote_argv;
use crate::commands::proposals::check_read_existing_db_ready;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

const MAX_HANDOFF_ID_CHARS: usize = 256;

#[derive(Debug, Args)]
pub struct OpenArgs {
    /// Optional document ID to deep-link in Local Web Canvas (`#doc=<ID>`).
    #[arg(long, value_name = "ID")]
    pub doc: Option<String>,
    /// Optional page ID to deep-link in Local Web Canvas (`&page=<PAGE_ID>`; requires `--doc`).
    #[arg(long, value_name = "PAGE_ID")]
    pub page: Option<String>,
    /// Optional proposal ID to deep-link in Local Web Canvas (`&proposal=<PID>`).
    #[arg(long, value_name = "PID")]
    pub proposal: Option<String>,
    /// Print only the validated RFC 3986 deep-link URL to stdout (exits 2 if no descriptor).
    #[arg(long, conflicts_with = "json")]
    pub print_url: bool,
    /// Open the validated loopback Web Canvas URL in the system default browser (`ADR-021`).
    #[arg(long, conflicts_with = "print_url")]
    pub browser: bool,
    /// Emit machine-readable JSON handoff payload to stdout.
    #[arg(long)]
    pub json: bool,
}

fn validate_optional_handoff_id<'a>(
    raw: Option<&'a str>,
    label: &str,
) -> Result<Option<&'a str>, CliFailure> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let trimmed = val.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_HANDOFF_ID_CHARS
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(CliFailure::runtime(format!(
            "INVALID_HANDOFF_ID: {label} must be non-empty, <= {MAX_HANDOFF_ID_CHARS} chars, and free of control characters"
        ))
        .with_error_code("INVALID_HANDOFF_ID"));
    }
    if redact_chat_text(trimmed) != trimmed {
        return Err(CliFailure::runtime(format!(
            "INVALID_HANDOFF_ID: {label} contains redacted secret pattern and cannot appear in handoff URL"
        ))
        .with_error_code("INVALID_HANDOFF_ID"));
    }
    Ok(Some(trimmed))
}

/// Builds a structured CLI `argv` hint referencing verified subcommands and flags only.
pub fn build_handoff_cli_argv(doc_id: Option<&str>, proposal_id: Option<&str>) -> Vec<String> {
    match (proposal_id, doc_id) {
        (Some(pid), Some(did)) => vec![
            "prompt2aws".to_string(),
            "proposals".to_string(),
            "show".to_string(),
            pid.to_string(),
            "--doc".to_string(),
            did.to_string(),
        ],
        (Some(pid), None) => vec![
            "prompt2aws".to_string(),
            "proposals".to_string(),
            "show".to_string(),
            pid.to_string(),
        ],
        (None, Some(did)) => vec![
            "prompt2aws".to_string(),
            "docs".to_string(),
            "pull".to_string(),
            did.to_string(),
        ],
        (None, None) => vec![
            "prompt2aws".to_string(),
            "proposals".to_string(),
            "list".to_string(),
        ],
    }
}

/// Reads and validates `.prompt2aws/server-runtime.json` against schema, loopback-only host,
/// non-zero port, and current workspace identity hash.
pub fn inspect_runtime_descriptor(
    runtime: &CliRuntime,
) -> Result<Option<LoopbackRuntimeDescriptor>, CliFailure> {
    let Some(raw) = runtime.read_workspace_rel_bounded(
        RUNTIME_DESCRIPTOR_REL_PATH,
        MAX_RUNTIME_DESCRIPTOR_BYTES,
        "runtime descriptor",
    )?
    else {
        return Ok(None);
    };

    let desc = LoopbackRuntimeDescriptor::parse_json(&raw)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let canon_ws = runtime.canonical_workspace_dir()?;
    let expected_ws_id = compute_workspace_id_hash(&canon_ws.to_string_lossy());
    if desc.workspace_id != expected_ws_id {
        return Err(CliFailure::runtime(format!(
            "RUNTIME_DESCRIPTOR_WORKSPACE_MISMATCH: runtime descriptor workspace_id '{}' does not match current workspace '{}'",
            desc.workspace_id, expected_ws_id
        ))
        .with_error_code("RUNTIME_DESCRIPTOR_WORKSPACE_MISMATCH"));
    }
    Ok(Some(desc))
}

/// Builds a structured `prompt2aws-server` launch argv preserving `--workspace`, `--db`, and `--catalog`.
pub fn build_start_server_argv(global: &GlobalCliArgs) -> Vec<String> {
    let mut argv = vec!["prompt2aws-server".to_string()];
    if let Some(ws) = &global.workspace {
        argv.push("--workspace".to_string());
        argv.push(ws.to_string_lossy().into_owned());
    }
    if let Some(db) = &global.db {
        argv.push("--db".to_string());
        argv.push(db.to_string_lossy().into_owned());
    }
    if let Some(cat) = &global.catalog {
        argv.push("--catalog".to_string());
        argv.push(cat.to_string_lossy().into_owned());
    }
    argv
}

/// Builds a fail-safe `handoff` metadata object for `proposals list` / `proposals show`.
pub fn build_proposal_handoff_json(
    descriptor_state: &Result<Option<LoopbackRuntimeDescriptor>, CliFailure>,
    doc_id: Option<&str>,
    proposal_id: Option<&str>,
    global: &GlobalCliArgs,
) -> Value {
    let cli_argv = build_handoff_cli_argv(doc_id, proposal_id);
    let start_server_argv = build_start_server_argv(global);
    let start_server_cmd = shell_quote_argv(&start_server_argv);
    match descriptor_state {
        Ok(Some(desc)) => {
            match build_web_canvas_handoff_url_with_page(desc, doc_id, None, proposal_id) {
                Ok(url) => serde_json::json!({
                    "descriptor_present": true,
                    "server_status": "descriptor_present",
                    "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
                    "web_canvas_url": url,
                    "instance_id": desc.instance_id,
                    "mcp_http_enabled": desc.mcp_http_enabled,
                    "cli_argv": cli_argv,
                }),
                Err(err) => serde_json::json!({
                    "descriptor_present": true,
                    "server_status": "descriptor_present",
                    "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
                    "web_canvas_url": Value::Null,
                    "url_error": redact_chat_text(&err.to_string()),
                    "cli_argv": cli_argv,
                }),
            }
        }
        Ok(None) => serde_json::json!({
            "descriptor_present": false,
            "server_status": "unknown",
            "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
            "web_canvas_url": Value::Null,
            "cli_argv": cli_argv,
            "start_server_argv": start_server_argv,
            "hint": format!("Server status unknown (no .prompt2aws/server-runtime.json). Start Local Web Canvas with `{start_server_cmd}`."),
        }),
        Err(err) => serde_json::json!({
            "descriptor_present": true,
            "server_status": "invalid_descriptor",
            "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
            "web_canvas_url": Value::Null,
            "descriptor_error_code": err.error_code,
            "descriptor_error": redact_chat_text(&err.message),
            "cli_argv": cli_argv,
        }),
    }
}

pub fn run_open(args: OpenArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let clean_doc = validate_optional_handoff_id(args.doc.as_deref(), "doc_id")?;
    let clean_page = validate_optional_handoff_id(args.page.as_deref(), "page_id")?;
    let clean_proposal = validate_optional_handoff_id(args.proposal.as_deref(), "proposal_id")?;

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let db_ready = check_read_existing_db_ready(&runtime)?;

    let mut effective_doc = clean_doc.map(str::to_string);
    let mut workspace_db_verified = false;
    if db_ready {
        if let Some(pid) = clean_proposal {
            let summary = runtime
                .services
                .get_proposal_summary(pid, clean_doc, unix_now_secs())
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if effective_doc.is_none() && !summary.target_document_id.is_empty() {
                effective_doc = Some(summary.target_document_id);
            }
            workspace_db_verified = true;
        }
        if let Some(did) = effective_doc.as_deref() {
            if clean_proposal.is_none() || clean_page.is_some() {
                let found = runtime
                    .services
                    .workspace()
                    .open_document(did)
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                let doc_record = found.ok_or_else(|| {
                    CliFailure::runtime(format!(
                        "DOC_NOT_FOUND: document '{did}' not found in workspace"
                    ))
                    .with_error_code("DOC_NOT_FOUND")
                })?;
                if let Some(pg) = clean_page {
                    if !doc_record.pages.iter().any(|p| p.id == pg) {
                        let avail: Vec<&str> =
                            doc_record.pages.iter().map(|p| p.id.as_str()).collect();
                        return Err(CliFailure::validation(format!(
                            "PAGE_NOT_FOUND: page '{pg}' not found in document '{did}' (available pages: {})",
                            avail.join(", ")
                        ))
                        .with_error_code("PAGE_NOT_FOUND"));
                    }
                }
                workspace_db_verified = true;
            }
        }
    }

    if clean_page.is_some() && effective_doc.is_none() {
        return Err(CliFailure::validation(
            "PAGE_REQUIRES_DOC: --page requires --doc <ID> in Web Canvas handoff URL",
        )
        .with_error_code("PAGE_REQUIRES_DOC"));
    }

    let descriptor = inspect_runtime_descriptor(&runtime)?;
    let cli_argv = build_handoff_cli_argv(effective_doc.as_deref(), clean_proposal);
    let next_cli_cmd = shell_quote_argv(&cli_argv);
    let start_server_argv = build_start_server_argv(global);
    let start_server_cmd = shell_quote_argv(&start_server_argv);

    match descriptor {
        Some(desc) => {
            let url = build_web_canvas_handoff_url_with_page(
                &desc,
                effective_doc.as_deref(),
                clean_page,
                clean_proposal,
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;

            if args.browser {
                crate::browser_launch::launch_loopback_browser(&url)?;
            }
            if args.print_url {
                println!("{url}");
                return Ok(());
            }
            if args.json {
                let payload = serde_json::json!({
                    "schema_version": 1,
                    "descriptor_present": true,
                    "server_status": "descriptor_present",
                    "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
                    "web_canvas_url": url,
                    "host": desc.host,
                    "port": desc.port,
                    "instance_id": desc.instance_id,
                    "pid": desc.pid,
                    "mcp_http_enabled": desc.mcp_http_enabled,
                    "workspace_db_verified": workspace_db_verified,
                    "doc_id": effective_doc,
                    "page_id": clean_page,
                    "proposal_id": clean_proposal,
                    "cli_argv": cli_argv,
                    "start_server_argv": start_server_argv,
                });
                let pretty = serde_json::to_string_pretty(&payload)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!("Web Canvas URL  : {url}");
                println!(
                    "Server Status   : descriptor_present ({RUNTIME_DESCRIPTOR_LIVENESS_STATUS}; no HTTP probe sent)"
                );
                println!(
                    "Instance        : {} (pid={}, mcp_http_enabled={})",
                    desc.instance_id, desc.pid, desc.mcp_http_enabled
                );
                println!("Next CLI        : {next_cli_cmd}");
            }
            Ok(())
        }
        None => {
            if args.print_url || args.browser {
                return Err(CliFailure::runtime(format!(
                    "RUNTIME_DESCRIPTOR_MISSING: server status unknown ('.prompt2aws/server-runtime.json' not found); start Local Web Canvas with `{start_server_cmd}`"
                ))
                .with_error_code("RUNTIME_DESCRIPTOR_MISSING")
                .with_next_command(start_server_cmd));
            }
            let hint = format!(
                "Server status unknown (no .prompt2aws/server-runtime.json). Start Local Web Canvas with `{start_server_cmd}`."
            );
            if args.json {
                let payload = serde_json::json!({
                    "schema_version": 1,
                    "descriptor_present": false,
                    "server_status": "unknown",
                    "liveness_status": RUNTIME_DESCRIPTOR_LIVENESS_STATUS,
                    "web_canvas_url": Value::Null,
                    "workspace_db_verified": workspace_db_verified,
                    "doc_id": effective_doc,
                    "page_id": clean_page,
                    "proposal_id": clean_proposal,
                    "cli_argv": cli_argv,
                    "start_server_argv": start_server_argv,
                    "hint": hint,
                });
                let pretty = serde_json::to_string_pretty(&payload)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                println!(
                    "Server Status   : unknown ({RUNTIME_DESCRIPTOR_LIVENESS_STATUS}; {RUNTIME_DESCRIPTOR_REL_PATH} not found)"
                );
                println!("Web Canvas URL  : unavailable");
                println!("Hint            : {hint}");
                println!("Next CLI        : {next_cli_cmd}");
            }
            Ok(())
        }
    }
}
