//! `sync propose` and `sync apply` workspace proposal/commit handlers (`CLI-0`, `CLI-5`).

use std::fs;
use std::path::{Component, Path, PathBuf};

use p2a_application::{
    parse_guardrail_policy, DecideProposalCasRequest, DriftCompareDirectionalRequest,
    DriftComparePathRequest, McpProposalDecision, McpProposalDecisionOutcome,
};
use p2a_ports::ApprovalActor;

use super::iac_cmd::{read_source_concat_bounded, IacSourceKindArg};
use super::iac_list::load_hcl_files_bounded;
use super::sync_types::{load_diagram_or_doc, DriftPolicyArg, SyncDirectionArg};
use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _, CliWorkspaceReadAccess as _};
use crate::output_prompt::confirm_or_require_yes;

pub(crate) struct SyncProposeArgs {
    pub diagram: Option<PathBuf>,
    pub doc: Option<String>,
    pub source: PathBuf,
    pub kind: IacSourceKindArg,
    pub direction: SyncDirectionArg,
    pub target: Option<String>,
    pub policy: DriftPolicyArg,
    pub json: bool,
}

pub(crate) struct SyncApplyArgs {
    pub proposal_id: String,
    pub doc: Option<String>,
    pub direction: Option<SyncDirectionArg>,
    pub target: Option<String>,
    pub expected_revision: Option<u64>,
    pub yes: bool,
    pub json: bool,
}

