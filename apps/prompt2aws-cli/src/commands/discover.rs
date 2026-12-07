//! `discover` read-only AWS / MiniStack / mock discovery CLI subcommand.

use std::path::PathBuf;

use clap::Args;
use p2a_ports::{CloudDiscoveryTargetRequest, DiscoveryRequest, NeverCancelled};
use p2a_schema::to_canonical_yaml;

use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    /// Discovery target: aws | mock | ministack | ministack-live.
    #[arg(long, default_value = "mock")]
    pub target: String,
    /// AWS region (e.g. us-east-1).
    #[arg(long, default_value = "us-east-1")]
    pub region: String,
    /// Optional AWS CLI profile name from ~/.aws/credentials (never persisted).
    #[arg(long)]
    pub profile: Option<String>,
    /// Optional output file path (requires --yes or interactive confirmation).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Preview only without writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Explicitly approve writing the discovered document.
    #[arg(long)]
    pub yes: bool,
    /// Emit JSON summary report.
    #[arg(long)]
    pub json_report: bool,
}

pub fn run_discover(
    args: DiscoverArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let approved_out = if !args.dry_run {
        match args.out.as_deref() {
            Some(path) => Some(runtime.prepare_output_file(
                path,
                args.yes,
                true,
                "write discovered architecture document",
            )?),
            None => None,
        }
    } else {
        None
    };

    let preview = tokio_rt
        .block_on(runtime.services.discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: args.target,
                region: args.region.clone(),
                profile: args.profile,
                ministack_endpoint: None,
            },
            DiscoveryRequest {
                region: args.region,
                ..Default::default()
            },
            None,
            "discovered-architecture",
            &NeverCancelled,
        ))
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if let Some(target_path) = approved_out.as_deref() {
        let yaml = to_canonical_yaml(&preview.proposed_document)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        runtime.write_file_atomic(target_path, yaml.as_bytes())?;
    }

    if args.json_report || args.out.is_none() {
        let report = serde_json::json!({
            "scan_id": preview.provenance.scan_id,
            "truncated_at_limit": preview.provenance.truncated_at_limit,
            "partial_failures": preview.partial_failures,
            "provenance": preview.provenance,
            "merge_summary": preview.merge_summary,
            "unknown_resource_ids": preview.unknown_resource_ids,
            "validation_errors": preview.validation.errors().count(),
            "requires_approval": preview.requires_approval,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
