//! `discover` read-only AWS / MiniStack / mock discovery CLI subcommand (`CLI-4`, `C-P1-2`, `C-P1-3`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use clap::{Args, ValueEnum};
use p2a_application::app_services::canonicalize_discovery_target;
use p2a_application::DiscoveryPreview;
use p2a_ports::{ApprovalActor, CloudDiscoveryTargetRequest, DiscoveryRequest};

use crate::commands::formatting::serialize_canonical_for_path;
use crate::commands::input::{load_document_from_path, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::output::{ensure_not_cancelled_before_commit, run_cancellable_async};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};
use crate::output_prompt::confirm_or_require_yes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum DiscoverTargetArg {
    Aws,
    #[value(name = "aws-live")]
    AwsLive,
    #[default]
    Mock,
    Ministack,
    #[value(name = "ministack-live")]
    MinistackLive,
}

impl DiscoverTargetArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aws => "aws",
            Self::AwsLive => "aws-live",
            Self::Mock => "mock",
            Self::Ministack => "ministack",
            Self::MinistackLive => "ministack-live",
        }
    }
}

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    /// Discovery target (`aws`, `aws-live`, `mock`, `ministack`, `ministack-live`).
    #[arg(long, value_enum, default_value_t = DiscoverTargetArg::Mock)]
    pub target: DiscoverTargetArg,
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
    #[arg(long, value_name = "FILE", conflicts_with = "merge_into_doc")]
    pub merge_into: Option<PathBuf>,
    /// Non-destructively merge discovered topology into a persisted workspace document ID (`--doc`).
    #[arg(long, value_name = "ID", conflicts_with_all = ["merge_into", "save_doc"])]
    pub merge_into_doc: Option<String>,
    /// Expected live document revision for CAS when `--merge-into-doc <ID>` is used.
    #[arg(long)]
    pub expected_revision: Option<u64>,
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
    #[arg(long = "json-report", visible_alias = "json")]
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

fn print_discovery_summary_table(preview: &DiscoveryPreview, to_stderr: bool) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for page in &preview.proposed_document.pages {
        for node in &page.topology.nodes {
            let slug = node
                .catalog_ref
                .as_ref()
                .map(|r| r.slug.as_str())
                .unwrap_or(node.kind.as_str());
            *counts.entry(slug.to_string()).or_default() += 1;
        }
    }
    let header = format!(
        "Discovery Preview ({}, region={}, containers={}, nodes={}, unknown={}, partial_failures={}):",
        preview.provenance.target_kind.as_str(),
        preview.provenance.region,
        preview.proposed_document.pages.iter().map(|p| p.topology.containers.len()).sum::<usize>(),
        preview.proposed_document.pages.iter().map(|p| p.topology.nodes.len()).sum::<usize>(),
        preview.unknown_resource_ids.len(),
        preview.partial_failures.len(),
    );
    if to_stderr {
        eprintln!("{header}");
    } else {
        println!("{header}");
        println!("  {:<36} | {:>5} | Region", "Service", "Count");
        println!("  {:-<36}-+-{:-<5}-+-{:-<12}", "", "", "");
        for (svc, count) in &counts {
            println!(
                "  {:<36} | {:>5} | {}",
                svc, count, preview.provenance.region
            );
        }
        if !preview.partial_failures.is_empty() {
            println!(
                "  Partial failures: {}",
                preview.partial_failures.join("; ")
            );
        }
        if !preview.unknown_resource_ids.is_empty() {
            println!(
                "  Unknown resources: {}",
                preview.unknown_resource_ids.join(", ")
            );
        }
    }
}