fn workspace_relative_source_path(
    workspace_dir: &Path,
    source: &Path,
    kind: IacSourceKindArg,
    suppress_stderr: bool,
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
    if is_reparse_or_symlink(&meta) {
        return Err(CliFailure::runtime(format!(
            "--source '{}' must not be a symlink or reparse point",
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
    if meta.is_dir() {
        if kind != IacSourceKindArg::Terraform {
            return Err(CliFailure::runtime(format!(
                "--source '{}' must be a regular non-symlink file",
                source.display()
            )));
        }
        let files = load_hcl_files_bounded(&canon_src)?;
        let selected_key =
            if files.contains_key("main.tf") {
                "main.tf".to_string()
            } else {
                files.keys().next().cloned().ok_or_else(|| {
                    CliFailure::runtime("no .tf files found in --source directory")
                })?
            };
        if files.len() > 1 && !suppress_stderr {
            eprintln!(
                "WARNING: workspace --doc sync tracks single Terraform entry '{selected_key}' out of {} .tf file(s) in directory",
                files.len()
            );
        }
        let rel_dir = rel.to_string_lossy().replace('\\', "/");
        let combined = if rel_dir.is_empty() {
            selected_key
        } else {
            format!("{}/{}", rel_dir.trim_end_matches('/'), selected_key)
        };
        return Ok(combined);
    }
    if !meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "--source '{}' must be a regular non-symlink file",
            source.display()
        )));
    }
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

pub(crate) fn run_sync_propose(
    args: SyncProposeArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    if let Some(doc_id) = args.doc.as_deref() {
        if args.kind != IacSourceKindArg::Terraform {
            return Err(CliFailure::runtime(
                "UNSUPPORTED: workspace drift sync proposals support only Terraform (.tf) sources",
            ));
        }
        let now = unix_now_secs();
        let runtime = composition_builders::build_writable_runtime(global)?;
        let rel_path = workspace_relative_source_path(
            runtime.workspace_dir(),
            &args.source,
            args.kind,
            global.suppress_stderr_text(),
        )?;
        let nonce = runtime
            .services()
            .auth_model()
            .random_nonce_hex()
            .map_err(|err| CliFailure::from_application_error(&err))?;
        let outcome = runtime
            .services()
            .governance_drift()
            .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
                base: DriftComparePathRequest {
                    document_id: doc_id.trim().to_string(),
                    rel_path,
                    source_kind: Some(args.kind.as_str().to_string()),
                    policy: Some(args.policy.as_str().to_string()),
                    actor: ApprovalActor::CliUser,
                    nonce,
                    now_epoch_secs: now,
                    page_id: None,
                },
                direction: Some(args.direction.to_app_direction()),
                target_rel_path: args.target.as_deref().map(normalize_rel_target),
            })
            .map_err(|err| CliFailure::from_application_error(&err))?;

        if args.json {
            let redacted = serde_json::json!({
                "proposal_id": outcome.proposal_id,
                "document_id": outcome.document_id,
                "document_revision": outcome.document_revision,
                "base_topology_fingerprint": outcome.base_topology_fingerprint,
                "direction": args.direction.to_app_direction(),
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
                args.direction.to_app_direction().as_str(),
                outcome.source_rel_path,
                outcome.comparison.drift.items.len(),
                outcome.comparison.drift.stale_candidates.len(),
                outcome.requires_approval
            );
        }
        return Ok(());
    }

    let loaded = load_diagram_or_doc(args.diagram.as_deref(), None, global)?;
    let runtime = composition_builders::build_compute_runtime(global)?;
    let (source_id, content) = read_source_concat_bounded(&args.source, args.kind)?;
    let policy_val = parse_guardrail_policy(Some(args.policy.as_str()));
    let bundle = runtime
        .read_services()
        .compare_diagram_against_iac(
            &loaded,
            args.kind.as_str(),
            &source_id,
            &content,
            policy_val,
            &format!("epoch:{}", unix_now_secs()),
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if args.json {
        match args.direction {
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
    } else {
        println!(
            "Sync Proposal Preview ({}) | in_sync={} drift_items={} stale_candidates={} requires_approval={}",
            args.direction.to_app_direction().as_str(),
            bundle.drift.in_sync_count,
            bundle.drift.items.len(),
            bundle.drift.stale_candidates.len(),
            bundle.drift.requires_approval,
        );
        match args.direction {
            SyncDirectionArg::IacToDiagram => {
                println!(
                    "  Summary   : {}",
                    bundle.source_to_diagram_proposal.topology_patch.summary
                );
                println!(
                    "  Operations: {}",
                    bundle
                        .source_to_diagram_proposal
                        .topology_patch
                        .operations
                        .len()
                );
            }
            SyncDirectionArg::DiagramToIac => {
                println!(
                    "  Operations: {}",
                    bundle.diagram_to_iac_proposal.operations.len()
                );
            }
        }
        for item in bundle.drift.items.iter().take(20) {
            let kind_label = serde_json::to_value(item.kind)
                .ok()
                .and_then(|v| v.as_str().map(|s| s.replace('_', "-")))
                .unwrap_or_else(|| "unknown".to_string());
            println!(
                "  [{}] {} ({}) -> {}",
                kind_label, item.identity_key, item.resource_type, item.recommended_action
            );
        }
        if bundle.drift.items.len() > 20 {
            println!(
                "  ... ({} more drift item(s); pass --json for full proposal)",
                bundle.drift.items.len() - 20
            );
        }
    }
    Ok(())
}

pub(crate) fn run_sync_apply(
    args: SyncApplyArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let now = unix_now_secs();
    let ro = composition_builders::build_read_only_runtime(global)?;
    if !ro.is_db_ready() {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let summary = ro
        .workspace_read_services()
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if summary.kind != "drift_sync_proposal" {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' is '{}', not a drift_sync_proposal",
            args.proposal_id, summary.kind
        )));
    }
    let preview = ro
        .workspace_read_services()
        .preview_mcp_proposal_workspace(args.doc.as_deref(), &args.proposal_id, now)
        .map_err(|err| CliFailure::from_application_error(&err))?;
    if let Some(drift_info) = preview.drift_info.as_ref() {
        if !drift_info.source_kind.eq_ignore_ascii_case("terraform") {
            return Err(CliFailure::runtime(format!(
                "UNSUPPORTED: drift sync apply supports only Terraform (.tf), found '{}'",
                drift_info.source_kind
            )));
        }
        if let Some(req_dir) = args.direction {
            let expected = req_dir.to_app_direction().as_str();
            if drift_info.direction != "both" && drift_info.direction != expected {
                return Err(CliFailure::conflict(format!(
                    "direction mismatch: proposal '{}' is bound to '{}', got '{}'",
                    args.proposal_id, drift_info.direction, expected
                )));
            }
        }
        if let Some(req_target) = args.target.as_deref() {
            let norm_req = normalize_rel_target(req_target);
            let norm_bound = normalize_rel_target(&drift_info.target_rel_path);
            if !norm_bound.is_empty() && norm_req != norm_bound {
                return Err(CliFailure::conflict(format!(
                    "target mismatch: proposal '{}' is bound to '{}', got '{}'",
                    args.proposal_id, drift_info.target_rel_path, req_target
                )));
            }
        }
    }

    confirm_or_require_yes(
        args.yes,
        &format!(
            "Apply drift sync proposal '{}' on document '{}'?",
            args.proposal_id, summary.target_document_id
        ),
    )?;
    let runtime = composition_builders::build_writable_runtime(global)?;
    let fallback_nonce = runtime
        .services()
        .auth_model()
        .random_nonce_hex()
        .map_err(|err| CliFailure::from_application_error(&err))?;
    let outcome = runtime
        .services()
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: args.proposal_id.clone(),
            document_id: Some(summary.target_document_id.clone()),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some(fallback_nonce),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: args.expected_revision,
            expected_state_revision: Some(summary.state_revision),
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&outcome)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        match outcome {
            McpProposalDecisionOutcome::Committed(c) => println!(
                "Applied drift sync proposal '{}' -> doc='{}' rev={} version={}",
                c.proposal_id, c.summary.id, c.summary.document_revision, c.version.version_id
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
