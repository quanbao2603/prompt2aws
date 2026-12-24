//! Application use-case service owning workspace waiver loading, creation, update, removal,
//! expiry evaluation, CSPRNG ID generation, lease serialization, and redacted audit logging (`S2-7`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, EntropySourcePort, PortError, WorkspaceFileReadPort, WorkspaceLeaseGuard,
    WorkspaceLeasePort, WorkspaceWaiverPort, WorkspaceWaiverRecord,
};
use p2a_well_architected::PolicyWaiver;

use super::models::{
    record_to_waiver, waiver_to_record, ConfiguredWaiverCreateRequest, CreateWaiverRequest,
    RemoveWaiverRequest, UpdateWaiverRequest, WaiverMutationOutcome,
};
use super::rules::{resolve_target_rel_path, validate_and_redact_waivers};
use crate::workspace_policy::audit_trail::AuditTrailService;
use crate::ApplicationError;

/// Narrow single-responsibility application service managing `.prompt2aws/waivers.yaml` lifecycle.
#[derive(Clone)]
pub struct WaiverService {
    pub(super) waiver_store: Option<Arc<dyn WorkspaceWaiverPort>>,
    pub(super) files: Option<Arc<dyn WorkspaceFileReadPort>>,
    entropy: Arc<dyn EntropySourcePort>,
    audit_trail: Arc<AuditTrailService>,
    workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for WaiverService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaiverService")
            .field("has_waiver_store", &self.waiver_store.is_some())
            .field("has_files", &self.files.is_some())
            .field("has_lease", &self.workspace_lease.is_some())
            .finish()
    }
}

struct CreateInnerArgs {
    rel_path: String,
    waiver_id_override: Option<String>,
    finding_id: String,
    reason: String,
    owner: String,
    approved_by: Option<String>,
    expires_at_epoch_secs: u64,
    source_revision: u64,
}

struct WaiverAuditMeta<'a> {
    document_id: Option<&'a str>,
    actor: &'a ApprovalActor,
    action: &'a str,
    status: &'a str,
    now_epoch_secs: u64,
}

impl WaiverService {
    pub fn new(
        waiver_store: Option<Arc<dyn WorkspaceWaiverPort>>,
        files: Option<Arc<dyn WorkspaceFileReadPort>>,
        entropy: Arc<dyn EntropySourcePort>,
        audit_trail: Arc<AuditTrailService>,
    ) -> Self {
        Self {
            waiver_store,
            files,
            entropy,
            audit_trail,
            workspace_lease: None,
        }
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    fn acquire_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        let Some(ref lease) = self.workspace_lease else {
            return Ok(None);
        };
        lease
            .try_acquire_write_lease(owner, now_epoch_secs, 15)
            .map(Some)
            .map_err(ApplicationError::Port)
    }

    fn require_waiver_store(
        &self,
        action: &str,
    ) -> Result<&Arc<dyn WorkspaceWaiverPort>, ApplicationError> {
        self.waiver_store.as_ref().ok_or_else(|| {
            ApplicationError::Port(PortError::not_configured(format!(
                "WorkspaceWaiverPort is required to {action} workspace waivers"
            )))
        })
    }

    fn save_and_audit(
        &self,
        store: &Arc<dyn WorkspaceWaiverPort>,
        rel_path: &str,
        waivers: Vec<PolicyWaiver>,
        target_waiver_id: Option<&str>,
        removed_fallback: Option<PolicyWaiver>,
        audit: WaiverAuditMeta<'_>,
    ) -> Result<WaiverMutationOutcome, ApplicationError> {
        let validated = validate_and_redact_waivers(waivers)?;
        let subject = match target_waiver_id {
            Some(id) => validated
                .iter()
                .find(|w| w.waiver_id == id)
                .cloned()
                .ok_or_else(|| ApplicationError::InvalidInput {
                    code: "WAIVER_MUTATION_FAILED",
                    message: "validated waiver missing after sanitization".to_string(),
                })?,
            None => removed_fallback.ok_or_else(|| ApplicationError::InvalidInput {
                code: "WAIVER_MUTATION_FAILED",
                message: "removed waiver metadata missing".to_string(),
            })?,
        };
        let out_records: Vec<WorkspaceWaiverRecord> =
            validated.iter().map(waiver_to_record).collect();
        store.save_waivers_atomic(rel_path, &out_records)?;
        self.audit_trail.record_event(
            audit.document_id,
            audit.actor,
            audit.action,
            audit.status,
            serde_json::json!({
                "waiver_id": subject.waiver_id,
                "finding_id": subject.finding_id,
                "expires_at_epoch_secs": subject.expires_at_epoch_secs,
                "source_revision": subject.source_revision,
                "approved_by_metadata": subject.approved_by,
                "approved_by_is_signature": false,
                "waivers_file": rel_path,
            }),
            audit.now_epoch_secs,
        )?;
        Ok(WaiverMutationOutcome {
            default_waivers_file: rel_path.to_string(),
            waiver: subject,
            waivers: validated,
        })
    }

