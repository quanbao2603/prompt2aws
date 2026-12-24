//! Deterministic non-AI `patch` and `auto-layout` CLI subcommands (`C-P1-3`).
//!
//! Enforces CAS `--expected-revision`, Edit Gate fingerprint checks, 4-layer validation,
//! and approval confirmation without invoking any LLM.

use std::path::{Path, PathBuf};

use clap::Args;
use p2a_application::workspace_service::AutoLayoutRequest;
use p2a_application::{ApplyTopologyPatchWithApprovalRequest, RenderArchitectureRequest};
use p2a_ports::{ApprovalActor, NeverCancelled};
use p2a_schema::{
    apply_layout_patch, apply_topology_patch, canonicalize_document, fingerprint_full,
    fingerprint_topology, parse_ai_wire_response, ArchitectureDocument, LayoutPatch,
    PatchApplyOutcome, TopologyPatch,
};

use crate::commands::formatting::serialize_canonical_for_path;
use crate::commands::input::format_schema_error;
use crate::commands::input::{
    load_document_from_path, read_bounded_file_bytes, read_bounded_stdin_bytes, InputTarget,
    InputTargetArgs, MAX_DOC_INPUT_BYTES,
};
use crate::commands::output::load_document_with_global;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess};
use crate::output_prompt::confirm_or_require_yes;

#[derive(Debug, Args)]
pub struct PatchArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Path to a structured `TopologyPatch` or `LayoutPatch` JSON file (or '-' for bounded stdin).
    #[arg(long, value_name = "PATH")]
    pub patch_file: PathBuf,
    /// Expected live document revision for CAS when patching a persisted `--doc <ID>`.
    #[arg(long)]
    pub expected_revision: Option<u64>,
    /// Preview diff and validation only without committing or writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Optional output path (writes patched document to a new file instead of mutating in place).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Confirm applying the patch without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AutoLayoutArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to auto-layout (defaults to first/all pages depending on mode).
    #[arg(long)]
    pub page: Option<String>,
    /// Expected live document revision for CAS when updating a persisted `--doc <ID>`.
    #[arg(long)]
    pub expected_revision: Option<u64>,
    /// Preview recomputed layout only without committing or writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Optional output path (writes updated document without mutating source in place).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Confirm writing updated `layout_overrides` without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

enum ParsedPatch {
    Topology(TopologyPatch),
    Layout(LayoutPatch),
}

fn read_patch_file(path: &Path) -> Result<ParsedPatch, CliFailure> {
    let bytes = if path == Path::new("-") {
        read_bounded_stdin_bytes(MAX_DOC_INPUT_BYTES, "patch")?
    } else {
        read_bounded_file_bytes(path, MAX_DOC_INPUT_BYTES, "patch file")?
    };
    let raw = std::str::from_utf8(&bytes)
        .map_err(|_| CliFailure::validation("patch input must be valid UTF-8"))?;
    let val: serde_json::Value = serde_json::from_str(raw)
        .map_err(|err| CliFailure::validation(format!("invalid patch JSON: {err}")))?;
    if val.get("patch_kind").and_then(|v| v.as_str()) == Some("layout") {
        let lp: LayoutPatch = serde_json::from_value(val)
            .map_err(|err| CliFailure::validation(format!("invalid LayoutPatch: {err}")))?;
        Ok(ParsedPatch::Layout(lp))
    } else {
        let tp: TopologyPatch = parse_ai_wire_response(raw).map_err(|err| {
            CliFailure::validation(format!(
                "invalid TopologyPatch: {}",
                format_schema_error(err)
            ))
        })?;
        Ok(ParsedPatch::Topology(tp))
    }
}

fn apply_patch_in_memory(
    doc: &ArchitectureDocument,
    parsed: &ParsedPatch,
    runtime: &dyn CliReadAccess,
) -> Result<(ArchitectureDocument, &'static str, usize), CliFailure> {
    let before_topo = fingerprint_topology(doc)
        .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let (next_doc, kind_str, ops_count) = match parsed {
        ParsedPatch::Topology(tp) => match apply_topology_patch(doc, tp) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => {
                let mut next = *document;
                next.document_revision = doc.document_revision.saturating_add(1);
                let canon = canonicalize_document(&next);
                let req = RenderArchitectureRequest {
                    page_id: Some(tp.target_page_id.clone()),
                    ..Default::default()
                };
                let _ = runtime
                    .read_services()
                    .render_architecture(&canon, &req, &NeverCancelled)
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                (canon, "topology", tp.operations.len())
            }
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Err(CliFailure::conflict(format!(
                    "EDIT_GATE_CONFLICT: {}",
                    conflict.message
                )));
            }
            Err(err) => return Err(CliFailure::validation(format_schema_error(err))),
        },
        ParsedPatch::Layout(lp) => match apply_layout_patch(doc, lp) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => {
                let mut next = *document;
                next.document_revision = doc.document_revision.saturating_add(1);
                let canon = canonicalize_document(&next);
                let after_topo = fingerprint_topology(&canon)
                    .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
                if after_topo != before_topo {
                    return Err(CliFailure::approval_required(
                        "layout patch unexpectedly mutated topology_fingerprint",
                    ));
                }
                (canon, "layout", lp.operations.len())
            }
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                return Err(CliFailure::conflict(format!(
                    "EDIT_GATE_CONFLICT: {}",
                    conflict.message
                )));
            }
            Err(err) => return Err(CliFailure::validation(format_schema_error(err))),
        },
    };
    Ok((next_doc, kind_str, ops_count))
}

