//! `doctor` pure read-only environment & workspace diagnostics (`CLI-6`).
//!
//! Strictly `ReadExisting`: zero workspace/DB writes, zero network calls, and zero subprocesses
//! (`terraform`/`tofu` on `PATH` are inspected via `is_file()` only and reported `found-not-executed`).

use std::fs;
use std::path::Path;

use clap::Args;
use p2a_application::ByokStatus;

use crate::commands::input::is_reparse_or_symlink;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntimeOptions};

pub const DOCTOR_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Emit schema-versioned JSON diagnostic report to stdout.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckStatus {
    Pass,
    Warn,
    Block,
}

impl CheckStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Warn => "warn",
            Self::Block => "block",
        }
    }
}

fn find_executable_on_path(names: &[&str]) -> Option<String> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate.display().to_string());
            }
        }
    }
    None
}

fn inspect_workspace_dir(ws: &Path) -> (CheckStatus, serde_json::Value) {
    match fs::symlink_metadata(ws) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) {
                (
                    CheckStatus::Block,
                    serde_json::json!({
                        "status": "block",
                        "reason": "workspace path is a symlink or NTFS reparse point",
                        "exists": true,
                        "is_dir": meta.is_dir(),
                    }),
                )
            } else if !meta.is_dir() {
                (
                    CheckStatus::Block,
                    serde_json::json!({
                        "status": "block",
                        "reason": "workspace path exists but is not a directory",
                        "exists": true,
                        "is_dir": false,
                    }),
                )
            } else {
                (
                    CheckStatus::Pass,
                    serde_json::json!({
                        "status": "pass",
                        "exists": true,
                        "is_dir": true,
                    }),
                )
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            CheckStatus::Warn,
            serde_json::json!({
                "status": "warn",
                "reason": "workspace directory not yet created (read-existing check left disk untouched)",
                "exists": false,
            }),
        ),
        Err(err) => (
            CheckStatus::Block,
            serde_json::json!({
                "status": "block",
                "reason": format!("workspace directory unreadable: {err}"),
                "exists": false,
            }),
        ),
    }
}

fn inspect_byok_summary(status: &ByokStatus) -> serde_json::Value {
    let p = &status.providers;
    serde_json::json!({
        "openai": p.openai,
        "openai_compatible": p.openai_compatible,
        "anthropic_compatible": p.anthropic_compatible,
        "gemini": p.gemini,
        "bedrock": p.bedrock,
        "ollama": p.ollama,
        "any_configured": p.openai
            || p.openai_compatible
            || p.anthropic_compatible
            || p.gemini
            || p.bedrock
            || p.ollama,
    })
}

