//! `terraform` CLI subcommand (`CLI-0`, `CLI-5`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Args, ValueEnum};
use p2a_application::{ExportArchitectureRequest, IacTargetFormat};

use crate::commands::input::InputTargetArgs;
use crate::commands::output::load_document_with_global;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum IacOutputFormatArg {
    #[default]
    Terraform,
    Cloudformation,
    Cdk,
}

impl IacOutputFormatArg {
    pub fn to_target_format(self) -> IacTargetFormat {
        match self {
            Self::Terraform => IacTargetFormat::Terraform,
            Self::Cloudformation => IacTargetFormat::CloudFormation,
            Self::Cdk => IacTargetFormat::CdkTypeScript,
        }
    }
}

#[derive(Debug, Args)]
pub struct TerraformArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to project to IaC (defaults to active/first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Enforce strict AWS scope validation before generating IaC.
    #[arg(long)]
    pub strict_aws: bool,
    /// Target output directory for generated IaC files (omit or use --dry-run to preview).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Target IaC output format (`terraform` | `cloudformation` | `cdk`).
    #[arg(long, value_enum, default_value_t = IacOutputFormatArg::Terraform)]
    pub format: IacOutputFormatArg,
    /// Preview only without writing generated files.
    #[arg(long)]
    pub dry_run: bool,
    /// Approve writing Terraform bundle files.
    #[arg(long)]
    pub yes: bool,
    /// Print generated IaC files to stdout instead of writing to disk.
    #[arg(long, conflicts_with = "out")]
    pub print: bool,
    /// Emit JSON report.
    #[arg(long = "json-report", visible_alias = "json")]
    pub json_report: bool,
}

pub fn run_terraform(args: TerraformArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let runtime = composition_builders::build_compute_runtime(global)?;
    if !args.dry_run {
        if let Some(dir) = args.out.as_deref() {
            let _ = runtime.preflight_output_dir(dir)?;
        }
    }
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let mut val_opts = ExportArchitectureRequest::default().validator_options;
    val_opts.strict_aws = args.strict_aws;
    val_opts.include_best_practices = true;

    let bundle = runtime
        .read_services()
        .generate_iac_bundle(
            &doc,
            args.page.as_deref(),
            args.format.to_target_format(),
            val_opts,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.print && !args.json_report {
        let comment = match args.format {
            IacOutputFormatArg::Cdk => "//",
            IacOutputFormatArg::Terraform | IacOutputFormatArg::Cloudformation => "#",
        };
        for (fname, content) in &bundle.files {
            println!("{comment} === {fname} ===");
            println!("{content}");
        }
        return Ok(());
    }

    let approved_out = if !args.dry_run {
        match args.out.as_deref() {
            Some(dir) => {
                let preview_line = format!(
                    "IaC bundle preview: {} file(s) ({}), mapped_resources={}, warnings={}",
                    bundle.files.len(),
                    bundle.files.keys().cloned().collect::<Vec<_>>().join(", "),
                    bundle.mapped_resources.len(),
                    bundle.warnings.len()
                );
                if args.json_report {
                    if !global.suppress_stderr_text() {
                        eprintln!("{preview_line}");
                    }
                } else {
                    println!("{preview_line}");
                }
                let writer = composition_builders::build_output_writer(global)?;
                let approved =
                    writer.prepare_output_dir(dir, args.yes, true, "write Terraform HCL bundle")?;
                Some((writer, approved))
            }
            None => None,
        }
    } else {
        None
    };

    if let Some((writer, dir)) = approved_out.as_ref() {
        let staged_files: BTreeMap<String, Vec<u8>> = bundle
            .files
            .iter()
            .map(|(fname, content)| (fname.clone(), content.as_bytes().to_vec()))
            .collect();
        writer.write_directory_staged(dir, &staged_files)?;
    }
    if args.json_report || args.out.is_none() || args.dry_run {
        let report = serde_json::json!({
            "provenance": bundle.provenance,
            "files": bundle.files.keys().collect::<Vec<_>>(),
            "mapped_resources": bundle.mapped_resources,
            "unmapped_ids": bundle.unmapped_ids,
            "warnings": bundle.warnings,
            "requires_approval": bundle.requires_approval,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