pub fn run_patch(args: PatchArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let target = args.target.resolve()?;
    if matches!(target, InputTarget::Stdin) && args.patch_file == Path::new("-") {
        return Err(CliFailure::usage(
            "cannot read both document target '-' and --patch-file '-' from stdin",
        ));
    }
    if matches!(target, InputTarget::Stdin) && !args.dry_run && args.out.is_none() {
        return Err(CliFailure::runtime(
            "cannot commit in-place patch from stdin '-'; pass --dry-run or --out <FILE>",
        ));
    }
    let parsed = read_patch_file(&args.patch_file)?;
    let doc = load_document_with_global(target, global)?;
    if let Some(exp) = args.expected_revision {
        if doc.document_revision != exp {
            return Err(CliFailure::conflict(format!(
                "EDIT_GATE_CONFLICT: expected revision {exp}, found {}",
                doc.document_revision
            )));
        }
    }

    let ro = composition_builders::build_compute_runtime(global)?;
    let (next_doc, kind_str, ops_count) = apply_patch_in_memory(&doc, &parsed, &ro)?;
    let before_fp = fingerprint_topology(&doc).unwrap_or_default();
    let after_topo_fp = fingerprint_topology(&next_doc).unwrap_or_default();
    let after_full_fp = fingerprint_full(&next_doc).unwrap_or_default();

    let mut committed_rev = next_doc.document_revision;
    if !args.dry_run {
        match (target, args.out.as_deref()) {
            (InputTarget::Doc(doc_id), None) => {
                confirm_or_require_yes(
                    args.yes,
                    &format!(
                        "Apply deterministic {kind_str} patch ({ops_count} op(s)) to '{doc_id}'?"
                    ),
                )?;
                let write_rt = composition_builders::build_writable_runtime(global)?;
                let exp_rev = args.expected_revision.unwrap_or(doc.document_revision);
                let now = unix_now_secs();
                match &parsed {
                    ParsedPatch::Topology(tp) => {
                        let res = write_rt
                            .services()
                            .document_commands()
                            .apply_topology_patch_with_approval(
                                ApplyTopologyPatchWithApprovalRequest {
                                    document_id: doc_id,
                                    expected_revision: exp_rev,
                                    patch: tp,
                                    actor: &ApprovalActor::CliUser,
                                    approve_destructive: args.yes,
                                    approval_token: None,
                                    now_epoch_secs: now,
                                },
                            )
                            .map_err(|err| CliFailure::from_application_error(&err))?;
                        committed_rev = res.summary.document_revision;
                    }
                    ParsedPatch::Layout(lp) => {
                        let res = write_rt
                            .services()
                            .document_commands()
                            .apply_layout_command(doc_id, exp_rev, lp, &ApprovalActor::CliUser, now)
                            .map_err(|err| CliFailure::from_application_error(&err))?;
                        committed_rev = res.summary.document_revision;
                    }
                }
            }
            (_, out_opt) => {
                let dest = match (out_opt, target) {
                    (Some(p), _) => p,
                    (None, InputTarget::File(p)) => p,
                    _ => return Err(CliFailure::runtime("--out <PATH> is required")),
                };
                let writer = composition_builders::build_output_writer(global)?;
                let approved =
                    writer.prepare_output_file(dest, args.yes, false, "write patched document")?;
                if out_opt.is_none() {
                    if let InputTarget::File(src_p) = target {
                        let disk_doc = load_document_from_path(src_p)?;
                        if fingerprint_full(&disk_doc).ok() != fingerprint_full(&doc).ok() {
                            return Err(CliFailure::conflict(
                                "EDIT_GATE_CONFLICT: file modified on disk while patching",
                            ));
                        }
                    }
                }
                let serialized = serialize_canonical_for_path(&next_doc, &approved)?;
                writer.write_file_atomic(&approved, serialized.as_bytes())?;
            }
        }
    }

    if args.json {
        let payload = serde_json::json!({
            "ok": true,
            "dry_run": args.dry_run,
            "patch_kind": kind_str,
            "operations": ops_count,
            "document_id": next_doc.meta.id,
            "document_revision": committed_rev,
            "before_topology_fingerprint": before_fp,
            "topology_fingerprint": after_topo_fp,
            "full_fingerprint": after_full_fp,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Patch ({kind_str}, dry_run={}): doc='{}' rev={} ops={ops_count} topo_fp={after_topo_fp}",
            args.dry_run, next_doc.meta.id, committed_rev
        );
    }
    Ok(())
}

pub fn run_auto_layout(args: AutoLayoutArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let target = args.target.resolve()?;
    if matches!(target, InputTarget::Stdin) && !args.dry_run && args.out.is_none() {
        return Err(CliFailure::runtime(
            "cannot commit in-place auto-layout from stdin '-'; pass --dry-run or --out <FILE>",
        ));
    }
    let doc = load_document_with_global(target, global)?;
    if let Some(exp) = args.expected_revision {
        if doc.document_revision != exp {
            return Err(CliFailure::conflict(format!(
                "EDIT_GATE_CONFLICT: expected revision {exp}, found {}",
                doc.document_revision
            )));
        }
    }

    let before_topo = fingerprint_topology(&doc)
        .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    let ro = composition_builders::build_compute_runtime(global)?;

    let mut next_doc = doc.clone();
    for pg in &mut next_doc.pages {
        if args.page.as_deref().is_none_or(|pid| pid == pg.id) {
            pg.layout_overrides.containers.clear();
            pg.layout_overrides.nodes.clear();
            pg.layout_overrides.edges.clear();
            pg.layout_overrides.annotations.clear();
        }
    }
    next_doc.document_revision = doc.document_revision.saturating_add(1);
    let next_doc = canonicalize_document(&next_doc);
    let rendered = ro
        .read_services()
        .render_architecture(
            &next_doc,
            &RenderArchitectureRequest {
                page_id: args.page.clone(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let after_topo = fingerprint_topology(&next_doc)
        .map_err(|err| CliFailure::validation(format_schema_error(err)))?;
    if after_topo != before_topo {
        return Err(CliFailure::approval_required(
            "auto-layout unexpectedly modified topology_fingerprint",
        ));
    }
    let after_full = fingerprint_full(&next_doc).unwrap_or_default();
    let mut committed_rev = next_doc.document_revision;

    if !args.dry_run {
        match (target, args.out.as_deref()) {
            (InputTarget::Doc(doc_id), None) => {
                confirm_or_require_yes(
                    args.yes,
                    &format!("Commit deterministic auto-layout on '{doc_id}' (clears manual pins on target page)?"),
                )?;
                let write_rt = composition_builders::build_writable_runtime(global)?;
                let exp_rev = args.expected_revision.unwrap_or(doc.document_revision);
                let res = write_rt
                    .services()
                    .document_commands()
                    .auto_layout_atomic(
                        doc_id,
                        &AutoLayoutRequest {
                            expected_document_revision: exp_rev,
                            page_id: args.page.clone(),
                            adopt_visual_containment: false,
                            request_id: None,
                        },
                        &ApprovalActor::CliUser,
                        unix_now_secs(),
                        &NeverCancelled,
                    )
                    .map_err(|err| CliFailure::from_application_error(&err))?;
                committed_rev = res.summary.document_revision;
            }
            (_, out_opt) => {
                let dest = match (out_opt, target) {
                    (Some(p), _) => p,
                    (None, InputTarget::File(p)) => p,
                    _ => return Err(CliFailure::runtime("--out <PATH> is required")),
                };
                let writer = composition_builders::build_output_writer(global)?;
                let approved = writer.prepare_output_file(
                    dest,
                    args.yes,
                    false,
                    "write auto-layout document",
                )?;
                let serialized = serialize_canonical_for_path(&next_doc, &approved)?;
                writer.write_file_atomic(&approved, serialized.as_bytes())?;
            }
        }
    }

    if args.json {
        let payload = serde_json::json!({
            "ok": true,
            "dry_run": args.dry_run,
            "document_id": next_doc.meta.id,
            "document_revision": committed_rev,
            "pages_laid_out": rendered.layouts.len(),
            "topology_fingerprint": after_topo,
            "topology_preserved": after_topo == before_topo,
            "full_fingerprint": after_full,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Auto-layout (dry_run={}): doc='{}' rev={} pages={} topology_preserved={}",
            args.dry_run,
            next_doc.meta.id,
            committed_rev,
            rendered.layouts.len(),
            after_topo == before_topo
        );
    }
    Ok(())
}
