//! `docs versions|diff|restore|history|undo|redo|audit` CLI subcommands (`CLI-2`, `F-R17-06`).

use p2a_application::ApplicationError;
use p2a_ports::ApprovalActor;
use serde_json::Value;

use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntime, CliRuntimeOptions};

pub(crate) fn check_db_ready(runtime: &CliRuntime) -> Result<bool, CliFailure> {
    match runtime.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => Ok(true),
        CliDbState::NotInitialized => Ok(false),
        CliDbState::MigrationRequired { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} requires migration to v{expected}"
        ))),
        CliDbState::FutureMigration { current, expected } => Err(CliFailure::runtime(format!(
            "database schema v{current} is newer than supported v{expected}"
        ))),
    }
}

fn sanitize_audit_details(val: &Value) -> Value {
    let Some(obj) = val.as_object() else {
        return val.clone();
    };
    let mut clean = serde_json::Map::new();
    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "token_nonce" | "nonce" | "signature" | "approval_token" | "approval_binding"
        ) {
            continue;
        }
        clean.insert(k.clone(), v.clone());
    }
    Value::Object(clean)
}

pub fn run_versions(id: String, json: bool, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let ws = ro.services.workspace();
    if ws
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .is_none()
    {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let versions = ws
        .list_versions(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "document_id": id,
            "versions": versions,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        for v in &versions {
            println!(
                "{} | rev={} | actor={} | {}",
                v.version_id, v.document_revision, v.actor, v.summary
            );
        }
    }
    Ok(())
}

pub fn run_diff(
    id: String,
    version_id: String,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let diff = ro
        .services
        .workspace()
        .diff_version_against_live(&id, &version_id, &ro.services.catalog)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&diff)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Diff '{}' <- version '{}' (live_rev={}, target_rev={}): +{} -{} ~{} nodes",
            diff.document_id,
            diff.version_id,
            diff.live_revision,
            diff.version_revision,
            diff.summary.added_nodes,
            diff.summary.removed_nodes,
            diff.summary.updated_nodes
        );
    }
    Ok(())
}

pub fn run_restore(
    id: String,
    version_id: String,
    expected_revision: u64,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let live = ro
        .services
        .workspace()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    if live.document_revision != expected_revision {
        return Err(CliFailure::conflict(format!(
            "expected revision {expected_revision}, found {}",
            live.document_revision
        )));
    }
    confirm_or_require_yes(
        yes,
        &format!("Restore document '{id}' (rev {expected_revision}) to version '{version_id}'?"),
    )?;

    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let restored = runtime
        .services
        .restore_version_with_approval(
            &id,
            &version_id,
            expected_revision,
            &ApprovalActor::CliUser,
            true,
            None,
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "restored": true,
            "document_id": restored.document.meta.id,
            "document_revision": restored.document.document_revision,
            "target_version_revision": restored.target_version_revision,
            "version": restored.version,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "Restored '{}' to version '{}' -> rev {} ({}).",
            restored.document.meta.id,
            version_id,
            restored.document.document_revision,
            restored.version.version_id
        );
    }
    Ok(())
}

pub fn run_history(id: String, json: bool, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let live = ro
        .services
        .workspace()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    let state = ro
        .services
        .get_history_state(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "document_id": id,
            "document_revision": live.document_revision,
            "current_version_id": state.current_version_id,
            "can_undo": state.can_undo,
            "can_redo": state.can_redo,
            "redo_count": state.redo_count,
            "undo_target_version_id": state.undo_target_version_id,
            "redo_target_version_id": state.redo_target_version_id,
            "versions": state.versions,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "History '{}' (rev={}): current={} can_undo={} can_redo={} redo_count={} undo_target={} redo_target={}",
            id,
            live.document_revision,
            state.current_version_id.as_deref().unwrap_or("-"),
            state.can_undo,
            state.can_redo,
            state.redo_count,
            state.undo_target_version_id.as_deref().unwrap_or("-"),
            state.redo_target_version_id.as_deref().unwrap_or("-")
        );
        for v in &state.versions {
            println!(
                "  {} | rev={} | parent={} | actor={} | {}",
                v.version_id,
                v.document_revision,
                v.parent_version_id.as_deref().unwrap_or("-"),
                v.actor,
                v.summary
            );
        }
    }
    Ok(())
}

