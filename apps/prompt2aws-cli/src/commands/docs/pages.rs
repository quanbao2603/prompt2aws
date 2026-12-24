//! `docs pages` (`list`, `add`, `rename`, `delete`) CLI subcommands (`CLI-2`).

use clap::{Subcommand, ValueEnum};
use p2a_application::DeletePageWithApprovalRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::FlowDirection;

use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliDbState, CliWorkspaceReadAccess as _};
use crate::output_prompt::confirm_or_require_yes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FlowDirectionArg {
    Right,
    Down,
    Left,
    Up,
}

impl FlowDirectionArg {
    pub const fn into_flow(self) -> FlowDirection {
        match self {
            Self::Right => FlowDirection::Lr,
            Self::Down => FlowDirection::Tb,
            Self::Left => FlowDirection::Rl,
            Self::Up => FlowDirection::Bt,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum PagesCommands {
    /// List pages of a persisted document (read-existing).
    List {
        /// Document ID.
        id: String,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Add a new empty page to a persisted document (CAS expected revision).
    Add {
        /// Document ID.
        id: String,
        /// New page name.
        #[arg(long)]
        name: String,
        /// Layout flow direction (`right`, `down`, `left`, `up`).
        #[arg(long, value_enum)]
        direction: Option<FlowDirectionArg>,
        /// Expected live document revision.
        #[arg(long)]
        expected_revision: u64,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Rename an existing page (CAS expected revision).
    Rename {
        /// Document ID.
        id: String,
        /// Target page ID.
        page_id: String,
        /// New page name.
        #[arg(long)]
        name: String,
        /// Expected live document revision.
        #[arg(long)]
        expected_revision: u64,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Delete a page (non-empty pages require confirmation; sole remaining page is rejected).
    Delete {
        /// Document ID.
        id: String,
        /// Target page ID.
        page_id: String,
        /// Expected live document revision.
        #[arg(long)]
        expected_revision: u64,
        /// Confirm deleting a non-empty page without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

pub fn run_pages(cmd: PagesCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match cmd {
        PagesCommands::List { id, json } => {
            let ro = composition_builders::build_read_only_runtime(global)?;
            if matches!(ro.db_state(), CliDbState::NotInitialized) {
                return Err(CliFailure::runtime(format!(
                    "document '{id}' not found (workspace database not initialized)"
                )));
            }
            let doc = ro
                .workspace_read_services()
                .open_document(&id)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
            let pages: Vec<_> = doc
                .pages
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "id": p.id,
                        "name": p.name,
                        "direction": p.direction,
                        "containers": p.topology.containers.len(),
                        "nodes": p.topology.nodes.len(),
                        "edges": p.topology.edges.len(),
                        "annotations": p.topology.annotations.len(),
                    })
                })
                .collect();
            if json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "document_id": doc.meta.id,
                    "document_revision": doc.document_revision,
                    "pages": pages,
                }))
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
                println!("{pretty}");
            } else {
                for p in &doc.pages {
                    println!(
                        "{} | name='{}' | containers={} nodes={} edges={} annotations={}",
                        p.id,
                        p.name,
                        p.topology.containers.len(),
                        p.topology.nodes.len(),
                        p.topology.edges.len(),
                        p.topology.annotations.len()
                    );
                }
            }
            Ok(())
        }
        PagesCommands::Add {
            id,
            name,
            direction,
            expected_revision,
            json,
        } => {
            let now = unix_now_secs();
            let runtime = composition_builders::build_writable_runtime(global)?;
            let res = runtime
                .services()
                .page_commands()
                .add_page(
                    &id,
                    expected_revision,
                    &name,
                    direction.map(FlowDirectionArg::into_flow),
                    &ApprovalActor::CliUser,
                    now,
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            emit_page_mutation_result("added", &res, json)
        }
        PagesCommands::Rename {
            id,
            page_id,
            name,
            expected_revision,
            json,
        } => {
            let now = unix_now_secs();
            let runtime = composition_builders::build_writable_runtime(global)?;
            let res = runtime
                .services()
                .page_commands()
                .rename_page(
                    &id,
                    expected_revision,
                    &page_id,
                    &name,
                    &ApprovalActor::CliUser,
                    now,
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            emit_page_mutation_result("renamed", &res, json)
        }
        PagesCommands::Delete {
            id,
            page_id,
            expected_revision,
            yes,
            json,
        } => {
            let ro = composition_builders::build_read_only_runtime(global)?;
            if matches!(ro.db_state(), CliDbState::NotInitialized) {
                return Err(CliFailure::runtime(format!("document '{id}' not found")));
            }
            let current = ro
                .workspace_read_services()
                .open_document(&id)
                .map_err(|err| CliFailure::from_application_error(&err))?
                .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
            if current.document_revision != expected_revision {
                return Err(CliFailure::conflict(format!(
                    "expected revision {expected_revision}, found {}",
                    current.document_revision
                )));
            }
            let target_page = current
                .pages
                .iter()
                .find(|p| p.id == page_id)
                .ok_or_else(|| CliFailure::runtime(format!("page '{page_id}' not found")))?;
            if current.pages.len() <= 1 {
                return Err(CliFailure::runtime(
                    "cannot delete the sole remaining page of a document",
                ));
            }
            let element_count = target_page.topology.containers.len()
                + target_page.topology.nodes.len()
                + target_page.topology.edges.len();
            if element_count > 0 {
                confirm_or_require_yes(
                    yes,
                    &format!("Delete non-empty page '{page_id}' ({element_count} element(s))?"),
                )?;
            }

            let now = unix_now_secs();
            let runtime = composition_builders::build_writable_runtime(global)?;
            let res = runtime
                .services()
                .page_commands()
                .delete_page_with_approval(DeletePageWithApprovalRequest {
                    document_id: &id,
                    expected_revision,
                    page_id: &page_id,
                    actor: &ApprovalActor::CliUser,
                    approve_non_empty: element_count > 0,
                    approval_token: None,
                    now_epoch_secs: now,
                })
                .map_err(|err| CliFailure::from_application_error(&err))?;
            emit_page_mutation_result("deleted", &res, json)
        }
    }
}

fn emit_page_mutation_result(
    action: &str,
    res: &p2a_application::workspace_service::PageMutationResult,
    json: bool,
) -> Result<(), CliFailure> {
    if json {
        let payload = serde_json::json!({
            "action": action,
            "document_id": res.summary.id,
            "document_revision": res.summary.document_revision,
            "page_id": res.page_id,
            "version_id": res.version.version_id,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Page '{}' {action} in '{}' (rev {}, version {}).",
            res.page_id, res.summary.id, res.summary.document_revision, res.version.version_id
        );
    }
    Ok(())
}
