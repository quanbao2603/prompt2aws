//! `sync` (`diff`, `propose`, `apply`) CLI subcommands (`CLI-0`, `CLI-5`).
//!
//! `propose` and `apply` workspace execution handlers live in `eca_sync_apply.rs`.

use std::path::PathBuf;

use clap::Subcommand;
use p2a_application::parse_guardrail_policy;

use super::iac_cmd::{read_source_concat_bounded, IacSourceKindArg};
use super::sync_apply::{run_sync_apply, run_sync_propose, SyncApplyArgs, SyncProposeArgs};
use super::sync_types::{load_diagram_or_doc, DriftPolicyArg, SyncDirectionArg};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _};

#[derive(Debug, Subcommand)]
pub enum SyncCommands {
    /// Compare a canonical diagram (`--diagram FILE|-` or `--doc ID`) against Terraform / TF JSON / CloudFormation.
    Diff {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram (or `-` for stdin).
        #[arg(long, required_unless_present = "doc", conflicts_with = "doc")]
        diagram: Option<PathBuf>,
        /// Document ID in the local workspace SQLite database.
        #[arg(
            long,
            value_name = "ID",
            required_unless_present = "diagram",
            conflicts_with = "diagram"
        )]
        doc: Option<String>,
        /// Path to external IaC source file or directory.
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Source-of-truth drift conflict resolution policy.
        #[arg(long, value_enum, default_value_t = DriftPolicyArg::ManualApprovalMerge)]
        policy: DriftPolicyArg,
        /// Exit with code `1` when any drift item or stale candidate is detected.
        #[arg(long)]
        fail_on_drift: bool,
        /// Emit JSON DriftReport.
        #[arg(long)]
        json: bool,
    },
    /// Generate an approval-gated directional sync proposal (`--diagram` preview or `--doc` persisted proposal).
    Propose {
        /// Path to canonical `.p2a.yaml` or `.p2a.json` diagram (or `-` for stdin).
        #[arg(long, required_unless_present = "doc", conflicts_with = "doc")]
        diagram: Option<PathBuf>,
        /// Workspace SQLite document ID (persists an approval-gated `drift_sync_proposal` in workspace DB).
        #[arg(
            long,
            value_name = "ID",
            required_unless_present = "diagram",
            conflicts_with = "diagram"
        )]
        doc: Option<String>,
        /// Path to external IaC source file or directory (must reside in workspace when `--doc` is used).
        #[arg(long)]
        source: PathBuf,
        /// External IaC format.
        #[arg(long, value_enum, default_value_t = IacSourceKindArg::Terraform)]
        kind: IacSourceKindArg,
        /// Sync direction.
        #[arg(long, value_enum, default_value_t = SyncDirectionArg::IacToDiagram)]
        direction: SyncDirectionArg,
        /// Optional workspace-relative target path for `diagram-to-iac` bundle writes.
        #[arg(long)]
        target: Option<String>,
        /// Source-of-truth drift conflict resolution policy.
        #[arg(long, value_enum, default_value_t = DriftPolicyArg::ManualApprovalMerge)]
        policy: DriftPolicyArg,
        /// Emit JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Execute a human-approved `drift_sync_proposal` with CAS and source-digest verification.
    Apply {
        /// Drift proposal ID (`prop_drift_...`).
        proposal_id: String,
        /// Optional document ID scoping lookup.
        #[arg(long, value_name = "ID")]
        doc: Option<String>,
        /// Expected directional binding (`diagram-to-iac` | `iac-to-diagram`).
        #[arg(long, value_enum)]
        direction: Option<SyncDirectionArg>,
        /// Expected workspace-relative target path binding.
        #[arg(long)]
        target: Option<String>,
        /// Expected live document revision for CAS.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Confirm applying sync proposal without interactive TTY prompt.
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

pub fn run_sync(command: SyncCommands, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    match command {
        SyncCommands::Diff {
            diagram,
            doc,
            source,
            kind,
            policy,
            fail_on_drift,
            json,
        } => {
            let loaded = load_diagram_or_doc(diagram.as_deref(), doc.as_deref(), global)?;
            let runtime = composition_builders::build_compute_runtime(global)?;
            let (source_id, content) = read_source_concat_bounded(&source, kind)?;
            let policy_val = parse_guardrail_policy(Some(policy.as_str()));
            let bundle = runtime
                .read_services()
                .compare_diagram_against_iac(
                    &loaded,
                    kind.as_str(),
                    &source_id,
                    &content,
                    policy_val,
                    &format!("epoch:{}", unix_now_secs()),
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&bundle.drift)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                );
            } else {
                println!(
                    "Drift Report ({}): in_sync={} drift_items={} stale_candidates={} requires_approval={}",
                    bundle.drift.report_id,
                    bundle.drift.in_sync_count,
                    bundle.drift.items.len(),
                    bundle.drift.stale_candidates.len(),
                    bundle.drift.requires_approval
                );
                for item in &bundle.drift.items {
                    let kind_label = serde_json::to_value(item.kind)
                        .ok()
                        .and_then(|v| v.as_str().map(|s| s.replace('_', "-")))
                        .unwrap_or_else(|| "unknown".to_string());
                    println!(
                        "  [{}] {} ({}) stale={} -> {}",
                        kind_label,
                        item.identity_key,
                        item.resource_type,
                        item.stale_candidate,
                        item.recommended_action
                    );
                }
            }
            if fail_on_drift
                && (!bundle.drift.items.is_empty() || !bundle.drift.stale_candidates.is_empty())
            {
                return Err(CliFailure::validation(format!(
                    "drift detected: {} item(s), {} stale candidate(s)",
                    bundle.drift.items.len(),
                    bundle.drift.stale_candidates.len()
                )));
            }
            Ok(())
        }
        SyncCommands::Propose {
            diagram,
            doc,
            source,
            kind,
            direction,
            target,
            policy,
            json,
        } => run_sync_propose(
            SyncProposeArgs {
                diagram,
                doc,
                source,
                kind,
                direction,
                target,
                policy,
                json,
            },
            global,
        ),
        SyncCommands::Apply {
            proposal_id,
            doc,
            direction,
            target,
            expected_revision,
            yes,
            json,
        } => run_sync_apply(
            SyncApplyArgs {
                proposal_id,
                doc,
                direction,
                target,
                expected_revision,
                yes,
                json,
            },
            global,
        ),
    }
}