pub fn run_discover(
    args: DiscoverArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.list_profiles {
        let ro = composition_builders::build_compute_runtime(global)?;
        let profiles = ro.read_services().list_aws_profiles();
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

    let target = canonicalize_discovery_target(Some(args.target.as_str()))
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let runtime = composition_builders::build_compute_runtime(global)?;
    let ministack_endpoint = args
        .ministack_endpoint
        .as_deref()
        .map(|raw| runtime.read_services().validate_loopback_http_endpoint(raw))
        .transpose()
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let file_dest = if !args.dry_run {
        if let Some(p) = args.out.as_deref() {
            Some((p, "write discovered architecture document"))
        } else if args.save_doc.is_none() && args.merge_into_doc.is_none() {
            args.merge_into
                .as_deref()
                .map(|p| (p, "merge discovered resources into document"))
        } else {
            None
        }
    } else {
        None
    };
    if let Some((dest_path, _)) = file_dest {
        let _ = runtime.preflight_output_file(dest_path)?;
    }

    let (existing_doc, merge_doc_rev) =
        match (args.merge_into.as_deref(), args.merge_into_doc.as_deref()) {
            (Some(path), None) => (Some(load_document_from_path(path)?), None),
            (None, Some(doc_id)) => {
                let trimmed = doc_id.trim();
                if trimmed.is_empty() {
                    return Err(CliFailure::usage("--merge-into-doc <ID> must not be empty"));
                }
                let doc = load_document_with_global(InputTarget::Doc(trimmed), global)?;
                if let Some(exp) = args.expected_revision {
                    if doc.document_revision != exp {
                        return Err(CliFailure::conflict(format!(
                            "expected revision {exp}, found {}",
                            doc.document_revision
                        )));
                    }
                }
                let rev = doc.document_revision;
                (Some(doc), Some(rev))
            }
            _ => (None, None),
        };

    let requested_services = parse_requested_services(args.services.as_deref());
    let doc_id = args
        .save_doc
        .clone()
        .or_else(|| args.merge_into_doc.clone())
        .or_else(|| existing_doc.as_ref().map(|d| d.meta.id.clone()))
        .unwrap_or_else(|| "discovered-architecture".to_string());
    let target_req = CloudDiscoveryTargetRequest {
        target: target.to_string(),
        region: args.region.clone(),
        profile: args.profile,
        ministack_endpoint,
        ephemeral_credentials: None,
    };
    let discovery_req = DiscoveryRequest {
        region: args.region,
        requested_services,
        ..Default::default()
    };

    let existing_ref = existing_doc.as_ref();
    let (preview, cancel, hit_deadline) =
        run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let rt_ref = &runtime;
            let treq = &target_req;
            let dreq = discovery_req;
            let did = &doc_id;
            async move {
                rt_ref
                    .read_services()
                    .discover_cloud_preview(treq, dreq, existing_ref, did, cancel.as_ref())
                    .await
            }
        })?;

    if args.json_report {
        if !global.suppress_stderr_text()
            && (file_dest.is_some() || args.save_doc.is_some() || args.merge_into_doc.is_some())
        {
            print_discovery_summary_table(&preview, true);
        }
    } else {
        print_discovery_summary_table(&preview, false);
    }

    // Post-preview confirmation (`C-P1-2`): prompt AFTER preview summary is visible.
    if let Some((dest_path, desc)) = file_dest {
        let writer = composition_builders::build_output_writer(global)?;
        let approved = writer.prepare_output_file(dest_path, args.yes, true, desc)?;
        ensure_not_cancelled_before_commit(&cancel, hit_deadline.load(Ordering::SeqCst))?;
        let serialized = serialize_canonical_for_path(&preview.proposed_document, &approved)?;
        writer.write_file_atomic(&approved, serialized.as_bytes())?;
    }

    let mut saved_revision: Option<u64> = None;
    let db_save_target = match (
        args.save_doc.as_deref(),
        args.merge_into_doc.as_deref(),
        args.dry_run,
    ) {
        (Some(id), _, false) => Some((
            id,
            None,
            "Persist discovered architecture to workspace document",
        )),
        (None, Some(id), false) => Some((
            id,
            merge_doc_rev,
            "Merge discovered architecture into workspace document",
        )),
        _ => None,
    };
    if let Some((target_id, expected_rev, verb)) = db_save_target {
        confirm_or_require_yes(args.yes, &format!("{verb} '{target_id}'?"))?;
        ensure_not_cancelled_before_commit(&cancel, hit_deadline.load(Ordering::SeqCst))?;
        let now = unix_now_secs();
        let write_rt = composition_builders::build_writable_runtime(global)?;
        let mut to_save = preview.proposed_document.clone();
        to_save.meta.id = target_id.to_string();
        let outcome = write_rt
            .services()
            .document_commands()
            .import_or_replace_document(
                to_save,
                expected_rev,
                &ApprovalActor::CliUser,
                "AWS/MiniStack discovery import via CLI",
                now,
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;
        saved_revision = Some(outcome.0.document_revision);
    }

    if args.json_report {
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
            "saved_document_id": saved_revision.map(|_| args.save_doc.as_deref().or(args.merge_into_doc.as_deref()).unwrap_or(&doc_id)),
            "saved_document_revision": saved_revision,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
