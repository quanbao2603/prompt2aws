//! `discover` read-only AWS / MiniStack / mock discovery CLI subcommand (`CLI-4`).

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use clap::Args;
use p2a_application::app_services::{
    canonicalize_discovery_target, validate_loopback_http_endpoint,
};
use p2a_ports::{ApprovalActor, CloudDiscoveryTargetRequest, DiscoveryRequest};
use p2a_schema::to_canonical_yaml;

use crate::commands::input::load_document_from_path;
use crate::commands::output::confirm_or_require_yes;
use crate::commands::progress::{ensure_not_cancelled_before_commit, run_cancellable_async};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    /// Discovery target: aws | aws-live | mock | ministack | ministack-live.
    #[arg(long, default_value = "mock")]
    pub target: String,
    /// AWS region (e.g. us-east-1).
    #[arg(long, default_value = "us-east-1")]
    pub region: String,
    /// Optional AWS CLI profile name from ~/.aws/credentials (never persisted).
    #[arg(long)]
    pub profile: Option<String>,
    /// Optional loopback MiniStack / LocalStack endpoint (`http://127.0.0.1:...`).
    #[arg(long)]
    pub ministack_endpoint: Option<String>,
    /// Comma-separated AWS service slugs/entry IDs to discover (empty = all supported).
    #[arg(long)]
    pub services: Option<String>,
    /// Non-destructively merge discovered topology into an existing `.p2a.yaml`/`.p2a.json` file.
    #[arg(long, value_name = "FILE")]
    pub merge_into: Option<PathBuf>,
    /// List redacted local AWS credential profile names (never reads or prints secrets) and exit.
    #[arg(long)]
    pub list_profiles: bool,
    /// Optional cooperative deadline in milliseconds (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Optional output file path (requires --yes or interactive confirmation).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Persist discovered/merged document into workspace SQLite DB under document ID (requires --yes).
    #[arg(long, value_name = "ID")]
    pub save_doc: Option<String>,
    /// Preview only without writing files or workspace DB records.
    #[arg(long)]
    pub dry_run: bool,
    /// Explicitly approve writing the discovered document or saving to workspace DB.
    #[arg(long)]
    pub yes: bool,
    /// Emit JSON summary report.
    #[arg(long)]
    pub json_report: bool,
}

fn parse_requested_services(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn run_discover(
    args: DiscoverArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.list_profiles {
        let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
        let profiles = ro.services.aws_profiles.list_available_profiles();
        if args.json_report {
            let pretty = serde_json::to_string_pretty(&profiles)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        } else {
            println!(
                "AWS profiles (source={}, status={}): {}",
                profiles.source,
                profiles.redacted_status,
                if profiles.names.is_empty() {
                    "(none)".to_string()
                } else {
                    profiles.names.join(", ")
                }
            );
        }
        return Ok(());
    }

    let target = canonicalize_discovery_target(Some(&args.target))
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let ministack_endpoint = args
        .ministack_endpoint
        .as_deref()
        .map(validate_loopback_http_endpoint)
        .transpose()
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let needs_db_write = args.save_doc.is_some() && !args.dry_run;
    let runtime_opts = if needs_db_write {
        CliRuntimeOptions::workspace_write(global)
    } else {
        CliRuntimeOptions::compute_only(global)
    };
    let runtime = composition::build_cli_runtime(runtime_opts)?;

    let existing_doc = match args.merge_into.as_deref() {
        Some(path) => Some(load_document_from_path(path)?),
        None => None,
    };

    let write_file_target = if args.dry_run {
        None
    } else if let Some(path) = args.out.as_deref() {
        Some(runtime.prepare_output_file(
            path,
            args.yes,
            true,
            "write discovered architecture document",
        )?)
    } else if args.save_doc.is_none() {
        match args.merge_into.as_deref() {
            Some(merge_path) => Some(runtime.prepare_output_file(
                merge_path,
                args.yes,
                true,
                "merge discovered resources into document",
            )?),
            None => None,
        }
    } else {
        None
    };

    let requested_services = parse_requested_services(args.services.as_deref());
    let doc_id = args
        .save_doc
        .clone()
        .or_else(|| existing_doc.as_ref().map(|d| d.meta.id.clone()))
        .unwrap_or_else(|| "discovered-architecture".to_string());
    let target_req = CloudDiscoveryTargetRequest {
        target: target.to_string(),
        region: args.region.clone(),
        profile: args.profile,
        ministack_endpoint,
    };
    let discovery_req = DiscoveryRequest {
        region: args.region,
        requested_services,
        ..Default::default()
    };

    let existing_ref = existing_doc.as_ref();
    let (preview, cancel, hit_deadline) =
        run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let services = &runtime.services;
            let treq = &target_req;
            let dreq = discovery_req;
            let did = &doc_id;
            async move {
                services
                    .discover_cloud_preview(treq, dreq, existing_ref, did, cancel.as_ref())
                    .await
            }
        })?;

    if let Some(target_path) = write_file_target.as_deref() {
        ensure_not_cancelled_before_commit(&cancel, hit_deadline.load(Ordering::SeqCst))?;
        let yaml = to_canonical_yaml(&preview.proposed_document)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        runtime.write_file_atomic(target_path, yaml.as_bytes())?;
    }

    let mut saved_revision: Option<u64> = None;
    if let (Some(save_id), false) = (args.save_doc.as_deref(), args.dry_run) {
        ensure_not_cancelled_before_commit(&cancel, hit_deadline.load(Ordering::SeqCst))?;
        confirm_or_require_yes(
            args.yes,
            &format!("Persist discovered architecture to workspace document '{save_id}'?"),
        )?;
        ensure_not_cancelled_before_commit(&cancel, hit_deadline.load(Ordering::SeqCst))?;
        let now = unix_now_secs();
        let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
        let mut to_save = preview.proposed_document.clone();
        to_save.meta.id = save_id.to_string();
        let outcome = runtime
            .services
            .import_or_replace_document(
                to_save,
                None,
                &ApprovalActor::CliUser,
                "AWS/MiniStack discovery import via CLI",
                now,
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;
        saved_revision = Some(outcome.0.document_revision);
    }

    if args.json_report || (args.out.is_none() && args.save_doc.is_none()) {
        let report = serde_json::json!({
            "scan_id": preview.provenance.scan_id,
            "target_kind": preview.provenance.target_kind,
            "region": preview.provenance.region,
            "truncated_at_limit": preview.provenance.truncated_at_limit,
            "partial_failures": preview.partial_failures,
            "provenance": preview.provenance,
            "merge_summary": preview.merge_summary,
            "unknown_resource_ids": preview.unknown_resource_ids,
            "validation_errors": preview.validation.errors().count(),
            "requires_approval": preview.requires_approval,
            "saved_document_id": saved_revision.map(|_| args.save_doc.as_deref().unwrap_or(&doc_id)),
            "saved_document_revision": saved_revision,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
