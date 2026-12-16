//! `docs show`, `docs reset-sample`, `docs list` (paged), and `docs audit` (filtered) helpers (`C-P1-3`).

use clap::{Args, ValueEnum};
use p2a_application::{SampleDocumentService, SaveDocumentWithApprovalRequest};
use p2a_ports::ApprovalActor;
use p2a_schema::ArchitecturePage;

use crate::commands::cli_config::SampleKeyArg;
use crate::commands::docs_history::check_db_ready;
use crate::commands::format_utils::format_utc_iso;
use crate::commands::output_prompt::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliWorkspaceReadAccess};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum DocSectionArg {
    #[default]
    Summary,
    Containers,
    Nodes,
    Edges,
    Annotations,
}

#[derive(Debug, Args)]
pub struct DocsShowArgs {
    /// Document ID in the workspace SQLite database.
    pub id: String,
    /// Page ID or 0-based page index (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Section to inspect (`summary`, `containers`, `nodes`, `edges`, `annotations`).
    #[arg(long, value_enum, default_value_t = DocSectionArg::Summary)]
    pub section: DocSectionArg,
    /// Pagination item offset (default 0).
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
    /// Maximum items to return per section page (`1..=200`).
    #[arg(long, default_value_t = 50)]
    pub limit: usize,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DocsResetSampleArgs {
    /// Existing workspace document ID to reset.
    pub id: String,
    /// Built-in canonical sample template key.
    #[arg(long, value_enum)]
    pub sample: SampleKeyArg,
    /// Expected live document revision for CAS.
    #[arg(long)]
    pub expected_revision: u64,
    /// Confirm resetting document without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

fn select_page<'a>(
    pages: &'a [ArchitecturePage],
    page_spec: Option<&str>,
) -> Result<&'a ArchitecturePage, CliFailure> {
    let Some(raw) = page_spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return pages
            .first()
            .ok_or_else(|| CliFailure::runtime("document has zero pages"));
    };
    if let Some(pg) = pages.iter().find(|p| p.id == raw) {
        return Ok(pg);
    }
    if let Ok(idx) = raw.parse::<usize>() {
        if let Some(pg) = pages.get(idx) {
            return Ok(pg);
        }
    }
    Err(
        CliFailure::runtime(format!("PAGE_NOT_FOUND: page '{raw}' not found"))
            .with_error_code("PAGE_NOT_FOUND"),
    )
}

