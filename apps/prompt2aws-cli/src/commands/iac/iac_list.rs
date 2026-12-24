//! `iac list`, `iac validate` (`--doc`, `--plugin-dir`), and `iac generate` helpers (`C-P1-3`, `C-P1-4`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use p2a_application::{redact_chat_text, ExportArchitectureRequest, IacTargetFormat};
use p2a_ports::NeverCancelled;

use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, read_bounded_file_bytes,
    resolve_and_check_no_reparse, InputTarget,
};
use crate::commands::output::load_document_with_global;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{
    build_read_only_runtime, CliReadAccess, CliWorkspaceReadAccess as _,
};

/// Bounded single IaC file ceiling (`512 KiB`).
pub const MAX_IAC_FILE_BYTES: usize = 512 * 1024;
/// Bounded total IaC source ceiling (`4 MiB`).
pub const MAX_IAC_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of IaC files read in a directory walk.
pub const MAX_IAC_FILES: usize = 200;
/// Maximum directory traversal depth for IaC directories.
pub const MAX_IAC_DIR_DEPTH: usize = 6;

/// Loads `.tf` files with strict bounds (`<= 512 KiB/file`, `<= 4 MiB` total, `<= 200` files, `<= 6` dir depth).
pub fn load_hcl_files_bounded(path: &Path) -> Result<BTreeMap<String, String>, CliFailure> {
    let cwd = current_dir_canonical()?;
    let resolved = resolve_and_check_no_reparse(path, &cwd)?;
    let root_meta = fs::symlink_metadata(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "cannot access IaC path '{}': {err}",
            path.display()
        ))
    })?;
    if is_reparse_or_symlink(&root_meta) {
        return Err(CliFailure::runtime(format!(
            "refusing symlink/reparse point at '{}'",
            path.display()
        )));
    }

    let mut files = BTreeMap::new();
    let mut total_bytes: usize = 0;

    if root_meta.is_file() {
        let name = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("main.tf")
            .to_string();
        let bytes = read_bounded_file_bytes(&resolved, MAX_IAC_FILE_BYTES, "IaC file")?;
        let text = String::from_utf8(bytes).map_err(|_| {
            CliFailure::validation(format!("IaC file '{}' must be valid UTF-8", path.display()))
        })?;
        files.insert(name, text);
        return Ok(files);
    }

    if !root_meta.is_dir() {
        return Err(CliFailure::runtime(format!(
            "IaC path '{}' must be a regular file or directory",
            path.display()
        )));
    }

    let canon_root = fs::canonicalize(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing IaC directory '{}': {err}",
            path.display()
        ))
    })?;
    let mut stack: Vec<(PathBuf, PathBuf, usize)> = vec![(canon_root, PathBuf::new(), 0)];
    while let Some((abs_dir, rel_dir, depth)) = stack.pop() {
        let entries = fs::read_dir(&abs_dir).map_err(|err| {
            CliFailure::runtime(format!(
                "failed reading directory '{}': {err}",
                abs_dir.display()
            ))
        })?;
        let mut dir_items: Vec<_> = entries.flatten().collect();
        dir_items.sort_by_key(|e| e.file_name());
        for entry in dir_items {
            let name_os = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                continue;
            };
            if is_reparse_or_symlink(&meta) {
                let is_tf_target = name.to_ascii_lowercase().ends_with(".tf");
                if is_tf_target {
                    return Err(CliFailure::runtime(format!(
                        "refusing symlink/reparse point inside IaC directory: '{}'",
                        entry_path.display()
                    )));
                }
                let next_rel_label = if rel_dir.as_os_str().is_empty() {
                    name.to_string()
                } else {
                    format!("{}/{}", rel_dir.to_string_lossy().replace('\\', "/"), name)
                };
                eprintln!(
                    "WARNING: skipping symlink/reparse entry '{}'",
                    redact_chat_text(&next_rel_label)
                );
                continue;
            }
            let next_rel = if rel_dir.as_os_str().is_empty() {
                PathBuf::from(name)
            } else {
                rel_dir.join(name)
            };
            if meta.is_dir() {
                if depth + 1 > MAX_IAC_DIR_DEPTH {
                    return Err(CliFailure::runtime(format!(
                        "IaC directory depth exceeds maximum of {MAX_IAC_DIR_DEPTH} levels"
                    )));
                }
                stack.push((entry_path, next_rel, depth + 1));
            } else if meta.is_file()
                && entry_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("tf"))
            {
                if files.len() >= MAX_IAC_FILES {
                    return Err(CliFailure::runtime(format!(
                        "IaC file count exceeds maximum of {MAX_IAC_FILES} files"
                    )));
                }
                let bytes = read_bounded_file_bytes(&entry_path, MAX_IAC_FILE_BYTES, "IaC file")?;
                total_bytes = total_bytes.saturating_add(bytes.len());
                if total_bytes > MAX_IAC_TOTAL_BYTES {
                    return Err(CliFailure::runtime(format!(
                        "total IaC input exceeds {MAX_IAC_TOTAL_BYTES} byte limit"
                    )));
                }
                let text = String::from_utf8(bytes).map_err(|_| {
                    CliFailure::validation(format!(
                        "IaC file '{}' must be valid UTF-8",
                        entry_path.display()
                    ))
                })?;
                let key = next_rel.to_string_lossy().replace('\\', "/");
                files.insert(key, text);
            }
        }
    }

    if files.is_empty() {
        return Err(CliFailure::runtime(format!(
            "no .tf files found at '{}'",
            path.display()
        )));
    }
    Ok(files)
}

pub(crate) fn run_iac_list(json: bool, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = build_read_only_runtime(global)?;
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

pub(crate) fn run_iac_validate(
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
