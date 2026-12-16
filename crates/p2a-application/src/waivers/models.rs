//! Request and response models for `WaiverService` (`S2-7`).

use p2a_ports::{ApprovalActor, WorkspaceWaiverRecord};
use p2a_well_architected::PolicyWaiver;

/// Default relative workspace path for policy waivers.
pub const DEFAULT_WAIVERS_REL_PATH: &str = ".prompt2aws/waivers.yaml";

/// Request DTO for `WaiverService::create_waiver`.
#[derive(Debug, Clone)]
pub struct CreateWaiverRequest {
    pub rel_path: Option<String>,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub approved_by: Option<String>,
    pub expires_at_epoch_secs: u64,
    pub source_revision: u64,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
}

/// Request DTO for `WaiverService::create_configured_waiver` requiring `default_waivers_file`.
#[derive(Debug, Clone)]
pub struct ConfiguredWaiverCreateRequest {
    pub waiver_id: Option<String>,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub approved_by: Option<String>,
    pub expires_at_epoch_secs: u64,
    pub source_revision: u64,
    pub document_id: Option<String>,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
}

/// Request DTO for `WaiverService::update_waiver`.
#[derive(Debug, Clone)]
pub struct UpdateWaiverRequest {
    pub rel_path: Option<String>,
    pub require_configured: bool,
    pub waiver_id: String,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub approved_by: Option<String>,
    pub expires_at_epoch_secs: u64,
    pub source_revision: u64,
    pub document_id: Option<String>,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
}

/// Request DTO for `WaiverService::remove_waiver`.
#[derive(Debug, Clone)]
pub struct RemoveWaiverRequest {
    pub rel_path: Option<String>,
    pub waiver_id: String,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
}

/// Snapshot of workspace waiver configuration and loaded waivers.
#[derive(Debug, Clone)]
pub struct WorkspaceWaiverSnapshot {
    pub configured: bool,
    pub default_waivers_file: Option<String>,
    pub file_exists: bool,
    pub waivers: Vec<PolicyWaiver>,
}

/// Result returned by configured waiver mutations (`create_configured_waiver`, `update_waiver`, `remove_configured_waiver`).
#[derive(Debug, Clone)]
pub struct WaiverMutationOutcome {
    pub default_waivers_file: String,
    pub waiver: PolicyWaiver,
    pub waivers: Vec<PolicyWaiver>,
}

/// Evaluated waiver selection separated into active and expired entries.
#[derive(Debug, Clone)]
pub struct WaiverEvaluationOutcome {
    pub active: Vec<PolicyWaiver>,
    pub expired: Vec<PolicyWaiver>,
}

pub(super) fn record_to_waiver(r: WorkspaceWaiverRecord) -> PolicyWaiver {
    PolicyWaiver {
        waiver_id: r.waiver_id,
        finding_id: r.finding_id,
        reason: r.reason,
        owner: r.owner,
        created_at_epoch_secs: r.created_at_epoch_secs,
        expires_at_epoch_secs: r.expires_at_epoch_secs,
        approved_by: r.approved_by,
        source_revision: r.source_revision,
    }
}

pub(super) fn waiver_to_record(w: &PolicyWaiver) -> WorkspaceWaiverRecord {
    WorkspaceWaiverRecord {
        waiver_id: w.waiver_id.clone(),
        finding_id: w.finding_id.clone(),
        reason: w.reason.clone(),
        owner: w.owner.clone(),
        created_at_epoch_secs: w.created_at_epoch_secs,
        expires_at_epoch_secs: w.expires_at_epoch_secs,
        approved_by: w.approved_by.clone(),
        source_revision: w.source_revision,
    }
}
