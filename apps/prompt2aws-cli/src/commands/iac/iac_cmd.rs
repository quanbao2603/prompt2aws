//! `iac` (`validate`, `import`) CLI subcommands and source readers (`ECA-4`..`ECA-5`, `CLI-0`).

use std::fs;
use std::path::{Path, PathBuf};

use clap::{Subcommand, ValueEnum};

use super::iac_list::{load_hcl_files_bounded, run_iac_list, run_iac_validate, MAX_IAC_FILE_BYTES};
use super::terraform::{run_terraform, TerraformArgs};
use crate::commands::formatting::serialize_canonical_for_path;
use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, read_bounded_file_bytes,
    resolve_and_check_no_reparse,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess};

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
    /// List allowlisted IaC files in the workspace (`C-P1-3`).
    List {
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Generate offline deterministic IaC bundle (alias for `prompt2aws terraform`, `C-P1-4`).
    Generate(TerraformArgs),
    /// Validate Terraform HCL files (or a `.p2a.yaml` / `--doc <ID>` bundle) offline and optionally via sandboxed terraform/tofu CLI.
    Validate {
        /// Path to a `.tf` file, directory containing `.tf` files, or `.p2a.yaml`/`.p2a.json` file.
        #[arg(required_unless_present = "doc", conflicts_with = "doc")]
        path: Option<PathBuf>,
        /// Workspace document ID to project and validate as Terraform HCL.
        #[arg(long, value_name = "ID", conflicts_with = "path")]
        doc: Option<String>,
        /// Optional allowlisted path to `terraform` or `tofu` binary for sandboxed `validate -json`.
        #[arg(long)]
        terraform_cli: Option<PathBuf>,
        /// Optional read-only local Terraform plugin mirror directory (`-plugin-dir`, requires `--terraform-cli`).
        #[arg(long, value_name = "DIR")]
        plugin_dir: Option<PathBuf>,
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
    match command {
        IacCommands::List { json } => run_iac_list(json, global),
        IacCommands::Generate(args) => run_terraform(args, global),
        IacCommands::Validate {
            path,
            doc,
            terraform_cli,
            plugin_dir,
            json,
        } => {
            let runtime = composition_builders::build_compute_runtime_with_iac(
                global,
                terraform_cli.clone(),
            )?;
            run_iac_validate(
                &runtime,
                path.as_deref(),
                doc.as_deref(),
                terraform_cli.as_ref(),
                plugin_dir.as_deref(),
                json,
                global,
            )
        }
        IacCommands::Import {
            path,
            kind,
            dry_run,
            out,
            yes,
            json,
        } => {
            let runtime = composition_builders::build_compute_runtime(global)?;
            run_iac_import_with_runtime(
                &runtime,
                global,
                IacImportRequest {
                    path: &path,
                    kind,
                    dry_run,
                    out: out.as_deref(),
                    yes,
                    json,
                },
            )
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct IacImportRequest<'a> {
    pub path: &'a Path,
    pub kind: IacSourceKindArg,
    pub dry_run: bool,
    pub out: Option<&'a Path>,
    pub yes: bool,
    pub json: bool,
}

pub fn run_iac_import_args(
    req: IacImportRequest<'_>,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_compute_runtime(global)?;
    run_iac_import_with_runtime(&runtime, global, req)
}

fn run_iac_import_with_runtime(
    runtime: &dyn CliReadAccess,
    global: &GlobalCliArgs,
    req: IacImportRequest<'_>,
) -> Result<(), CliFailure> {
    let writer = (!req.dry_run)
        .then(|| {
            req.out
                .map(|_| composition_builders::build_output_writer(global))
        })
        .flatten()
        .transpose()?;
    let approved_out = match (writer.as_ref(), req.out) {
        (Some(w), Some(target)) => {
            Some(w.prepare_output_file(target, req.yes, false, "write imported IaC preview")?)
        }
        _ => None,
    };
    let (source_id, content) = read_source_concat_bounded(req.path, req.kind)?;
    let preview = runtime
        .read_services()
        .import_iac_preview(req.kind.as_str(), &source_id, &content)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if let (Some(w), Some(target)) = (writer.as_ref(), approved_out.as_deref()) {
        let serialized = serialize_canonical_for_path(&preview.document, target)?;
        w.write_file_atomic(target, serialized.as_bytes())?;
    }

    if req.json {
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
