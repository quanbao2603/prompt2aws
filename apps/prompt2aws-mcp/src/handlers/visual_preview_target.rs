//! Target resolution (`live_document` vs `proposal`) for bounded PNG preview rendering (`M2-1`, `M-P1-2`).

use p2a_application::{DocumentQueries, ProposalWorkflowFacade};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::json;

use crate::handlers::documents::open_document_or_not_found;
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};

pub(crate) fn resolve_preview_target(
    queries: &DocumentQueries<'_>,
    proposals: &ProposalWorkflowFacade<'_>,
    raw_doc_id: Option<&str>,
    raw_prop_id: Option<&str>,
) -> Result<(ArchitectureDocument, &'static str, Option<String>), ToolExecError> {
    let doc_id = normalize_optional_target_id(raw_doc_id, "document_id")?;
    let prop_id = normalize_optional_target_id(raw_prop_id, "proposal_id")?;
    match (doc_id, prop_id) {
        (Some(did), None) => {
            let doc = open_document_or_not_found(queries, did)?;
            Ok((doc, "live_document", None))
        }
        (None, Some(pid)) => {
            let now = unix_now_secs();
            let bundle = proposals
                .preview_mcp_proposal_workspace(None, pid, now)
                .map_err(ToolExecError::from_app_err)?;
            match bundle.status.as_str() {
                "expired" => {
                    return Err(ToolExecError::policy_denied(
                        "PROPOSAL_EXPIRED",
                        format!("proposal '{pid}' has expired"),
                    ));
                }
                "pending_approval" | "approved_by_human" => {}
                other => {
                    return Err(ToolExecError::conflict(
                        "PROPOSAL_ALREADY_DECIDED",
                        format!("proposal '{pid}' cannot be previewed (status='{other}')"),
                    ));
                }
            }
            if !bundle.is_pre_document_draft {
                let live_doc = open_document_or_not_found(queries, &bundle.document_id)?;
                let live_fp = fingerprint_topology(&live_doc)
                    .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;
                if live_doc.document_revision != bundle.base_revision
                    || live_fp != bundle.fingerprint
                {
                    return Err(ToolExecError::conflict(
                        "PROPOSAL_STALE",
                        format!(
                            "proposal '{pid}' is stale against live document '{}' (base_revision={}, live_revision={})",
                            bundle.document_id, bundle.base_revision, live_doc.document_revision
                        ),
                    )
                    .with_recovery(
                        "The live document changed after this proposal was created. Re-read live topology or generate a fresh proposal.",
                        Some("p2a_get_topology"),
                        Some(json!({
                            "document_id": bundle.document_id,
                            "proposal_id": pid,
                            "base_revision": bundle.base_revision,
                            "live_revision": live_doc.document_revision,
                            "live_topology_fingerprint": live_fp,
                        })),
                    ));
                }
            } else if queries
                .get_document(&bundle.document_id)
                .map_err(ToolExecError::from_app_err)?
                .is_some()
            {
                return Err(ToolExecError::conflict(
                    "PROPOSAL_STALE",
                    format!(
                        "pre-document proposal '{pid}' is stale: document '{}' already exists in workspace",
                        bundle.document_id
                    ),
                ));
            }
            let doc = bundle.proposed_document.ok_or_else(|| {
                ToolExecError::invalid_input(
                    "PROPOSAL_HAS_NO_DIAGRAM",
                    format!(
                        "proposal '{pid}' (kind '{}') has no diagram topology to render",
                        bundle.kind
                    ),
                )
            })?;
            Ok((doc, "proposal", Some(pid.to_string())))
        }
        _ => Err(ToolExecError::invalid_input(
            "INVALID_PREVIEW_TARGET",
            "provide exactly one of 'document_id' or 'proposal_id' (mutually exclusive)",
        )),
    }
}

fn normalize_optional_target_id<'a>(
    raw: Option<&'a str>,
    field: &str,
) -> Result<Option<&'a str>, ToolExecError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Err(ToolExecError::invalid_input(
                    "INVALID_PREVIEW_TARGET",
                    format!("'{field}' must not be blank when supplied"),
                ))
            } else {
                Ok(Some(trimmed))
            }
        }
    }
}