    fn create_inner(
        &self,
        args: CreateInnerArgs,
        audit: WaiverAuditMeta<'_>,
    ) -> Result<WaiverMutationOutcome, ApplicationError> {
        let store = self.require_waiver_store("create")?;
        if args.expires_at_epoch_secs <= audit.now_epoch_secs {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_WAIVER_EXPIRY",
                message: format!(
                    "waiver expiry ({}) must be strictly greater than current epoch ({})",
                    args.expires_at_epoch_secs, audit.now_epoch_secs
                ),
            });
        }
        let (_exists, records) = store.load_waivers(&args.rel_path)?;
        let mut waivers: Vec<PolicyWaiver> = records.into_iter().map(record_to_waiver).collect();
        let waiver_id = match args
            .waiver_id_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => id.to_string(),
            None => {
                let nonce_bytes = self.entropy.random_nonce_128()?;
                let short_hex: String = hex::encode(nonce_bytes).chars().take(12).collect();
                format!("wvr_{short_hex}")
            }
        };
        let resolved_approved_by = args
            .approved_by
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| audit.actor.audit_label());
        waivers.push(PolicyWaiver {
            waiver_id: waiver_id.clone(),
            finding_id: args.finding_id,
            reason: args.reason,
            owner: args.owner,
            created_at_epoch_secs: audit.now_epoch_secs,
            expires_at_epoch_secs: args.expires_at_epoch_secs,
            approved_by: resolved_approved_by,
            source_revision: args.source_revision,
        });
        self.save_and_audit(
            store,
            &args.rel_path,
            waivers,
            Some(&waiver_id),
            None,
            audit,
        )
    }

    /// Creates and atomically persists a validated, secret-redacted waiver with a CSPRNG `waiver_id`.
    pub fn create_waiver(
        &self,
        req: CreateWaiverRequest,
    ) -> Result<PolicyWaiver, ApplicationError> {
        let _lease = self.acquire_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let rel_path =
            resolve_target_rel_path(self.files.as_ref(), req.rel_path.as_deref(), false)?;
        let audit = WaiverAuditMeta {
            document_id: None,
            actor: &req.actor,
            action: "create_policy_waiver",
            status: "succeeded",
            now_epoch_secs: req.now_epoch_secs,
        };
        let args = CreateInnerArgs {
            rel_path,
            waiver_id_override: None,
            finding_id: req.finding_id,
            reason: req.reason,
            owner: req.owner,
            approved_by: req.approved_by,
            expires_at_epoch_secs: req.expires_at_epoch_secs,
            source_revision: req.source_revision,
        };
        Ok(self.create_inner(args, audit)?.waiver)
    }

    /// Creates a waiver strictly in configured `governance.default_waivers_file` under lease lock.
    pub fn create_configured_waiver(
        &self,
        req: ConfiguredWaiverCreateRequest,
    ) -> Result<WaiverMutationOutcome, ApplicationError> {
        let _lease = self.acquire_lease("web-waivers", req.now_epoch_secs)?;
        let rel_path = resolve_target_rel_path(self.files.as_ref(), None, true)?;
        let audit = WaiverAuditMeta {
            document_id: req.document_id.as_deref(),
            actor: &req.actor,
            action: "waiver_create",
            status: "ok",
            now_epoch_secs: req.now_epoch_secs,
        };
        let args = CreateInnerArgs {
            rel_path,
            waiver_id_override: req.waiver_id,
            finding_id: req.finding_id,
            reason: req.reason,
            owner: req.owner,
            approved_by: req.approved_by,
            expires_at_epoch_secs: req.expires_at_epoch_secs,
            source_revision: req.source_revision,
        };
        self.create_inner(args, audit)
    }

    /// Updates an existing waiver by `waiver_id` atomically under lease lock and emits audit log.
    pub fn update_waiver(
        &self,
        req: UpdateWaiverRequest,
    ) -> Result<WaiverMutationOutcome, ApplicationError> {
        let _lease = self.acquire_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let store = self.require_waiver_store("update")?;
        let target_id = non_empty_waiver_id(&req.waiver_id)?;
        let rel_path = resolve_target_rel_path(
            self.files.as_ref(),
            req.rel_path.as_deref(),
            req.require_configured,
        )?;
        let (_exists, records) = store.load_waivers(&rel_path)?;
        let mut waivers: Vec<PolicyWaiver> = records.into_iter().map(record_to_waiver).collect();
        let Some(item) = waivers.iter_mut().find(|w| w.waiver_id == target_id) else {
            return Err(waiver_not_found(target_id));
        };
        item.finding_id = req.finding_id;
        item.reason = req.reason;
        item.owner = req.owner;
        item.expires_at_epoch_secs = req.expires_at_epoch_secs;
        item.source_revision = req.source_revision;
        if let Some(ab) = req
            .approved_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            item.approved_by = ab.to_string();
        }
        let audit = WaiverAuditMeta {
            document_id: req.document_id.as_deref(),
            actor: &req.actor,
            action: "waiver_update",
            status: "ok",
            now_epoch_secs: req.now_epoch_secs,
        };
        self.save_and_audit(store, &rel_path, waivers, Some(target_id), None, audit)
    }

    /// Removes a waiver by `waiver_id` atomically and emits a redacted audit event.
    pub fn remove_waiver(&self, req: RemoveWaiverRequest) -> Result<bool, ApplicationError> {
        let _lease = self.acquire_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let store = self.require_waiver_store("remove")?;
        let target_id = non_empty_waiver_id(&req.waiver_id)?;
        let rel_path =
            resolve_target_rel_path(self.files.as_ref(), req.rel_path.as_deref(), false)?;
        let (_exists, records) = store.load_waivers(&rel_path)?;
        let before = records.len();
        let remaining: Vec<WorkspaceWaiverRecord> = records
            .into_iter()
            .filter(|r| r.waiver_id != target_id)
            .collect();
        if remaining.len() == before {
            return Ok(false);
        }
        store.save_waivers_atomic(&rel_path, &remaining)?;
        self.audit_trail.record_event(
            None,
            &req.actor,
            "remove_policy_waiver",
            "succeeded",
            serde_json::json!({ "waiver_id": target_id }),
            req.now_epoch_secs,
        )?;
        Ok(true)
    }

    /// Removes a configured waiver strictly requiring `governance.default_waivers_file`.
    pub fn remove_configured_waiver(
        &self,
        waiver_id: &str,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<WaiverMutationOutcome, ApplicationError> {
        let _lease = self.acquire_lease(&actor.audit_label(), now_epoch_secs)?;
        let store = self.require_waiver_store("remove")?;
        let target_id = non_empty_waiver_id(waiver_id)?;
        let rel_path = resolve_target_rel_path(self.files.as_ref(), None, true)?;
        let (_exists, records) = store.load_waivers(&rel_path)?;
        let mut waivers: Vec<PolicyWaiver> = records.into_iter().map(record_to_waiver).collect();
        let Some(pos) = waivers.iter().position(|w| w.waiver_id == target_id) else {
            return Err(waiver_not_found(target_id));
        };
        let removed = waivers.remove(pos);
        let audit = WaiverAuditMeta {
            document_id,
            actor,
            action: "waiver_delete",
            status: "ok",
            now_epoch_secs,
        };
        self.save_and_audit(store, &rel_path, waivers, None, Some(removed), audit)
    }
}

fn non_empty_waiver_id(raw: &str) -> Result<&str, ApplicationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_WAIVER_ID",
            message: "waiver_id must not be empty".to_string(),
        });
    }
    Ok(trimmed)
}

fn waiver_not_found(waiver_id: &str) -> ApplicationError {
    ApplicationError::NotFound {
        code: "WAIVER_NOT_FOUND",
        message: format!("waiver '{waiver_id}' not found"),
    }
}