pub fn run_doctor(args: DoctorArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;

    let (ws_status, ws_json) = inspect_workspace_dir(ro.workspace_dir());

    let (db_status, db_label, db_version, doc_count, model_profile_count) = match ro.db_state() {
        CliDbState::Ready { version } => {
            let docs = ro
                .services
                .workspace()
                .list_documents()
                .map_err(|err| CliFailure::runtime(format!("DB inspection failed: {err}")))?;
            let profiles = ro.services.models.list_profiles().map_err(|err| {
                CliFailure::runtime(format!("Model profile inspection failed: {err}"))
            })?;
            (
                CheckStatus::Pass,
                "ready",
                Some(*version),
                Some(docs.len()),
                Some(profiles.len()),
            )
        }
        CliDbState::NotInitialized => (CheckStatus::Warn, "not_initialized", None, None, None),
        CliDbState::InMemory => (CheckStatus::Pass, "in_memory", None, None, None),
        CliDbState::MigrationRequired { current, .. } => (
            CheckStatus::Block,
            "migration_required",
            Some(*current),
            None,
            None,
        ),
        CliDbState::FutureMigration { current, .. } => (
            CheckStatus::Block,
            "future_migration",
            Some(*current),
            None,
            None,
        ),
    };

    let snap = ro.services.catalog.snapshot();
    let offline_ready = snap.asset_mode().supports_offline_rendering();
    let catalog_status = if offline_ready {
        CheckStatus::Pass
    } else {
        CheckStatus::Warn
    };

    let byok = ro.services.models.byok_status();
    let aws_profiles = ro.services.aws_profiles.list_available_profiles();
    let aws_status = match aws_profiles.redacted_status.as_str() {
        "permission_denied" | "is_directory" | "invalid_profile" => CheckStatus::Warn,
        _ => CheckStatus::Pass,
    };

    #[cfg(windows)]
    let (tf_names, tofu_names): (&[&str], &[&str]) = (
        &["terraform.exe", "terraform.cmd", "terraform"],
        &["tofu.exe", "tofu.cmd", "tofu"],
    );
    #[cfg(not(windows))]
    let (tf_names, tofu_names): (&[&str], &[&str]) = (&["terraform"], &["tofu"]);

    let tf_found = find_executable_on_path(tf_names);
    let tofu_found = find_executable_on_path(tofu_names);

    let tf_state = if tf_found.is_some() {
        "found-not-executed"
    } else {
        "not-found"
    };
    let tofu_state = if tofu_found.is_some() {
        "found-not-executed"
    } else {
        "not-found"
    };

    let overall = if ws_status == CheckStatus::Block || db_status == CheckStatus::Block {
        CheckStatus::Block
    } else if ws_status == CheckStatus::Warn
        || db_status == CheckStatus::Warn
        || catalog_status == CheckStatus::Warn
        || aws_status == CheckStatus::Warn
        || (tf_found.is_none() && tofu_found.is_none())
    {
        CheckStatus::Warn
    } else {
        CheckStatus::Pass
    };

    let report = serde_json::json!({
        "schema_version": DOCTOR_SCHEMA_VERSION,
        "overall_status": overall.as_str(),
        "read_only": true,
        "subprocesses_executed": 0,
        "network_requests": 0,
        "checks": {
            "workspace": {
                "status": ws_status.as_str(),
                "path": ro.workspace_dir(),
                "details": ws_json,
            },
            "database": {
                "status": db_status.as_str(),
                "state": db_label,
                "schema_version": db_version,
                "path": ro.db_path(),
                "document_count": doc_count,
                "model_profile_count": model_profile_count,
            },
            "catalog": {
                "status": catalog_status.as_str(),
                "origin": ro.catalog_origin(),
                "asset_mode": snap.asset_mode().as_str(),
                "offline_rendering_ready": offline_ready,
                "content_hash": snap.catalog().content_hash,
                "counts": snap.catalog().counts,
                "uncovered_service_count": snap.uncovered_service_ids().len(),
            },
            "byok": inspect_byok_summary(&byok),
            "aws_profiles": {
                "status": aws_status.as_str(),
                "source": aws_profiles.source,
                "redacted_status": aws_profiles.redacted_status,
                "count": aws_profiles.names.len(),
                "names": aws_profiles.names,
            },
            "iac_tools": {
                "terraform": {
                    "status": tf_state,
                    "found": tf_found.is_some(),
                },
                "tofu": {
                    "status": tofu_state,
                    "found": tofu_found.is_some(),
                }
            }
        }
    });

    if args.json {
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(format!("failed serializing doctor JSON: {err}")))?;
        println!("{pretty}");
    } else {
        println!(
            "prompt2aws doctor (schema v{}): {}",
            DOCTOR_SCHEMA_VERSION,
            overall.as_str().to_uppercase()
        );
        println!(
            "  workspace : {} ({})",
            ws_status.as_str(),
            ro.workspace_dir().display()
        );
        println!(
            "  database  : {} ({}, docs={}, profiles={})",
            db_status.as_str(),
            db_label,
            doc_count.map_or_else(|| "-".to_string(), |n| n.to_string()),
            model_profile_count.map_or_else(|| "-".to_string(), |n| n.to_string())
        );
        println!(
            "  catalog   : {} (mode={}, offline_ready={}, services={})",
            catalog_status.as_str(),
            snap.asset_mode().as_str(),
            offline_ready,
            snap.catalog().counts.services
        );
        println!(
            "  aws       : {} (source={}, profiles={})",
            aws_profiles.redacted_status,
            aws_profiles.source,
            aws_profiles.names.len()
        );
        println!("  iac tools : terraform={}, tofu={}", tf_state, tofu_state);
    }

    if overall == CheckStatus::Block {
        return Err(CliFailure::validation(format!(
            "doctor detected blocking workspace/database issue (db_state={db_label}, workspace_status={})",
            ws_status.as_str()
        )));
    }
    Ok(())
}
