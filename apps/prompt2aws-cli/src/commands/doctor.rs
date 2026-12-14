//! `doctor` pure read-only environment & workspace diagnostics (`CLI-6`, `C2-5`).
//!
//! Strictly `ReadExisting`: zero workspace/DB writes, zero network calls, and zero subprocesses
//! (`terraform`/`tofu`/`prompt2aws-mcp`/`prompt2aws-server` are inspected via `is_file()` +
//! `symlink_metadata()` only; `subprocesses_executed: 0`).

use std::fs;
use std::path::Path;

use clap::Args;
use p2a_application::ByokStatus;

use crate::commands::doctor_fix::{run_doctor_fix, DoctorFixReport};
use crate::commands::input::is_reparse_or_symlink;
use crate::commands::policy_eval::{build_doctor_policy_json, inspect_policy_and_waivers};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliDbState, CliRuntimeOptions};

pub const DOCTOR_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Emit schema-versioned JSON diagnostic report to stdout.
    #[arg(long)]
    pub json: bool,
    /// Apply opt-in workspace repairs (clean stale server-runtime.json / create missing workspace dirs).
    #[arg(long)]
    pub fix: bool,
    /// Confirm opt-in repairs without interactive TTY prompt (`--fix` only).
    #[arg(long)]
    pub yes: bool,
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

fn is_regular_non_symlink_file(path: &Path) -> bool {
    path.is_file()
        && fs::symlink_metadata(path)
            .map(|m| m.is_file() && !is_reparse_or_symlink(&m))
            .unwrap_or(false)
}

fn find_executable_on_path(names: &[&str]) -> Option<String> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if is_regular_non_symlink_file(&candidate) {
                return Some(candidate.display().to_string());
            }
        }
    }
    None
}

