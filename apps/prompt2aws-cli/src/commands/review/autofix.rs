//! Well-Architected 1-click Auto-Fix preview and CAS-protected apply flow (`ECA`, `CLI-5`).

use std::path::Path;

use p2a_ports::{ApprovalActor, NeverCancelled};
use p2a_schema::{fingerprint_topology, to_canonical_json, to_canonical_yaml};

use super::types::ReviewArgs;
use crate::commands::input::{load_document_from_path, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliReadAccess as _, CliWorkspaceReadAccess as _};
use crate::output_prompt::confirm_or_require_yes;

fn is_json_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

pub(crate) fn run_autofix_flow(
    args: &ReviewArgs,
    finding_id: &str,
    input_target: InputTarget<'_>,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    if args.apply && matches!(input_target, InputTarget::Stdin) {
        return Err(CliFailure::runtime(
            "cannot apply --autofix in-place to stdin '-'; pass a file path or --doc <ID>",
        ));
    }
    let file_target = match input_target {
        InputTarget::File(p) => Some(p.to_path_buf()),
        _ => None,
    };
    let doc_id_target = match input_target {
        InputTarget::Doc(id) => Some(id.to_string()),
        _ => None,
    };

    let doc = load_document_with_global(input_target, global)?;
    let now = unix_now_secs();
    let preview_rt = composition_builders::build_compute_runtime(global)?;
    let preview = preview_rt
        .read_services()
        .preview_finding_autofix_with_live_catalog(
            &doc,
            finding_id,
            None,
            args.budget,
            now,
            &NeverCancelled,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if !args.apply {
        let out = serde_json::to_string_pretty(&serde_json::json!({
            "committed": false,
            "auto_fix": preview.auto_fix,
            "edit_gate_fingerprint": preview.edit_gate_fingerprint,
            "cost_delta": preview.guardrail_preview.cost_delta,
            "proposed_review_passed": preview.guardrail_preview.proposed_review.guardrail_passed,
            "proposed_document": preview.proposed_document,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
        return Ok(());
    }

    if let Some(path) = file_target.as_deref() {
        let writer = composition_builders::build_output_writer(global)?;
        let approved = writer.prepare_output_file(
            path,
            args.yes,
            false,
            "apply Well-Architected autofix in place",
        )?;
        let current_disk_doc = load_document_from_path(&approved)?;
        let current_fp = fingerprint_topology(&current_disk_doc)
            .map_err(|err| CliFailure::validation(err.to_string()))?;
        if current_fp != preview.edit_gate_fingerprint {
            return Err(CliFailure::conflict(
                "EDIT_GATE_CONFLICT: file changed on disk during autofix preview; aborting",
            ));
        }
        let serialized = if is_json_path(&approved) {
            to_canonical_json(&preview.proposed_document)
        } else {
            to_canonical_yaml(&preview.proposed_document)
        }
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        writer.write_file_atomic(&approved, serialized.as_bytes())?;
        let out = serde_json::to_string_pretty(&serde_json::json!({
            "committed": true,
            "target": "file",
            "finding_id": finding_id,
            "path": approved,
            "auto_fix": preview.auto_fix,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
        return Ok(());
    }

    let doc_id = doc_id_target.ok_or_else(|| {
        CliFailure::runtime("missing --doc <ID> or file target for --autofix --apply")
    })?;
    confirm_or_require_yes(
        args.yes,
        &format!("Apply Well-Architected autofix '{finding_id}' to document '{doc_id}'?"),
    )?;
    let write_rt = composition_builders::build_writable_runtime(global)?;
    let live_doc = write_rt
        .workspace_read_services()
        .open_document(&doc_id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{doc_id}' not found")))?;
    let expected_rev = args.expected_revision.unwrap_or(live_doc.document_revision);
    if live_doc.document_revision != expected_rev {
        return Err(CliFailure::conflict(format!(
            "EDIT_GATE_CONFLICT: expected revision {expected_rev}, live revision is {}",
            live_doc.document_revision
        )));
    }
    let live_fp =
        fingerprint_topology(&live_doc).map_err(|err| CliFailure::validation(err.to_string()))?;
    if live_fp != preview.edit_gate_fingerprint {
        return Err(CliFailure::conflict(
            "EDIT_GATE_CONFLICT: workspace document topology changed since autofix preview",
        ));
    }

    let mut next_doc = preview.proposed_document;
    next_doc.meta.id = doc_id;
    let (summary, version, _) = write_rt
        .services()
        .document_commands()
        .import_or_replace_document(
            next_doc,
            Some(expected_rev),
            &ApprovalActor::CliUser,
            &format!("Applied Well-Architected autofix for {finding_id}"),
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let out = serde_json::to_string_pretty(&serde_json::json!({
        "committed": true,
        "target": "workspace_doc",
        "finding_id": finding_id,
        "document_id": summary.id,
        "document_revision": summary.document_revision,
        "version_id": version.version_id,
    }))
    .map_err(|err| CliFailure::runtime(err.to_string()))?;
    println!("{out}");
    Ok(())
}
