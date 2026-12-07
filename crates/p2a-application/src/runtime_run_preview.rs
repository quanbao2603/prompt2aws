//! Pure MCP proposal inbox and visual preview builders (`WLP-3`, WASM-clean).

use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{ApprovalActor, RuntimeRunRecord, RuntimeRunRepository};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog_service::CatalogService;
use crate::runtime_run_types::{load_mcp_proposal_run, MCP_PROPOSAL_RUN_KIND};
use crate::ApplicationError;

/// Inbox summary item for `GET /api/v1/documents/{id}/mcp-proposals` (`WLP-3`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalInboxItem {
    pub schema_version: u32,
    pub proposal_id: String,
    pub document_id: String,
    pub base_revision: u64,
    pub fingerprint: String,
    pub actor: Option<String>,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub diff: Value,
}

/// Visual preview bundle for `GET /api/v1/documents/{id}/mcp-proposals/{pid}/preview` (`WLP-3`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalPreviewBundle {
    pub proposal_id: String,
    pub document_id: String,
    pub base_revision: u64,
    pub fingerprint: String,
    pub actor: Option<String>,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub diff: Value,
    pub proposed_document: ArchitectureDocument,
    pub page_layouts: Vec<LayoutResult>,
    pub validation: ValidationReport,
}

pub(crate) fn extract_actor_label(run: &RuntimeRunRecord) -> Option<String> {
    let raw = run
        .artifact
        .get("approval_binding")
        .and_then(|t| t.get("actor"))
        .or_else(|| run.artifact.get("actor"))?;
    if let Ok(actor) = serde_json::from_value::<ApprovalActor>(raw.clone()) {
        return Some(actor.audit_label());
    }
    raw.as_str().map(str::to_string)
}

pub(crate) fn compute_effective_mcp_status(run: &RuntimeRunRecord, now_epoch_secs: u64) -> String {
    if run.status == "expired"
        || run
            .expires_at_epoch_secs
            .is_some_and(|exp| now_epoch_secs >= exp)
    {
        "expired".to_string()
    } else {
        run.status.clone()
    }
}

pub(crate) fn build_mcp_proposals_inbox(
    runs: &dyn RuntimeRunRepository,
    document_id: &str,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
    let rows = runs.list_runs(document_id, Some(MCP_PROPOSAL_RUN_KIND), limit)?;
    let items = rows
        .into_iter()
        .filter(|r| {
            r.status == "pending_approval"
                || r.status == "approved_by_human"
                || r.status == "expired"
        })
        .map(|r| {
            let status = compute_effective_mcp_status(&r, now_epoch_secs);
            let actor = extract_actor_label(&r);
            let diff = r.artifact.get("diff").cloned().unwrap_or(Value::Null);
            McpProposalInboxItem {
                schema_version: 1,
                proposal_id: r.run_id,
                document_id: r.document_id,
                base_revision: r.document_revision,
                fingerprint: r.fingerprint,
                actor,
                status,
                created_at_epoch_secs: r.created_at_epoch_secs,
                expires_at_epoch_secs: r.expires_at_epoch_secs,
                diff,
            }
        })
        .collect();
    Ok(items)
}

pub(crate) fn build_mcp_proposal_preview(
    runs: &dyn RuntimeRunRepository,
    catalog: &CatalogService,
    document_id: &str,
    proposal_id: &str,
    now_epoch_secs: u64,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let run = load_mcp_proposal_run(runs, proposal_id, document_id)?;
    if run.status != "pending_approval"
        && run.status != "approved_by_human"
        && run.status != "expired"
    {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!("proposal already decided (status='{}')", run.status),
        });
    }
    let status = compute_effective_mcp_status(&run, now_epoch_secs);
    let proposed_val = run.artifact.get("proposed_doc").cloned().ok_or_else(|| {
        ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing proposed_doc in persisted MCP proposal".to_string(),
        }
    })?;
    let proposed_document: ArchitectureDocument =
        serde_json::from_value(proposed_val).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: e.to_string(),
        })?;
    let snap = catalog.snapshot();
    let validation =
        ArchitectureValidator::new(&snap).validate(&proposed_document, ValidatorOptions::default());
    let page_layouts = if validation.has_errors() {
        layout_document(
            &proposed_document,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| false,
        )
        .unwrap_or_default()
    } else {
        layout_document(
            &proposed_document,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| false,
        )?
    };
    let actor = extract_actor_label(&run);
    let diff = run.artifact.get("diff").cloned().unwrap_or(Value::Null);
    Ok(McpProposalPreviewBundle {
        proposal_id: run.run_id,
        document_id: run.document_id,
        base_revision: run.document_revision,
        fingerprint: run.fingerprint,
        actor,
        status,
        created_at_epoch_secs: run.created_at_epoch_secs,
        expires_at_epoch_secs: run.expires_at_epoch_secs,
        diff,
        proposed_document,
        page_layouts,
        validation,
    })
}