fn inspect_companion_binary(names: &[&str]) -> (&'static str, Option<String>) {
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        for name in names {
            let candidate = exe_dir.join(name);
            if is_regular_non_symlink_file(&candidate) {
                return ("found-adjacent", Some(candidate.display().to_string()));
            }
        }
    }
    if let Some(path) = find_executable_on_path(names) {
        return ("found-on-path", Some(path));
    }
    ("not-found", None)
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
    let aws_profiles = ro.services.list_aws_profiles();
    let aws_status = match aws_profiles.redacted_status.as_str() {
        "permission_denied" | "is_directory" | "invalid_profile" => CheckStatus::Warn,
        _ => CheckStatus::Pass,
    };

    #[cfg(windows)]
    let (tf_names, tofu_names, mcp_names, server_names): (&[&str], &[&str], &[&str], &[&str]) = (
        &["terraform.exe", "terraform.cmd", "terraform"],
        &["tofu.exe", "tofu.cmd", "tofu"],
        &["prompt2aws-mcp.exe", "prompt2aws-mcp"],
        &["prompt2aws-server.exe", "prompt2aws-server"],
    );
    #[cfg(not(windows))]
    let (tf_names, tofu_names, mcp_names, server_names): (&[&str], &[&str], &[&str], &[&str]) = (
        &["terraform"],
        &["tofu"],
        &["prompt2aws-mcp"],
        &["prompt2aws-server"],
    );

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

    let (mcp_state, mcp_path) = inspect_companion_binary(mcp_names);
    let (server_state, server_path) = inspect_companion_binary(server_names);
    let companions_status = if mcp_path.is_some() && server_path.is_some() {
        CheckStatus::Pass
    } else {
        CheckStatus::Warn
    };
    let policy_outcome = inspect_policy_and_waivers(&ro, unix_now_secs());
    let policy_json = build_doctor_policy_json(&policy_outcome);
    let fix_report: Option<DoctorFixReport> = if args.fix {
        Some(run_doctor_fix(&ro, args.yes, offline_ready)?)
    } else {
        None
    };
    let policy_status = if policy_json["status"].as_str() == Some("warn") {
        CheckStatus::Warn
    } else {
        CheckStatus::Pass
    };

    let overall = if ws_status == CheckStatus::Block || db_status == CheckStatus::Block {
        CheckStatus::Block
    } else if ws_status == CheckStatus::Warn
        || db_status == CheckStatus::Warn
        || catalog_status == CheckStatus::Warn
        || aws_status == CheckStatus::Warn
        || companions_status == CheckStatus::Warn
        || policy_status == CheckStatus::Warn
        || (tf_found.is_none() && tofu_found.is_none())
    {
        CheckStatus::Warn
    } else {
        CheckStatus::Pass
    };

    let report = serde_json::json!({
        "schema_version": DOCTOR_SCHEMA_VERSION,
        "overall_status": overall.as_str(),
        "read_only": fix_report.is_none(),
        "subprocesses_executed": 0,
        "network_requests": 0,
        "repairs": fix_report.as_ref().map(|r| &r.repairs),
        "repairs_skipped": fix_report.as_ref().map(|r| &r.skipped),
        "checks": {
            "workspace": { "status": ws_status.as_str(), "path": ro.workspace_dir(), "details": ws_json },
            "database": {
                "status": db_status.as_str(), "state": db_label, "schema_version": db_version,
                "path": ro.db_path(), "document_count": doc_count, "model_profile_count": model_profile_count,
            },
            "catalog": {
                "status": catalog_status.as_str(), "origin": ro.catalog_origin(),
                "asset_mode": snap.asset_mode().as_str(), "offline_rendering_ready": offline_ready,
                "content_hash": snap.catalog().content_hash, "counts": snap.catalog().counts,
                "uncovered_service_count": snap.uncovered_service_ids().len(),
            },
            "byok": inspect_byok_summary(&byok),
            "aws_profiles": {
                "status": aws_status.as_str(), "source": aws_profiles.source,
                "redacted_status": aws_profiles.redacted_status,
                "count": aws_profiles.names.len(), "names": aws_profiles.names,
            },
            "iac_tools": {
                "terraform": { "status": tf_state, "found": tf_found.is_some() },
                "tofu": { "status": tofu_state, "found": tofu_found.is_some() },
            },
            "companions": {
                "status": companions_status.as_str(),
                "subprocesses_executed": 0,
                "prompt2aws_mcp": { "status": mcp_state, "found": mcp_path.is_some(), "path": mcp_path },
                "prompt2aws_server": { "status": server_state, "found": server_path.is_some(), "path": server_path },
            },
            "mcp_policy": policy_json,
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
        let mut byok_active = Vec::new();
        if byok.providers.openai {
            byok_active.push("openai");
        }
        if byok.providers.openai_compatible {
            byok_active.push("openai_compatible");
        }
        if byok.providers.anthropic_compatible {
            byok_active.push("anthropic_compatible");
        }
        if byok.providers.gemini {
            byok_active.push("gemini");
        }
        if byok.providers.bedrock {
            byok_active.push("bedrock");
        }
        if byok.providers.ollama {
            byok_active.push("ollama");
        }
        let byok_label = if byok_active.is_empty() {
            "none configured".to_string()
        } else {
            byok_active.join(", ")
        };
        println!("  byok      : {byok_label}");
        println!(
            "  aws       : {} (source={}, profiles={})",
            aws_profiles.redacted_status,
            aws_profiles.source,
            aws_profiles.names.len()
        );
        println!("  iac tools : terraform={}, tofu={}", tf_state, tofu_state);
        println!("  companions: mcp={}, server={}", mcp_state, server_state);
        let budget_label = policy_json["monthly_budget_usd"]
            .as_f64()
            .map_or_else(|| "none".to_string(), |v| format!("${v:.2}/mo"));
        println!(
            "  mcp policy: {} (configured={}, waivers={}, monthly_budget_usd={}, budget_mode={}, budget_enforced={})",
            policy_status.as_str(),
            policy_outcome.configured,
            policy_outcome.waivers_file_status,
            budget_label,
            policy_json["monthly_budget_advisory_mode"]
                .as_str()
                .unwrap_or("advisory_only"),
            policy_json["monthly_budget_enforced"]
                .as_bool()
                .unwrap_or(false),
        );
        if let Some(ref fix) = fix_report {
            for item in &fix.repairs {
                println!("  fixed     : {item}");
            }
            for item in &fix.skipped {
                println!("  fix skip  : {item}");
            }
        }
    }

    if overall == CheckStatus::Block {
        return Err(CliFailure::validation(format!(
            "doctor detected blocking workspace/database issue (db_state={db_label}, workspace_status={})",
            ws_status.as_str()
        )));
    }
    Ok(())
}
