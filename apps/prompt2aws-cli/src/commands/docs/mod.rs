//! `docs` (`workspace`) CLI subcommands: Git <-> SQLite bridge, version history, pages, handoff, and open (`CLI-2`).

mod handoff;
mod history;
mod mutations;
mod pages;
mod show;

pub(crate) use handoff::{
    build_handoff_cli_argv, build_proposal_handoff_json, inspect_runtime_descriptor,
};
pub use handoff::{run_open, OpenArgs};
pub(crate) use history::{
    run_audit, run_diff, run_history, run_redo, run_restore, run_undo, run_versions,
};
pub(crate) use mutations::run_delete;
pub(crate) use mutations::run_push;
pub(crate) use pages::{run_pages, PagesCommands};
pub(crate) use show::{
    run_docs_list_paged, run_docs_reset_sample, run_docs_show, DocsResetSampleArgs, DocsShowArgs,
};

use std::path::PathBuf;

use clap::Subcommand;
use p2a_application::CreateFromSampleRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::{to_canonical_json, to_canonical_yaml};

use crate::commands::config::SampleKeyArg;
use crate::commands::output::check_read_existing_db_ready;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{
    build_output_writer, build_read_only_runtime, build_writable_runtime,
    CliWorkspaceReadAccess as _,
};

#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub enum DocPullFormat {
    #[default]
    Yaml,
    Json,
}

#[derive(Debug, Subcommand)]
pub enum DocsCommands {
    List {
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long, default_value_t = 0)]
        cursor: usize,
        #[arg(long)]
        json: bool,
    },
    Show(DocsShowArgs),
    Create {
        #[arg(long, value_enum)]
        sample: SampleKeyArg,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(name = "reset-sample")]
    ResetSample(DocsResetSampleArgs),
    Pull {
        id: String,
        #[arg(long, value_enum, default_value_t = DocPullFormat::Yaml)]
        format: DocPullFormat,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
    Push {
        file: PathBuf,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    Duplicate {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Delete {
        id: String,
        #[arg(long)]
        expected_revision: u64,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    Versions {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Diff {
        id: String,
        version_id: String,
        #[arg(long)]
        json: bool,
    },
    Restore {
        id: String,
        version_id: String,
        #[arg(long)]
        expected_revision: u64,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    History {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Undo {
        id: String,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    Redo {
        id: String,
        #[arg(long)]
        expected_revision: Option<u64>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    Audit {
        #[arg(long)]
        doc: Option<String>,
        #[arg(long)]
        actor: Option<String>,
        #[arg(long)]
        action: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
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
    let runtime = build_writable_runtime(global)?;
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
        let pretty = serde_json::to_string_pretty(
            &serde_json::json!({"summary": out.summary, "version": out.version}),
        )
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
    let ro = build_read_only_runtime(global)?;
    let output_writer = out
        .as_deref()
        .map(|_| build_output_writer(global))
        .transpose()?;
    let approved_out = match (output_writer.as_ref(), out.as_deref()) {
        (Some(w), Some(path)) => Some(w.prepare_output_file(path, yes, false, "pull document")?),
        _ => None,
    };
    if !check_read_existing_db_ready(&ro)? {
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
    let runtime = build_writable_runtime(global)?;
    let out = runtime
        .services()
        .document_commands()
        .save_document_copy(&id, title.as_deref(), &ApprovalActor::CliUser, now)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(
            &serde_json::json!({"summary": out.summary, "version": out.version}),
        )
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!("Duplicated '{}' -> '{}' (rev 0).", id, out.summary.id);
    }
    Ok(())
}