pub fn run_undo(
    id: String,
    expected_revision: Option<u64>,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    run_history_step(true, id, expected_revision, yes, json, global)
}

pub fn run_redo(
    id: String,
    expected_revision: Option<u64>,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    run_history_step(false, id, expected_revision, yes, json, global)
}

fn run_history_step(
    is_undo: bool,
    id: String,
    expected_revision: Option<u64>,
    yes: bool,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!("document '{id}' not found")));
    }
    let live = ro
        .services
        .workspace()
        .open_document(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{id}' not found")))?;
    let target_rev = expected_revision.unwrap_or(live.document_revision);
    if live.document_revision != target_rev {
        return Err(CliFailure::conflict(format!(
            "expected revision {target_rev}, found {}",
            live.document_revision
        )));
    }

    let history = ro
        .services
        .get_history_state(&id)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let (action_name, target_ver) = if is_undo {
        let target = history
            .undo_target_version_id
            .as_deref()
            .filter(|_| history.can_undo)
            .ok_or_else(|| {
                CliFailure::validation(format!(
                    "[NO_UNDO_TARGET] document '{id}' has no parent version to undo"
                ))
            })?;
        ("undo", target)
    } else {
        let target = history
            .redo_target_version_id
            .as_deref()
            .filter(|_| history.can_redo)
            .ok_or_else(|| {
                CliFailure::validation(format!(
                    "[NO_REDO_TARGET] document '{id}' has no redo version to redo"
                ))
            })?;
        ("redo", target)
    };

    confirm_or_require_yes(
        yes,
        &format!(
            "{} document '{id}' (rev {target_rev}) to version '{target_ver}'?",
            if is_undo { "Undo" } else { "Redo" }
        ),
    )?;

    let now = unix_now_secs();
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let res = if is_undo {
        runtime
            .services
            .undo_document(&id, target_rev, &ApprovalActor::CliUser, None, now)
    } else {
        runtime
            .services
            .redo_document(&id, target_rev, &ApprovalActor::CliUser, None, now)
    }
    .map_err(|err| match &err {
        ApplicationError::Conflict {
            code: "APP_CANNOT_UNDO",
            message,
        } => CliFailure::validation(format!("[NO_UNDO_TARGET] {message}")),
        ApplicationError::Conflict {
            code: "APP_CANNOT_REDO",
            message,
        } => CliFailure::validation(format!("[NO_REDO_TARGET] {message}")),
        other => CliFailure::from_application_error(other),
    })?;

    if json {
        let pretty = serde_json::to_string_pretty(&serde_json::json!({
            "action": action_name,
            "document_id": res.document.meta.id,
            "document_revision": res.document.document_revision,
            "target_version_id": res.target_version_id,
            "target_version_revision": res.target_version_revision,
            "history": res.history,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!(
            "{} '{}' to version '{}' -> rev {} (can_undo={}, can_redo={}).",
            if is_undo { "Undid" } else { "Redid" },
            res.document.meta.id,
            res.target_version_id,
            res.document.document_revision,
            res.history.can_undo,
            res.history.can_redo
        );
    }
    Ok(())
}

pub fn run_audit(
    doc: Option<String>,
    limit: usize,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    let events = if check_db_ready(&ro)? {
        ro.services
            .workspace()
            .list_audit_events(doc.as_deref(), limit.clamp(1, 500))
            .map_err(|err| CliFailure::from_application_error(&err))?
    } else {
        Vec::new()
    };
    let clean: Vec<_> = events
        .iter()
        .map(|e| {
            serde_json::json!({
                "event_id": e.event_id,
                "document_id": e.document_id,
                "actor": e.actor,
                "action": e.action,
                "status": e.status,
                "details_redacted": sanitize_audit_details(&e.details_redacted),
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
        for e in &events {
            println!(
                "{} | {} | {} | doc={} | {}",
                e.created_at_epoch_secs,
                e.actor,
                e.action,
                e.document_id.as_deref().unwrap_or("-"),
                e.status
            );
        }
    }
    Ok(())
}
