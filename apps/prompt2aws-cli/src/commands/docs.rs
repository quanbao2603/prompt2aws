//! `docs` (alias `workspace`) CLI subcommands: Git <-> SQLite bridge (`CLI-2`).

use std::path::PathBuf;

use clap::Subcommand;
use p2a_application::CreateFromSampleRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::{to_canonical_json, to_canonical_yaml};

use crate::commands::cli_config::SampleKeyArg;
use crate::commands::docs_history::{
    check_db_ready, run_audit, run_diff, run_history, run_redo, run_restore, run_undo, run_versions,
};
use crate::commands::docs_mutations::{run_delete, run_push};
use crate::commands::docs_pages::{run_pages, PagesCommands};
use crate::commands::docs_show::{
    run_docs_list_paged, run_docs_reset_sample, run_docs_show, DocsResetSampleArgs, DocsShowArgs,
};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliWorkspaceReadAccess as _};

#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub enum DocPullFormat {
    #[default]
    Yaml,
    Json,
}

#[derive(Debug, Subcommand)]
pub enum DocsCommands {
    /// List documents in the workspace SQLite database (read-existing, zero writes).
    List {
        /// Maximum documents to return.
        #[arg(long)]
        limit: Option<usize>,
        /// Zero-based pagination offset cursor.
        #[arg(long, default_value_t = 0)]
        cursor: usize,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Inspect a persisted document page/section with pagination (read-existing).
    Show(DocsShowArgs),
    /// Create a new document from a built-in sample (create-only, rev 0, conflict if exists).
    Create {
        /// Built-in sample template key.
        #[arg(long, value_enum)]
        sample: SampleKeyArg,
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
    /// Reset an existing workspace document to a built-in sample template (CAS + approval).
    #[command(name = "reset-sample")]
    ResetSample(DocsResetSampleArgs),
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
    /// Show logical undo/redo cursor status and version history chain (read-existing).
    History {
        /// Document ID.
        id: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Step one logical version backward along the persistent parent version chain (CAS + audit).
    Undo {
        /// Document ID.
        id: String,
        /// Optional expected live document revision assertion (stale -> exit 3).
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Confirm undo without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Step one logical version forward along the persistent redo stack (CAS + audit).
    Redo {
        /// Document ID.
        id: String,
        /// Optional expected live document revision assertion (stale -> exit 3).
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Confirm redo without interactive TTY prompt.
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
        /// Optional actor substring filter.
        #[arg(long)]
        actor: Option<String>,
        /// Optional exact action filter.
        #[arg(long)]
        action: Option<String>,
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
        DocsCommands::List {
            limit,
            cursor,
            json,
        } => run_docs_list_paged(limit, cursor, json, global),
        DocsCommands::Show(args) => run_docs_show(args, global),
        DocsCommands::Create {
            sample,
            id,
            title,
            json,
        } => run_create(sample.as_str().to_string(), id, title, json, global),
        DocsCommands::ResetSample(args) => run_docs_reset_sample(args, global),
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
        DocsCommands::History { id, json } => run_history(id, json, global),
        DocsCommands::Undo {
            id,
            expected_revision,
            yes,
            json,
        } => run_undo(id, expected_revision, yes, json, global),
        DocsCommands::Redo {
            id,
            expected_revision,
            yes,
            json,
        } => run_redo(id, expected_revision, yes, json, global),
        DocsCommands::Audit {
            doc,
            actor,
            action,
            limit,
            json,
        } => run_audit(doc, actor, action, limit, json, global),
        DocsCommands::Pages { command } => run_pages(command, global),
    }
}

fn run_create(
    sample: String,
    id: Option<String>,
    title: Option<String>,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let now = unix_now_secs();
    let runtime = composition::build_writable_runtime(global)?;
    let out = runtime
        .services()
        .document_commands()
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
    let ro = composition::build_read_only_runtime(global)?;
    let output_writer = out
        .as_deref()
        .map(|_| composition::build_output_writer(global))
        .transpose()?;
    let approved_out = match (output_writer.as_ref(), out.as_deref()) {
        (Some(w), Some(path)) => Some(w.prepare_output_file(path, yes, false, "pull document")?),
        _ => None,
    };
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let doc = ro
        .workspace_read_services()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    let rendered = match format {
        DocPullFormat::Yaml => to_canonical_yaml(&doc),
        DocPullFormat::Json => to_canonical_json(&doc),
    }
    .map_err(|err| CliFailure::runtime(err.to_string()))?;
    match (output_writer.as_ref(), approved_out.as_deref()) {
        (Some(w), Some(path)) => {
            w.write_file_atomic(path, rendered.as_bytes())?;
        }
        _ => print!("{rendered}"),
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
    let runtime = composition::build_writable_runtime(global)?;
    let out = runtime
        .services()
        .document_commands()
        .save_document_copy(&id, title.as_deref(), &ApprovalActor::CliUser, now)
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
