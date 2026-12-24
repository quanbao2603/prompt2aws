//! Approval-gated `docs push` and `docs delete` CLI handlers (`CLI-2`).

use std::path::PathBuf;

use p2a_ports::ApprovalActor;
use p2a_schema::{canonicalize_document, to_canonical_yaml};

use crate::commands::input::load_document_from_path;
use crate::commands::output::check_read_existing_db_ready as check_db_ready;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{
    build_read_only_runtime, build_writable_runtime, CliWorkspaceReadAccess as _,
};
use crate::output_prompt::confirm_or_require_yes;

pub(crate) fn run_delete(
    id: String,
    expected_revision: u64,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = build_read_only_runtime(global)?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let doc = ro
        .workspace_read_services()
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
    let runtime = build_writable_runtime(global)?;
    let challenge = runtime
        .services()
        .document_commands()
        .request_delete_document_approval(&id, expected_revision, ApprovalActor::CliUser, now)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let deleted = runtime
        .services()
        .document_commands()
        .delete_document_approved(
            expected_revision,
            &id,
            &ApprovalActor::CliUser,
            Some(&challenge.approval_token),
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

pub(crate) fn run_push(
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
        if override_id != doc.meta.id && !global.suppress_stderr_text() {
            eprintln!(
                "INFO: overriding document ID '{}' -> '{override_id}'",
                doc.meta.id
            );
        }
        doc.meta.id = override_id;
    }

    let ro = build_read_only_runtime(global)?;
    let existing = if check_db_ready(&ro)? {
        ro.workspace_read_services()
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
    let runtime = build_writable_runtime(global)?;
    let sum_text = summary.unwrap_or_default();
    let (doc_summary, version, validation) = runtime
        .services()
        .document_commands()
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
