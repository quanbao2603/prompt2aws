//! `iac` (`validate`, `import`) CLI subcommands and bounded IaC file readers (`ECA-4`..`ECA-5`, `CLI-0`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Subcommand, ValueEnum};
use p2a_ports::NeverCancelled;
use p2a_schema::to_canonical_yaml;

use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, read_bounded_file_bytes,
    resolve_and_check_no_reparse,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

/// Bounded single IaC file ceiling (`512 KiB`).
pub const MAX_IAC_FILE_BYTES: usize = 512 * 1024;
/// Bounded total IaC source ceiling (`4 MiB`).
pub const MAX_IAC_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of IaC files read in a directory walk.
pub const MAX_IAC_FILES: usize = 200;
/// Maximum directory traversal depth for IaC directories.
pub const MAX_IAC_DIR_DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum IacSourceKindArg {
    Terraform,
    Tfjson,
    Cloudformation,
}

impl IacSourceKindArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Terraform => "terraform",
            Self::Tfjson => "tfjson",
            Self::Cloudformation => "cloudformation",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum IacCommands {
    /// Validate Terraform HCL files offline (and optionally via allowlisted sandboxed terraform/tofu CLI).
    Validate {
        /// Path to a `.tf` file or directory containing `.tf` files.
        path: PathBuf,
        /// Optional allowlisted path to `terraform` or `tofu` binary for sandboxed `validate -json`.
        #[arg(long)]
        terraform_cli: Option<PathBuf>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Import Terraform HCL, Terraform `show -json`, or CloudFormation/CDK template as a preview document.
    Import {
        /// Path to source file or directory.
        path: PathBuf,
        /// IaC source format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Dry-run preview only (skips writing --out file).
        #[arg(long)]
        dry_run: bool,
        /// Optional output path for preview `.p2a.yaml`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Explicitly approve overwriting existing --out or writing outside workspace.
        #[arg(long)]
        yes: bool,
        /// Emit JSON preview envelope.
        #[arg(long)]
        json: bool,
    },
}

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
                return Err(CliFailure::runtime(format!(
                    "refusing symlink/reparse point inside IaC directory: '{}'",
                    entry_path.display()
                )));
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

pub fn read_source_concat_bounded(
    path: &Path,
    kind: IacSourceKindArg,
) -> Result<(String, String), CliFailure> {
    let source_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("iac_source")
        .to_string();
    let cwd = current_dir_canonical()?;
    let resolved = resolve_and_check_no_reparse(path, &cwd)?;
    let meta = fs::symlink_metadata(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "cannot access IaC path '{}': {err}",
            path.display()
        ))
    })?;
    if is_reparse_or_symlink(&meta) {
        return Err(CliFailure::runtime(format!(
            "refusing symlink/reparse point at '{}'",
            path.display()
        )));
    }
    if matches!(kind, IacSourceKindArg::Terraform) && meta.is_dir() {
        let files = load_hcl_files_bounded(path)?;
        let mut combined = String::new();
        for (name, body) in files {
            combined.push_str(&format!("# file: {name}\n{body}\n"));
        }
        return Ok((source_id, combined));
    }
    let bytes = read_bounded_file_bytes(path, MAX_IAC_FILE_BYTES, "IaC source")?;
    let content = String::from_utf8(bytes).map_err(|_| {
        CliFailure::validation(format!(
            "IaC source '{}' must be valid UTF-8",
            path.display()
        ))
    })?;
    Ok((source_id, content))
}

pub fn run_iac(command: IacCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let iac_cli_binary = match &command {
        IacCommands::Validate { terraform_cli, .. } => terraform_cli.clone(),
        IacCommands::Import { .. } => None,
    };
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::for_iac(global, iac_cli_binary))?;

    match command {
        IacCommands::Validate {
            path,
            terraform_cli,
            json,
        } => {
            let files = load_hcl_files_bounded(&path)?;
            if terraform_cli.is_some() {
                let res = runtime
                    .services
                    .iac
                    .validate_hcl_with_sandbox(&files, None, &NeverCancelled)
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                let passed = res.offline.valid && res.cli.valid;
                if json {
                    let payload = serde_json::json!({
                        "offline": res.offline,
                        "cli": res.cli,
                        "passed": passed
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
                let rep = runtime.services.iac.validate_hcl_offline(&files);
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
        IacCommands::Import {
            path,
            kind,
            dry_run,
            out,
            yes,
            json,
        } => {
            let approved_out = if !dry_run {
                match out.as_deref() {
                    Some(target) => Some(runtime.prepare_output_file(
                        target,
                        yes,
                        false,
                        "write imported IaC preview",
                    )?),
                    None => None,
                }
            } else {
                None
            };
            let (source_id, content) = read_source_concat_bounded(&path, kind)?;
            let preview = runtime
                .services
                .governance
                .import_iac_preview(kind.as_str(), &source_id, &content)
                .map_err(|err| CliFailure::from_application_error(&err))?;

            if let Some(target) = approved_out.as_deref() {
                let yaml = to_canonical_yaml(&preview.document)
                    .map_err(|err| CliFailure::runtime(err.to_string()))?;
                runtime.write_file_atomic(target, yaml.as_bytes())?;
            }

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&preview)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                );
            } else {
                println!(
                    "IaC Import Preview ({}): mapped={} unknown={} warnings={} requires_approval={}",
                    preview.source_kind,
                    preview.mapped_count,
                    preview.unknown_resources.len(),
                    preview.warnings.len(),
                    preview.requires_approval
                );
            }
            Ok(())
        }
    }
}
