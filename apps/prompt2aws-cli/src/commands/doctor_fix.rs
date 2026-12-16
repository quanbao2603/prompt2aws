//! Opt-in workspace repair actions for `prompt2aws doctor --fix` (`P2-2`).
//!
//! Strictly requires explicit `--yes` or interactive TTY confirmation; delegates all FS
//! creation/deletion through `CliOutputWriter` and `composition_profiles` (Gate 4A compliant).

use p2a_application::{
    LoopbackRuntimeDescriptor, MAX_RUNTIME_DESCRIPTOR_BYTES, RUNTIME_DESCRIPTOR_REL_PATH,
};

use crate::commands::output_prompt::confirm_or_require_yes;
use crate::commands::CliFailure;
use crate::composition::{resolve_default_icon_cache_dir, CliOutputWriter, CliReadAccess};
use crate::composition_profiles::ensure_dir_no_symlink;

#[derive(Debug, Default)]
pub struct DoctorFixReport {
    pub repairs: Vec<String>,
    pub skipped: Vec<String>,
}

pub fn run_doctor_fix(
    ro: &dyn CliReadAccess,
    writer: &CliOutputWriter,
    yes: bool,
    offline_ready: bool,
) -> Result<DoctorFixReport, CliFailure> {
    confirm_or_require_yes(
        yes,
        "Apply opt-in workspace repairs (clean stale server-runtime.json / prepare workspace & icon cache directories)?",
    )?;

    let mut report = DoctorFixReport::default();

    // 1. Ensure `.prompt2aws` workspace runtime directory exists cleanly (non-symlink).
    let ws_meta_dir = ro.workspace_dir().join(".prompt2aws");
    if !ws_meta_dir.exists() {
        let _ = ensure_dir_no_symlink(&ws_meta_dir, "workspace .prompt2aws directory")?;
        report.repairs.push(format!(
            "created workspace metadata directory '{}'",
            ws_meta_dir.display()
        ));
    }

    // 2. Inspect `.prompt2aws/server-runtime.json` and remove if malformed or stale PID.
    match ro.read_workspace_rel_bounded(
        RUNTIME_DESCRIPTOR_REL_PATH,
        MAX_RUNTIME_DESCRIPTOR_BYTES,
        "runtime descriptor",
    ) {
        Ok(Some(raw)) => {
            let stale_reason = match LoopbackRuntimeDescriptor::parse_json(&raw) {
                Ok(desc) if desc.pid == 0 => Some("pid=0 invalid descriptor"),
                Ok(_) => None,
                Err(_) => Some("malformed descriptor JSON"),
            };
            if let Some(reason) = stale_reason {
                if writer.remove_workspace_cli_config(RUNTIME_DESCRIPTOR_REL_PATH)? {
                    report.repairs.push(format!(
                        "removed stale '{RUNTIME_DESCRIPTOR_REL_PATH}' ({reason})"
                    ));
                }
            } else {
                report.skipped.push(format!(
                    "retained valid '{RUNTIME_DESCRIPTOR_REL_PATH}' (use `prompt2aws open` or remove manually if server exited)"
                ));
            }
        }
        Ok(None) => {}
        Err(_) => {
            if writer.remove_workspace_cli_config(RUNTIME_DESCRIPTOR_REL_PATH)? {
                report.repairs.push(format!(
                    "removed unreadable '{RUNTIME_DESCRIPTOR_REL_PATH}'"
                ));
            }
        }
    }

    // 3. Prepare local icon cache directory if offline SVG assets are not yet synced.
    if !offline_ready {
        match resolve_default_icon_cache_dir() {
            Ok(cache_dir) => {
                if !cache_dir.exists() {
                    let _ = ensure_dir_no_symlink(&cache_dir, "local icon cache directory")?;
                    report.repairs.push(format!(
                        "initialized icon cache directory '{}'; run `prompt2aws icons update` or `prompt2aws icons import <ZIP>` to populate SVGs",
                        cache_dir.display()
                    ));
                } else {
                    report.skipped.push(format!(
                        "icon cache directory '{}' exists without verified catalog; run `prompt2aws icons update` or `prompt2aws icons import <ZIP>`",
                        cache_dir.display()
                    ));
                }
            }
            Err(err) => report
                .skipped
                .push(format!("icon cache unavailable: {err}")),
        }
    }

    Ok(report)
}
