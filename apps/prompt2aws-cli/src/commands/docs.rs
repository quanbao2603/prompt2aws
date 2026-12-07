//! `docs` (alias `workspace`) CLI subcommands: Git <-> SQLite bridge (`CLI-2`).

use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use p2a_application::CreateFromSampleRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::{canonicalize_document, to_canonical_json, to_canonical_yaml};

use crate::commands::docs_history::{
    check_db_ready, generate_nonce, run_audit, run_diff, run_restore, run_versions,
};
use crate::commands::docs_pages::{run_pages, PagesCommands};
use crate::commands::input::load_document_from_path;
use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum DocPullFormat {
    #[default]
    Yaml,
    Json,
}

#[derive(Debug, Subcommand)]
pub enum DocsCommands {
    /// List documents in the workspace SQLite database (read-existing, zero writes).
    List {
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Create a new document from a built-in sample (create-only, rev 0, conflict if exists).
    Create {
        /// Built-in sample template key.
        #[arg(long)]
        sample: String,
        /// Optional document ID override.
        #[arg(long)]
        id: Option<String>,
        /// Optional document title override.
        #[arg(long)]
        title: Option<String>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Export a persisted document canonically without mutating the DB.
    Pull {
        /// Document ID.
        id: String,
        /// Output format (`yaml` or `json`).
        #[arg(long, value_enum, default_value_t = DocPullFormat::Yaml)]
        format: DocPullFormat,
        /// Optional output file path (defaults to stdout).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approve overwriting existing --out or writing outside workspace.
        #[arg(long)]
        yes: bool,
    },
    /// Validate and push a `.p2a.yaml` / `.p2a.json` file (or `-`) into SQLite with CAS.
    Push {
        /// Source file path or `-` for bounded stdin.
        file: PathBuf,
        /// Optional explicit document ID override (reported explicitly).
        #[arg(long)]
        id: Option<String>,
        /// Expected live document revision when replacing an existing document.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Version history summary message.
        #[arg(long)]
        summary: Option<String>,
        /// Approve replacing an existing document without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Duplicate a persisted document to a fresh ID at revision 0.
    Duplicate {
        /// Source document ID.
        id: String,
        /// Optional title for the cloned copy.
        #[arg(long)]
        title: Option<String>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Delete a persisted document (requires CAS expected revision + human confirmation).
    Delete {
        /// Document ID.
        id: String,
        /// Expected live document revision.
        #[arg(long)]
        expected_revision: u64,
        /// Confirm destructive deletion without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// List immutable version snapshots of a document (read-existing).
    Versions {
        /// Document ID.
        id: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Show restore-direction diff between live document and a historical version (read-existing).
    Diff {
        /// Document ID.
        id: String,
        /// Target version ID.
        version_id: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Non-destructively restore a historical snapshot (increments live revision, CAS + audit).
    Restore {
        /// Document ID.
        id: String,
        /// Target version ID.
        version_id: String,
        /// Expected live document revision.
        #[arg(long)]
        expected_revision: u64,
        /// Confirm restoring snapshot without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// List redacted workspace audit events (read-existing).
    Audit {
        /// Optional document ID filter.
        #[arg(long)]
        doc: Option<String>,
        /// Maximum number of events to display (1..=500).
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Manage document pages (`list`, `add`, `rename`, `delete`).
    Pages {
        #[command(subcommand)]
        command: PagesCommands,
    },
}

pub fn run_docs(cmd: DocsCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match cmd {
        DocsCommands::List { json } => run_list(json, global),
        DocsCommands::Create {
            sample,
            id,
            title,
            json,
        } => run_create(sample, id, title, json, global),
        DocsCommands::Pull {
            id,
            format,
            out,
            yes,
        } => run_pull(id, format, out, yes, global),
        DocsCommands::Push {
            file,
            id,
            expected_revision,
            summary,
            yes,
            json,
        } => run_push(file, id, expected_revision, summary, yes, json, global),
        DocsCommands::Duplicate { id, title, json } => run_duplicate(id, title, json, global),
        DocsCommands::Delete {
            id,
            expected_revision,
            yes,
            json,
        } => run_delete(id, expected_revision, yes, json, global),
        DocsCommands::Versions { id, json } => run_versions(id, json, global),
        DocsCommands::Diff {
            id,
            version_id,
            json,
        } => run_diff(id, version_id, json, global),
        DocsCommands::Restore {
            id,
            version_id,
            expected_revision,
            yes,
            json,
        } => run_restore(id, version_id, expected_revision, yes, json, global),
        DocsCommands::Audit { doc, limit, json } => run_audit(doc, limit, json, global),
        DocsCommands::Pages { command } => run_pages(command, global),
    }
}

fn run_list(json: bool, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let docs = if check_db_ready(&ro)? {
        ro.services
            .workspace()
            .list_documents()
            .map_err(|err| CliFailure::from_application_error(&err))?
    } else {
        Vec::new()
    };
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "documents": docs,
            "count": docs.len(),
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if docs.is_empty() {
        println!("No documents in workspace.");
    } else {
        for d in &docs {
            println!(
                "{} | rev={} | title='{}'",
                d.id, d.document_revision, d.title
            );
        }
    }
    Ok(())
}

fn run_create(
    sample: String,
    id: Option<String>,
    title: Option<String>,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let out = runtime
        .services
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: sample,
                document_id: id,
                title,
            },
            &ApprovalActor::CliUser,
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "summary": out.summary,
            "version": out.version,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Created '{}' (rev {}, version {}).",
            out.summary.id, out.summary.document_revision, out.version.version_id
        );
    }
    Ok(())
}

fn run_pull(
    id: String,
    format: DocPullFormat,
    out: Option<PathBuf>,
    yes: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let approved_out = match out.as_deref() {
        Some(path) => Some(ro.prepare_output_file(path, yes, false, "pull document")?),
        None => None,
    };
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let doc = ro
        .services
        .workspace()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    let rendered = match format {
        DocPullFormat::Yaml => to_canonical_yaml(&doc),
        DocPullFormat::Json => to_canonical_json(&doc),
    }
    .map_err(|err| CliFailure::runtime(err.to_string()))?;
    match approved_out.as_deref() {
        Some(path) => {
            ro.write_file_atomic(path, rendered.as_bytes())?;
        }
        None => print!("{rendered}"),
    }
    Ok(())
}

fn run_duplicate(
    id: String,
    title: Option<String>,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let out = runtime
        .services
        .samples
        .save_document_copy(
            &runtime.services.workspace(),
            &id,
            title.as_deref(),
            &ApprovalActor::CliUser,
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "summary": out.summary,
            "version": out.version,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!("Duplicated '{}' -> '{}' (rev 0).", id, out.summary.id);
    }
    Ok(())
}

fn run_delete(
    id: String,
    expected_revision: u64,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let doc = ro
        .services
        .workspace()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    if doc.document_revision != expected_revision {
        return Err(CliFailure::conflict(format!(
            "expected revision {expected_revision}, found {}",
            doc.document_revision
        )));
    }
    confirm_or_require_yes(
        yes,
        &format!("Delete document '{id}' (revision {expected_revision})?"),
    )?;

    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let nonce = generate_nonce()?;
    let ws = runtime.services.workspace();
    let challenge = ws
        .request_delete_document_approval(
            &id,
            expected_revision,
            ApprovalActor::CliUser,
            nonce,
            runtime.services.approval_verifier.as_ref(),
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let deleted = ws
        .delete_document_approved(
            expected_revision,
            &id,
            &ApprovalActor::CliUser,
            Some(&challenge.approval_token),
            runtime.services.approval_verifier.as_ref(),
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "deleted": true,
            "document_id": deleted.id,
            "deleted_revision": deleted.document_revision,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Deleted document '{}' (rev {}).",
            deleted.id, deleted.document_revision
        );
    }
    Ok(())
}

fn run_push(
    file: PathBuf,
    id: Option<String>,
    expected_revision: Option<u64>,
    summary: Option<String>,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let mut doc = load_document_from_path(&file)?;
    if let Some(override_id) = id.filter(|s| !s.trim().is_empty()) {
        if override_id != doc.meta.id && !global.quiet {
            eprintln!(
                "INFO: overriding document ID '{}' -> '{override_id}'",
                doc.meta.id
            );
        }
        doc.meta.id = override_id;
    }

    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let existing = if check_db_ready(&ro)? {
        ro.services
            .workspace()
            .open_document(&doc.meta.id)
            .map_err(|err| CliFailure::from_application_error(&err))?
    } else {
        None
    };

    if let Some(ref cur) = existing {
        let Some(exp) = expected_revision else {
            return Err(CliFailure::conflict(format!(
                "document '{}' already exists at revision {}; pass --expected-revision {} to replace",
                doc.meta.id, cur.document_revision, cur.document_revision
            )));
        };
        if exp == cur.document_revision {
            let mut probe = doc.clone();
            probe.document_revision = cur.document_revision;
            let probe = canonicalize_document(&probe);
            if to_canonical_yaml(&probe).ok() == to_canonical_yaml(cur).ok() {
                if json {
                    let pretty = serde_json::to_string_pretty(&serde_json::json!({
                        "unchanged": true,
                        "document_id": cur.meta.id,
                        "document_revision": cur.document_revision,
                    }))
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                    println!("{pretty}");
                } else {
                    println!(
                        "Unchanged '{}' (rev {}); nothing committed.",
                        cur.meta.id, cur.document_revision
                    );
                }
                return Ok(());
            }
        }
        confirm_or_require_yes(
            yes,
            &format!(
                "Replace existing document '{}' (expected revision {exp})?",
                doc.meta.id
            ),
        )?;
    }

    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
    let sum_text = summary.unwrap_or_default();
    let (doc_summary, version, validation) = runtime
        .services
        .import_or_replace_document(
            doc,
            expected_revision,
            &ApprovalActor::CliUser,
            &sum_text,
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "unchanged": false,
            "summary": doc_summary,
            "version": version,
            "validation_warnings": validation.warnings().count(),
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Pushed '{}' (rev {}, version {}).",
            doc_summary.id, doc_summary.document_revision, version.version_id
        );
    }
    Ok(())
}
