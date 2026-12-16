//! `iac list`, `iac validate` (`--doc`, `--plugin-dir`), and `iac generate` helpers (`C-P1-3`, `C-P1-4`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use p2a_application::{ExportArchitectureRequest, IacTargetFormat};
use p2a_ports::NeverCancelled;

use super::eca_iac::load_hcl_files_bounded;
use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess, CliWorkspaceReadAccess as _};

pub(super) fn run_iac_list(json: bool, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition::build_read_only_runtime(global)?;
    let files = runtime
        .workspace_read_services()
        .list_workspace_iac_files()
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if json {
        let payload = serde_json::json!({
            "files": files,
            "count": files.len(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else if files.is_empty() {
        println!("No IaC files found in workspace.");
    } else {
        println!("  {:<48} | {:>10} | Ext", "Path", "Bytes");
        println!("  {:-<48}-+-{:-<10}-+-{:-<6}", "", "", "");
        for f in &files {
            println!(
                "  {:<48} | {:>10} | {}",
                f.rel_path, f.size_bytes, f.extension
            );
        }
    }
    Ok(())
}

fn validate_plugin_dir_bounded(plugin_dir: &Path) -> Result<String, CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving cwd: {err}")))?;
    let resolved = resolve_and_check_no_reparse(plugin_dir, &cwd)?;
    let meta = fs::symlink_metadata(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "cannot access --plugin-dir '{}': {err}",
            plugin_dir.display()
        ))
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_dir() {
        return Err(CliFailure::runtime(format!(
            "--plugin-dir '{}' must be a regular non-symlink directory",
            plugin_dir.display()
        )));
    }
    let canon = fs::canonicalize(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing --plugin-dir '{}': {err}",
            plugin_dir.display()
        ))
    })?;
    Ok(canon.to_string_lossy().into_owned())
}

fn is_p2a_document_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.ends_with(".p2a.yaml") || lower.ends_with(".p2a.yml") || lower.ends_with(".p2a.json")
}

fn load_hcl_for_validate_target(
    runtime: &dyn CliReadAccess,
    path: Option<&Path>,
    doc_id: Option<&str>,
    global: &GlobalCliArgs,
) -> Result<BTreeMap<String, String>, CliFailure> {
    match (path, doc_id) {
        (Some(_), Some(_)) => Err(CliFailure::usage("cannot combine <PATH> with --doc <ID>")),
        (None, None) => Err(CliFailure::usage("pass <PATH> or --doc <ID>")),
        (None, Some(id)) => {
            let trimmed = id.trim();
            if trimmed.is_empty() {
                return Err(CliFailure::usage("--doc <ID> must not be empty"));
            }
            let doc = load_document_with_global(InputTarget::Doc(trimmed), global)?;
            let mut val_opts = ExportArchitectureRequest::default().validator_options;
            val_opts.include_best_practices = true;
            let bundle = runtime
                .read_services()
                .generate_iac_bundle(&doc, None, IacTargetFormat::Terraform, val_opts)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            Ok(bundle.files)
        }
        (Some(p), None) if is_p2a_document_path(p) => {
            let doc = load_document_with_global(InputTarget::File(p), global)?;
            let mut val_opts = ExportArchitectureRequest::default().validator_options;
            val_opts.include_best_practices = true;
            let bundle = runtime
                .read_services()
                .generate_iac_bundle(&doc, None, IacTargetFormat::Terraform, val_opts)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            Ok(bundle.files)
        }
        (Some(p), None) => load_hcl_files_bounded(p),
    }
}

pub(super) fn run_iac_validate(
    runtime: &dyn CliReadAccess,
    path: Option<&Path>,
    doc_id: Option<&str>,
    terraform_cli: Option<&PathBuf>,
    plugin_dir: Option<&Path>,
    json: bool,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    if plugin_dir.is_some() && terraform_cli.is_none() {
        return Err(CliFailure::usage(
            "--plugin-dir requires `--terraform-cli <PATH>`",
        ));
    }
    let clean_plugin_dir = plugin_dir.map(validate_plugin_dir_bounded).transpose()?;
    let files = load_hcl_for_validate_target(runtime, path, doc_id, global)?;
    if terraform_cli.is_some() {
        let res = runtime
            .read_services()
            .validate_hcl_with_sandbox_with_plugin_dir(
                &files,
                clean_plugin_dir.as_deref(),
                None,
                &NeverCancelled,
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;
        let passed = res.offline.valid && res.cli.valid;
        if json {
            let payload = serde_json::json!({
                "offline": res.offline,
                "cli": res.cli,
                "passed": passed,
                "plugin_dir": clean_plugin_dir,
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&payload)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?
            );
        } else {
            println!(
                "IaC Validate (offline + CLI): {} | blocks={} | cli_exit={}",
                if passed { "PASS" } else { "FAIL" },
                res.offline.block_count,
                res.cli.exit_code
            );
        }
        if !passed {
            return Err(CliFailure::validation("IaC validation failed"));
        }
        Ok(())
    } else {
        let rep = runtime.read_services().validate_hcl_offline(&files);
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&rep)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?
            );
        } else {
            println!(
                "IaC Validate (offline): {} | files={} blocks={} resources={} diagnostics={}",
                if rep.valid { "PASS" } else { "FAIL" },
                rep.files_hashes.len(),
                rep.block_count,
                rep.resource_addresses.len(),
                rep.diagnostics.len()
            );
            for d in &rep.diagnostics {
                println!("  [{}] {}:{} {}", d.code, d.file, d.line, d.message);
            }
        }
        if !rep.valid {
            return Err(CliFailure::validation("IaC validation failed"));
        }
        Ok(())
    }
}
