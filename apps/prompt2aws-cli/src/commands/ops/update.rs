//! `prompt2aws update` — check for official GitHub Releases updates, apply SHA-256 verified
//! binary updates, or roll back from `*.prev` backups (`v0.2.0`).
//!
//! Strictly delegates I/O through `AppServices::workspace_policy().release_update()` (`Gate 2` clean).

use clap::Args;
use p2a_ports::{
    ApprovalActor, NeverCancelled, ReleaseApplyRequest, ReleaseCheckRequest, OFFICIAL_RELEASE_REPO,
};

use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Check latest release metadata from GitHub without downloading or modifying binaries.
    #[arg(long)]
    pub check: bool,
    /// Confirm downloading, SHA-256 verification, and atomic binary replacement.
    #[arg(long)]
    pub yes: bool,
    /// Target release tag (e.g. `v0.1.0`); defaults to the latest release.
    #[arg(long)]
    pub version: Option<String>,
    /// Reinstall even if the current version is already up to date.
    #[arg(long)]
    pub force: bool,
    /// Restore previously swapped binaries from `*.prev` backups (requires `--yes`).
    #[arg(long)]
    pub rollback: bool,
    /// Explicitly override the official release repository (`owner/repo`, prints a security warning).
    #[arg(long = "repo")]
    pub release_repo: Option<String>,
    /// Emit machine-readable JSON output to stdout.
    #[arg(long)]
    pub json: bool,
}

pub fn run_update(
    args: UpdateArgs,
    global: &GlobalCliArgs,
    _tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.check && args.rollback {
        return Err(CliFailure::usage(
            "--check and --rollback cannot be combined",
        ));
    }
    if args.rollback && !args.yes {
        return Err(CliFailure::approval_required(
            "rollback swaps installed binaries and requires explicit --yes",
        )
        .with_hint(format!(
            "Re-run: prompt2aws update --rollback --yes{}",
            if args.json { " --json" } else { "" }
        )));
    }
    if let Some(ref repo) = args.release_repo {
        eprintln!(
            "[WARN] Overriding official release repository '{OFFICIAL_RELEASE_REPO}' with '{repo}' (explicit CLI request)."
        );
    }
    let allow_repo_override = args.release_repo.is_some();

    if args.check {
        let ro = composition_builders::build_read_only_runtime(global)?;
        return run_check(ro.read_services(), args, allow_repo_override);
    }

    let runtime = composition_builders::build_writable_runtime(global)?;
    let services = runtime.services();
    let policy_facade = services.workspace_policy();
    let Some(release_svc) = policy_facade.release_update() else {
        return Err(CliFailure::runtime(
            "release update service is not configured",
        ));
    };

    if !args.rollback && !args.yes {
        let check_req = ReleaseCheckRequest {
            force: true,
            repo_override: args.release_repo.clone(),
        };
        let checked = release_svc
            .check_latest(&check_req, allow_repo_override, &NeverCancelled)
            .map_err(|err| CliFailure::from_application_error(&err))?;
        let latest = checked.latest_version.as_deref().unwrap_or("unknown");
        return Err(CliFailure::approval_required(format!(
            "update to '{latest}' swaps installed binaries and requires explicit --yes (current: {})",
            checked.current_version
        ))
        .with_hint(format!(
            "Re-run: prompt2aws update --yes{}",
            if args.json { " --json" } else { "" }
        )));
    }

    if args.rollback {
        let res = release_svc
            .rollback_update(&ApprovalActor::CliUser)
            .map_err(|err| CliFailure::from_application_error(&err))?;
        if args.json {
            let pretty = serde_json::to_string_pretty(&res).map_err(|e| {
                CliFailure::runtime(format!("failed serializing rollback JSON: {e}"))
            })?;
            println!("{pretty}");
        } else {
            println!(
                "Rolled back {} binary(ies) in {}: {}",
                res.restored_binaries.len(),
                res.install_dir,
                res.restored_binaries.join(", ")
            );
            println!("Restart any running prompt2aws-server / prompt2aws-mcp processes to use the restored binaries.");
        }
        return Ok(());
    }

    // Apply update (`--yes` confirmed).
    let apply_req = ReleaseApplyRequest {
        target_version: args.version.clone(),
        force: args.force,
        repo_override: args.release_repo.clone(),
    };
    let res = release_svc
        .apply_update(
            &ApprovalActor::CliUser,
            &apply_req,
            allow_repo_override,
            &NeverCancelled,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let payload = serde_json::json!({
            "api_version": "v1",
            "status": "updated",
            "result": res,
        });
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|e| CliFailure::runtime(format!("failed serializing update JSON: {e}")))?;
        println!("{pretty}");
    } else {
        println!(
            "Updated prompt2aws: {} -> {} (target: {})",
            res.previous_version, res.installed_version, res.target
        );
        println!("  install_dir: {}", res.install_dir);
        println!("  sha256     : {}", res.sha256);
        println!("  binaries   : {}", res.updated_binaries.join(", "));
        println!("  rollback   : available via `prompt2aws update --rollback --yes`");
        println!("Restart any running prompt2aws-server / prompt2aws-mcp processes to apply the new version.");
    }
    Ok(())
}

fn run_check(
    read_services: crate::composition_read_services::CliReadServices<'_>,
    args: UpdateArgs,
    allow_repo_override: bool,
) -> Result<(), CliFailure> {
    let req = ReleaseCheckRequest {
        force: true,
        repo_override: args.release_repo.clone(),
    };
    let res = read_services
        .check_release_update(&req, allow_repo_override, &NeverCancelled)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if args.json {
        let pretty = serde_json::to_string_pretty(&res).map_err(|e| {
            CliFailure::runtime(format!("failed serializing update check JSON: {e}"))
        })?;
        println!("{pretty}");
    } else {
        println!("Current version : {}", res.current_version);
        println!(
            "Latest version  : {}",
            res.latest_version.as_deref().unwrap_or("unknown")
        );
        println!("Status          : {}", res.status_message);
        println!("Target          : {}", res.target);
        println!(
            "Self-update     : {}",
            if res.can_self_update {
                "available"
            } else {
                "unavailable (use install.ps1 / install.sh)"
            }
        );
        if let Some(ref dir) = res.install_dir {
            println!("Install dir     : {dir}");
        }
        if res.rollback_available {
            println!("Rollback backup : available (`prompt2aws update --rollback --yes`)");
        }
        if let Some(ref url) = res.release_url {
            println!("Release URL     : {url}");
        }
        if res.update_available {
            println!("Run `prompt2aws update --yes` to download, verify SHA-256, and update.");
        }
    }
    Ok(())
}
