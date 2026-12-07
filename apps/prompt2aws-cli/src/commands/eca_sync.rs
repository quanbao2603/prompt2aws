//! `sync` (`diff`, `propose`, `apply`) CLI subcommands (`CLI-0`, `CLI-5`).

use std::fs;
use std::path::{Component, Path, PathBuf};

use clap::{Subcommand, ValueEnum};
use p2a_application::{
    parse_guardrail_policy, DecideProposalCasRequest, DriftCompareDirectionalRequest,
    DriftComparePathRequest, DriftSyncDirection, McpProposalDecision, McpProposalDecisionOutcome,
};
use p2a_ports::ApprovalActor;
use p2a_schema::ArchitectureDocument;

use crate::commands::eca_iac::{read_source_concat_bounded, IacSourceKindArg};
use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse, InputTarget};
use crate::commands::output::{confirm_or_require_yes, load_document_with_global};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SyncDirectionArg {
    DiagramToIac,
    IacToDiagram,
}

impl SyncDirectionArg {
    fn to_app_direction(self) -> DriftSyncDirection {
        match self {
            Self::DiagramToIac => DriftSyncDirection::DiagramToIac,
            Self::IacToDiagram => DriftSyncDirection::IacToDiagram,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum DriftPolicyArg {
    #[default]
    #[value(name = "manual_approval_merge", alias = "manual-approval-merge")]
    ManualApprovalMerge,
    #[value(name = "diagram_first", alias = "diagram-first")]
    DiagramFirst,
    #[value(name = "terraform_first", alias = "terraform-first")]
    TerraformFirst,
    #[value(name = "cloud_account_first", alias = "cloud-account-first")]
    CloudAccountFirst,
}

impl DriftPolicyArg {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ManualApprovalMerge => "manual_approval_merge",
            Self::DiagramFirst => "diagram_first",
            Self::TerraformFirst => "terraform_first",
            Self::CloudAccountFirst => "cloud_account_first",
        }
    }
}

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

fn generate_sync_nonce() -> Result<String, CliFailure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| CliFailure::runtime(format!("OS CSPRNG failed generating nonce: {err}")))?;
    Ok(hex::encode(bytes))
}

fn load_diagram_or_doc(
    diagram: Option<&Path>,
    doc: Option<&str>,
    global: &GlobalCliArgs,
) -> Result<ArchitectureDocument, CliFailure> {
    if let Some(id) = doc {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(CliFailure::runtime("--doc <ID> must not be empty"));
        }
        return load_document_with_global(InputTarget::Doc(trimmed), global);
    }
    let path = diagram
        .ok_or_else(|| CliFailure::runtime("expected either --diagram <FILE|-> or --doc <ID>"))?;
    if path.as_os_str() == "-" {
        load_document_with_global(InputTarget::Stdin, global)
    } else {
        load_document_with_global(InputTarget::File(path), global)
    }
}

fn workspace_relative_source_path(
    workspace_dir: &Path,
    source: &Path,
) -> Result<String, CliFailure> {
    if source
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(CliFailure::runtime(format!(
            "path traversal ('..') is forbidden in --source '{}'",
            source.display()
        )));
    }
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving cwd: {err}")))?;
    let resolved_ws = resolve_and_check_no_reparse(workspace_dir, &cwd)?;
    let resolved_src = if !source.is_absolute() && resolved_ws.join(source).exists() {
        resolve_and_check_no_reparse(source, &resolved_ws)?
    } else {
        resolve_and_check_no_reparse(source, &cwd)?
    };
    let meta = fs::symlink_metadata(&resolved_src).map_err(|err| {
        CliFailure::runtime(format!(
            "failed inspecting --source '{}': {err}",
            source.display()
        ))
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "--source '{}' must be a regular non-symlink file",
            source.display()
        )));
    }
    let canon_ws = fs::canonicalize(&resolved_ws).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing workspace '{}': {err}",
            workspace_dir.display()
        ))
    })?;
    let canon_src = fs::canonicalize(&resolved_src).map_err(|err| {
        CliFailure::runtime(format!(
            "failed canonicalizing --source '{}': {err}",
            source.display()
        ))
    })?;
    let rel = canon_src.strip_prefix(&canon_ws).map_err(|_| {
        CliFailure::runtime(format!(
            "--source '{}' must reside inside workspace '{}'",
            source.display(),
            workspace_dir.display()
        ))
    })?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    if rel_str.is_empty() {
        return Err(CliFailure::runtime(
            "--source must point to a file inside workspace",
        ));
    }
    Ok(rel_str)
}

