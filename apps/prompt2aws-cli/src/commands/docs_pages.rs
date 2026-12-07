//! `docs pages` (`list`, `add`, `rename`, `delete`) CLI subcommands (`CLI-2`).

use clap::Subcommand;
use p2a_application::WorkspaceDocumentService;
use p2a_ports::{ApprovalAction, ApprovalActor};
use p2a_schema::fingerprint_topology;

use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntimeOptions};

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

fn generate_nonce() -> Result<String, CliFailure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| CliFailure::runtime(format!("OS CSPRNG failed: {err}")))?;
    Ok(hex::encode(bytes))
}

pub fn run_pages(cmd: PagesCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match cmd {
        PagesCommands::List { id, json } => {
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            if matches!(ro.db_state(), CliDbState::NotInitialized) {
                return Err(CliFailure::runtime(format!(
                    "document '{id}' not found (workspace database not initialized)"
                )));
            }
            let doc = ro
                .services
                .workspace()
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
                        "{} | name='{}' | containers={} nodes={} edges={}",
                        p.id,
                        p.name,
                        p.topology.containers.len(),
                        p.topology.nodes.len(),
                        p.topology.edges.len()
                    );
                }
            }
            Ok(())
        }
        PagesCommands::Add {
            id,
            name,
            expected_revision,
            json,
        } => {
            let now = unix_now_secs();
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
            let res = runtime
                .services
                .workspace()
                .add_page(
                    &id,
                    expected_revision,
                    &name,
                    None,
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
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
            let res = runtime
                .services
                .workspace()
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
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            if matches!(ro.db_state(), CliDbState::NotInitialized) {
                return Err(CliFailure::runtime(format!("document '{id}' not found")));
            }
            let current = ro
                .services
                .workspace()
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
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
            let token = if element_count > 0 {
                let fp = fingerprint_topology(&current)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                let nonce = generate_nonce()?;
                let pid = format!("delete_page:{page_id}");
                Some(
                    WorkspaceDocumentService::issue_signed_action_token(
                        &pid,
                        ApprovalAction::DeleteContainerWithChildren,
                        ApprovalActor::CliUser,
                        &id,
                        expected_revision,
                        &fp,
                        now,
                        300,
                        nonce,
                        runtime.services.approval_verifier.as_ref(),
                    )
                    .map_err(|err| CliFailure::from_application_error(&err))?,
                )
            } else {
                None
            };
            let res = runtime
                .services
                .workspace()
                .delete_page(
                    &id,
                    expected_revision,
                    &page_id,
                    &ApprovalActor::CliUser,
                    token.as_ref(),
                    runtime.services.approval_verifier.as_ref(),
                    now,
                )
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