pub fn run_docs_show(args: DocsShowArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_read_only_runtime(global)?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "document '{}' not found",
            args.id
        )));
    }
    let doc = ro
        .workspace_read_services()
        .open_document(&args.id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{}' not found", args.id)))?;
    let pg = select_page(&doc.pages, args.page.as_deref())?;
    let limit = args.limit.clamp(1, 200);
    let offset = args.offset;

    let (total, items): (usize, Vec<serde_json::Value>) = match args.section {
        DocSectionArg::Summary => (1, Vec::new()),
        DocSectionArg::Containers => (
            pg.topology.containers.len(),
            pg.topology
                .containers
                .iter()
                .skip(offset)
                .take(limit)
                .map(|c| serde_json::json!(c))
                .collect(),
        ),
        DocSectionArg::Nodes => (
            pg.topology.nodes.len(),
            pg.topology
                .nodes
                .iter()
                .skip(offset)
                .take(limit)
                .map(|n| serde_json::json!(n))
                .collect(),
        ),
        DocSectionArg::Edges => (
            pg.topology.edges.len(),
            pg.topology
                .edges
                .iter()
                .skip(offset)
                .take(limit)
                .map(|e| serde_json::json!(e))
                .collect(),
        ),
        DocSectionArg::Annotations => (
            pg.topology.annotations.len(),
            pg.topology
                .annotations
                .iter()
                .skip(offset)
                .take(limit)
                .map(|a| serde_json::json!(a))
                .collect(),
        ),
    };
    let next_offset = (offset + items.len() < total).then_some(offset + items.len());

    if args.json {
        let payload = serde_json::json!({
            "document_id": doc.meta.id,
            "title": doc.meta.title,
            "document_revision": doc.document_revision,
            "page_count": doc.pages.len(),
            "page": {
                "id": pg.id,
                "name": pg.name,
                "direction": pg.direction,
                "containers": pg.topology.containers.len(),
                "nodes": pg.topology.nodes.len(),
                "edges": pg.topology.edges.len(),
                "annotations": pg.topology.annotations.len(),
            },
            "section": format!("{:?}", args.section).to_ascii_lowercase(),
            "total": total,
            "offset": offset,
            "limit": limit,
            "next_offset": next_offset,
            "items": items,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Document '{}' (rev={}, title='{}', pages={})",
            doc.meta.id,
            doc.document_revision,
            doc.meta.title,
            doc.pages.len()
        );
        println!(
            "Page '{}' ({}): containers={} nodes={} edges={} annotations={}",
            pg.id,
            pg.name,
            pg.topology.containers.len(),
            pg.topology.nodes.len(),
            pg.topology.edges.len(),
            pg.topology.annotations.len()
        );
        for item in &items {
            println!("  {item}");
        }
    }
    Ok(())
}

pub fn run_docs_reset_sample(
    args: DocsResetSampleArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_read_only_runtime(global)?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "document '{}' not found",
            args.id
        )));
    }
    let existing = ro
        .workspace_read_services()
        .open_document(&args.id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{}' not found", args.id)))?;
    if existing.document_revision != args.expected_revision {
        return Err(CliFailure::conflict(format!(
            "expected revision {}, found {}",
            args.expected_revision, existing.document_revision
        )));
    }
    confirm_or_require_yes(
        args.yes,
        &format!(
            "Reset document '{}' (rev {}) to sample '{}'?",
            args.id,
            args.expected_revision,
            args.sample.as_str()
        ),
    )?;
    let (_, mut fresh) = SampleDocumentService::parse_sample(args.sample.as_str())
        .map_err(|err| CliFailure::from_application_error(&err))?;
    fresh.meta.id = args.id.clone();
    fresh.document_revision = args.expected_revision.saturating_add(1);

    let now = unix_now_secs();
    let runtime = composition::build_writable_runtime(global)?;
    let (summary, version) = runtime
        .services()
        .document_commands()
        .save_document_with_approval(SaveDocumentWithApprovalRequest {
            expected_revision: Some(args.expected_revision),
            doc: &fresh,
            actor: &ApprovalActor::CliUser,
            summary: &format!("Reset document to sample ({})", args.sample.as_str()),
            approve_destructive: true,
            approval_token: None,
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let payload = serde_json::json!({
            "reset": true,
            "sample": args.sample.as_str(),
            "summary": summary,
            "version": version,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Reset '{}' to sample '{}' (rev {}, version {}).",
            summary.id,
            args.sample.as_str(),
            summary.document_revision,
            version.version_id
        );
    }
    Ok(())
}

pub fn run_docs_list_paged(
    limit: Option<usize>,
    cursor: usize,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_read_only_runtime(global)?;
    let all_docs = if check_db_ready(&ro)? {
        ro.workspace_read_services()
            .list_documents()
            .map_err(|err| CliFailure::from_application_error(&err))?
    } else {
        Vec::new()
    };
    let total = all_docs.len();
    let slice: Vec<_> = match limit {
        Some(lim) => all_docs.into_iter().skip(cursor).take(lim.max(1)).collect(),
        None => all_docs.into_iter().skip(cursor).collect(),
    };
    let next_cursor = (cursor + slice.len() < total).then_some(cursor + slice.len());
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "documents": slice,
            "count": slice.len(),
            "total": total,
            "next_cursor": next_cursor,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if slice.is_empty() {
        println!("No documents in workspace.");
    } else {
        for d in &slice {
            println!(
                "{} | rev={} | title='{}'",
                d.id, d.document_revision, d.title
            );
        }
        if let Some(next) = next_cursor {
            println!("next_cursor: {next}");
        }
    }
    Ok(())
}

pub fn print_filtered_audit_events(
    ro: &dyn CliWorkspaceReadAccess,
    doc: Option<String>,
    actor: Option<String>,
    action: Option<String>,
    limit: usize,
    json: bool,
) -> Result<(), CliFailure> {
    let events = if check_db_ready(ro)? {
        ro.workspace_read_services()
            .list_audit_events(doc.as_deref(), 500)
            .map_err(|err| CliFailure::from_application_error(&err))?
    } else {
        Vec::new()
    };
    let filtered: Vec<_> = events
        .into_iter()
        .filter(|e| actor.as_deref().is_none_or(|a| e.actor.contains(a.trim())))
        .filter(|e| action.as_deref().is_none_or(|act| e.action == act.trim()))
        .take(limit.clamp(1, 500))
        .collect();
    let clean: Vec<_> = filtered
        .iter()
        .map(|e| {
            serde_json::json!({
                "event_id": e.event_id,
                "document_id": e.document_id,
                "actor": e.actor,
                "action": e.action,
                "status": e.status,
                "details_redacted": e.details_redacted,
                "created_at_epoch_secs": e.created_at_epoch_secs,
            })
        })
        .collect();
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "events": clean,
            "count": clean.len(),
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if clean.is_empty() {
        println!("No audit events found.");
    } else {
        for e in &filtered {
            println!(
                "{} | {} | {} | doc={} | {}",
                format_utc_iso(e.created_at_epoch_secs),
                e.actor,
                e.action,
                e.document_id.as_deref().unwrap_or("-"),
                e.status
            );
        }
    }
    Ok(())
}