fn normalize_rel_target(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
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
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
            let (source_id, content) = read_source_concat_bounded(&source, kind)?;
            let policy_val = parse_guardrail_policy(Some(policy.as_str()));
            let bundle = runtime
                .services
                .governance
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
                    println!(
                        "  [{:?}] {} ({}) stale={} -> {}",
                        item.kind,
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
        } => {
            if let Some(doc_id) = doc.as_deref() {
                if kind != IacSourceKindArg::Terraform {
                    return Err(CliFailure::runtime(
                        "UNSUPPORTED: workspace drift sync proposals support only Terraform (.tf) sources",
                    ));
                }
                let now = unix_now_secs();
                let runtime =
                    composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
                let rel_path = workspace_relative_source_path(runtime.workspace_dir(), &source)?;
                let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
                let nonce = generate_sync_nonce()?;
                let outcome = runtime
                    .services
                    .compare_drift_directional_from_workspace_path(
                        &DriftCompareDirectionalRequest {
                            base: DriftComparePathRequest {
                                document_id: doc_id.trim().to_string(),
                                rel_path,
                                source_kind: Some(kind.as_str().to_string()),
                                policy: Some(policy.as_str().to_string()),
                                actor: ApprovalActor::CliUser,
                                nonce,
                                now_epoch_secs: now,
                            },
                            direction: Some(direction.to_app_direction()),
                            target_rel_path: target.as_deref().map(normalize_rel_target),
                        },
                    )
                    .map_err(|err| CliFailure::from_application_error(&err))?;

                if json {
                    let redacted = serde_json::json!({
                        "proposal_id": outcome.proposal_id,
                        "document_id": outcome.document_id,
                        "document_revision": outcome.document_revision,
                        "base_topology_fingerprint": outcome.base_topology_fingerprint,
                        "direction": direction.to_app_direction(),
                        "source_rel_path": outcome.source_rel_path,
                        "source_kind": outcome.source_kind,
                        "source_fingerprint": outcome.source_fingerprint,
                        "requires_approval": outcome.requires_approval,
                        "drift": outcome.comparison.drift,
                        "source_to_diagram_proposal": outcome.comparison.source_to_diagram_proposal,
                        "diagram_to_iac_proposal": outcome.comparison.diagram_to_iac_proposal,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&redacted)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    );
                } else {
                    println!(
                        "Created drift sync proposal '{}' for doc='{}' (rev={}, direction={}, source={}, drift_items={}, stale={}, requires_approval={})",
                        outcome.proposal_id,
                        outcome.document_id,
                        outcome.document_revision,
                        direction.to_app_direction().as_str(),
                        outcome.source_rel_path,
                        outcome.comparison.drift.items.len(),
                        outcome.comparison.drift.stale_candidates.len(),
                        outcome.requires_approval
                    );
                }
                return Ok(());
            }

            let loaded = load_diagram_or_doc(diagram.as_deref(), None, global)?;
            let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
            let (source_id, content) = read_source_concat_bounded(&source, kind)?;
            let policy_val = parse_guardrail_policy(Some(policy.as_str()));
            let bundle = runtime
                .services
                .governance
                .compare_diagram_against_iac(
                    &loaded,
                    kind.as_str(),
                    &source_id,
                    &content,
                    policy_val,
                    &format!("epoch:{}", unix_now_secs()),
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
            let _ = json;
            match direction {
                SyncDirectionArg::IacToDiagram => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.source_to_diagram_proposal)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    );
                }
                SyncDirectionArg::DiagramToIac => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&bundle.diagram_to_iac_proposal)
                            .map_err(|err| CliFailure::runtime(err.to_string()))?
                    );
                }
            }
            Ok(())
        }
        SyncCommands::Apply {
            proposal_id,
            doc,
            direction,
            target,
            expected_revision,
            yes,
            json,
        } => {
            let now = unix_now_secs();
            let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
            if !ro.is_db_ready() {
                return Err(CliFailure::runtime(format!(
                    "proposal '{proposal_id}' not found (workspace database not initialized)"
                )));
            }
            let summary = ro
                .services
                .get_proposal_summary(&proposal_id, doc.as_deref(), now)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if summary.kind != "drift_sync_proposal" {
                return Err(CliFailure::runtime(format!(
                    "proposal '{proposal_id}' is '{}', not a drift_sync_proposal",
                    summary.kind
                )));
            }
            let preview = ro
                .services
                .preview_mcp_proposal_workspace(doc.as_deref(), &proposal_id, now)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if let Some(drift_info) = preview.drift_info.as_ref() {
                if !drift_info.source_kind.eq_ignore_ascii_case("terraform") {
                    return Err(CliFailure::runtime(format!(
                        "UNSUPPORTED: drift sync apply supports only Terraform (.tf), found '{}'",
                        drift_info.source_kind
                    )));
                }
                if let Some(req_dir) = direction {
                    let expected = req_dir.to_app_direction().as_str();
                    if drift_info.direction != "both" && drift_info.direction != expected {
                        return Err(CliFailure::conflict(format!(
                            "direction mismatch: proposal '{}' is bound to '{}', got '{}'",
                            proposal_id, drift_info.direction, expected
                        )));
                    }
                }
                if let Some(req_target) = target.as_deref() {
                    let norm_req = normalize_rel_target(req_target);
                    let norm_bound = normalize_rel_target(&drift_info.target_rel_path);
                    if !norm_bound.is_empty() && norm_req != norm_bound {
                        return Err(CliFailure::conflict(format!(
                            "target mismatch: proposal '{}' is bound to '{}', got '{}'",
                            proposal_id, drift_info.target_rel_path, req_target
                        )));
                    }
                }
            }

            confirm_or_require_yes(
                yes,
                &format!(
                    "Apply drift sync proposal '{}' on document '{}'?",
                    proposal_id, summary.target_document_id
                ),
            )?;
            let runtime =
                composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
            let _lock = runtime.acquire_write_lock("cli-user", now, 60)?;
            let fallback_nonce = generate_sync_nonce()?;
            let outcome = runtime
                .services
                .decide_proposal_cas(DecideProposalCasRequest {
                    proposal_id: proposal_id.clone(),
                    document_id: Some(summary.target_document_id.clone()),
                    decision: McpProposalDecision::ApproveAndCommit {
                        approval_token: None,
                        fallback_nonce: Some(fallback_nonce),
                    },
                    reviewer_actor: ApprovalActor::CliUser,
                    expected_document_revision: expected_revision,
                    expected_state_revision: Some(summary.state_revision),
                    now_epoch_secs: now,
                })
                .map_err(|err| CliFailure::from_application_error(&err))?;

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome)
                        .map_err(|err| CliFailure::runtime(err.to_string()))?
                );
            } else {
                match outcome {
                    McpProposalDecisionOutcome::Committed(c) => println!(
                        "Applied drift sync proposal '{}' -> doc='{}' rev={} version={}",
                        c.proposal_id,
                        c.summary.id,
                        c.summary.document_revision,
                        c.version.version_id
                    ),
                    McpProposalDecisionOutcome::Applied(a) => println!(
                        "Applied drift sync proposal '{}' (status={}, doc='{}', rev={}, written=[{}])",
                        a.proposal_id,
                        a.status,
                        a.document_id,
                        a.document_revision,
                        a.written_rel_paths.join(", ")
                    ),
                    McpProposalDecisionOutcome::Rejected { proposal_id } => {
                        println!("Rejected drift sync proposal '{proposal_id}'.");
                    }
                    McpProposalDecisionOutcome::MarkedApproved { proposal_id, .. } => {
                        println!("Marked drift sync proposal '{proposal_id}' approved.");
                    }
                }
            }
            Ok(())
        }
    }
}
