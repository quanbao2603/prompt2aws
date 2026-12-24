//! Shared drift proposal identity, page scoping, and source-kind inference helpers.

use p2a_ports::{ApprovalActor, ProposalRecord};
use p2a_schema::ArchitectureDocument;

use crate::ApplicationError;

pub(crate) fn normalize_page_id(page_id: Option<&str>) -> Option<String> {
    page_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn scope_doc_for_page(
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
) -> Result<ArchitectureDocument, ApplicationError> {
    let Some(pid) = page_id else {
        return Ok(doc.clone());
    };
    let Some(page) = doc.pages.iter().find(|p| p.id == pid).cloned() else {
        return Err(ApplicationError::PageNotFound {
            page_id: pid.to_string(),
        });
    };
    let mut scoped = doc.clone();
    scoped.pages = vec![page];
    Ok(scoped)
}

pub(crate) fn infer_source_kind(rel_path: &str, explicit: Option<&str>, content: &str) -> String {
    if let Some(kind) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return kind.to_string();
    }
    let lower = rel_path.trim().to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "cloudformation".to_string()
    } else if lower.ends_with(".json") {
        if content.contains("\"AWSTemplateFormatVersion\"") {
            "cloudformation".to_string()
        } else {
            "terraform_json".to_string()
        }
    } else {
        "terraform".to_string()
    }
}

pub(crate) struct DriftProposalRecordInput<'a> {
    pub(crate) run_id: String,
    pub(crate) doc: &'a ArchitectureDocument,
    pub(crate) base_fp: String,
    pub(crate) actor: &'a ApprovalActor,
    pub(crate) now_epoch_secs: u64,
    pub(crate) ttl_secs: u64,
    pub(crate) is_human: bool,
    pub(crate) artifact: serde_json::Value,
}

pub(crate) fn build_drift_proposal_record(
    mut input: DriftProposalRecordInput<'_>,
) -> ProposalRecord {
    let status = if input.is_human {
        "approved_by_human"
    } else {
        "pending_approval"
    };
    if input.is_human {
        attach_human_approval_fields(&mut input.artifact, input.actor, input.now_epoch_secs);
    }
    ProposalRecord {
        run_id: input.run_id,
        target_document_id: input.doc.meta.id.clone(),
        document_id: Some(input.doc.meta.id.clone()),
        is_pre_document_draft: false,
        kind: super::DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        document_revision: input.doc.document_revision,
        fingerprint: input.base_fp,
        engine_version: "p2a-drift/2".to_string(),
        status: status.to_string(),
        state_revision: u64::from(input.is_human),
        artifact: input.artifact,
        created_at_epoch_secs: input.now_epoch_secs,
        expires_at_epoch_secs: Some(input.now_epoch_secs.saturating_add(input.ttl_secs)),
        updated_at_epoch_secs: input.is_human.then_some(input.now_epoch_secs),
    }
}

pub(crate) fn attach_human_approval_fields(
    artifact: &mut serde_json::Value,
    actor: &ApprovalActor,
    now_epoch_secs: u64,
) {
    if let Some(obj) = artifact.as_object_mut() {
        obj.insert(
            "approved_by".to_string(),
            serde_json::Value::String(actor.audit_label()),
        );
        obj.insert(
            "approved_at_epoch_secs".to_string(),
            serde_json::Value::Number(now_epoch_secs.into()),
        );
    }
}
