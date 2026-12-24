//! Pure application orchestration for self-update checks, apply, rollback, lease safety,
//! and audit trail recording (`v0.2.0`).
//!
//! Zero OS, network, filesystem, or Tokio dependencies — delegates I/O exclusively through
//! [`ReleaseUpdatePort`] and encloses mutating swaps under `WorkspaceLeasePort` (`ADR-017`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, CancellationCheck, ClockPort, PortError, ReleaseApplyRequest,
    ReleaseApplyResult, ReleaseCheckRequest, ReleaseCheckResult, ReleaseRollbackResult,
    ReleaseUpdatePort, WorkspaceLeasePort,
};
use serde_json::json;

use super::audit_trail::AuditTrailService;
use crate::ApplicationError;

/// Lease owner label protecting binary swap and rollback operations.
pub const RELEASE_UPDATE_LEASE_OWNER: &str = "release-update";
const RELEASE_UPDATE_LEASE_TTL_SECS: u64 = 300;

/// Pure application service managing official GitHub Releases updates and rollbacks.
#[derive(Clone)]
pub struct ReleaseUpdateService<'a> {
    pub(crate) release_update: Option<&'a Arc<dyn ReleaseUpdatePort>>,
    pub(crate) workspace_lease: &'a Arc<dyn WorkspaceLeasePort>,
    pub(crate) audit_trail: &'a AuditTrailService,
    pub(crate) clock: &'a Arc<dyn ClockPort>,
}

impl std::fmt::Debug for ReleaseUpdateService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReleaseUpdateService")
            .field("has_port", &self.release_update.is_some())
            .finish()
    }
}

impl ReleaseUpdateService<'_> {
    fn require_port(&self) -> Result<&Arc<dyn ReleaseUpdatePort>, ApplicationError> {
        self.release_update.ok_or_else(|| {
            ApplicationError::Port(PortError::not_configured(
                "ReleaseUpdatePort is not configured in this runtime container",
            ))
        })
    }

    fn reject_repo_override_if_disallowed(
        repo_override: Option<&str>,
        allow_repo_override: bool,
    ) -> Result<(), ApplicationError> {
        if repo_override.is_some() && !allow_repo_override {
            return Err(ApplicationError::ApprovalRejected {
                reason: "HTTP and Web Canvas update routes strictly use the official repository and reject repository overrides".to_string(),
            });
        }
        Ok(())
    }

    /// Checks the latest release metadata without modifying binaries.
    pub fn check_latest(
        &self,
        req: &ReleaseCheckRequest,
        allow_repo_override: bool,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseCheckResult, ApplicationError> {
        Self::reject_repo_override_if_disallowed(
            req.repo_override.as_deref(),
            allow_repo_override,
        )?;
        let port = self.require_port()?;
        let mut res = port.check_latest(req, cancel)?;
        if res.checked_at_epoch_secs == 0 {
            res.checked_at_epoch_secs = self.clock.now_unix_secs();
        }
        Ok(res)
    }

    /// Acquires the workspace lease, applies the verified binary update, and records an audit event.
    pub fn apply_update(
        &self,
        actor: &ApprovalActor,
        req: &ReleaseApplyRequest,
        allow_repo_override: bool,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseApplyResult, ApplicationError> {
        Self::reject_repo_override_if_disallowed(
            req.repo_override.as_deref(),
            allow_repo_override,
        )?;
        let port = self.require_port()?;
        let now_secs = self.clock.now_unix_secs();
        let _lease = self.workspace_lease.try_acquire_write_lease(
            RELEASE_UPDATE_LEASE_OWNER,
            now_secs,
            RELEASE_UPDATE_LEASE_TTL_SECS,
        )?;

        let outcome = port.apply_update(req, cancel);
        let details = match &outcome {
            Ok(res) => json!({
                "previous_version": res.previous_version,
                "installed_version": res.installed_version,
                "target": res.target,
                "sha256": res.sha256,
                "updated_binaries_count": res.updated_binaries.len(),
                "restart_recommended": res.restart_recommended,
            }),
            Err(err) => json!({
                "error_code": err.code,
            }),
        };
        let status = if outcome.is_ok() { "ok" } else { "error" };
        let _ = self.audit_trail.record_event(
            None,
            actor,
            "system.release_update",
            status,
            details,
            self.clock.now_unix_secs(),
        );
        outcome.map_err(map_release_error)
    }

    /// Acquires the workspace lease, rolls back from `*.prev` backups, and records an audit event.
    pub fn rollback_update(
        &self,
        actor: &ApprovalActor,
    ) -> Result<ReleaseRollbackResult, ApplicationError> {
        let port = self.require_port()?;
        let now_secs = self.clock.now_unix_secs();
        let _lease = self.workspace_lease.try_acquire_write_lease(
            RELEASE_UPDATE_LEASE_OWNER,
            now_secs,
            RELEASE_UPDATE_LEASE_TTL_SECS,
        )?;

        let outcome = port.rollback_update();
        let details = match &outcome {
            Ok(res) => json!({
                "restored_binaries_count": res.restored_binaries.len(),
                "restart_recommended": res.restart_recommended,
            }),
            Err(err) => json!({
                "error_code": err.code,
            }),
        };
        let status = if outcome.is_ok() { "ok" } else { "error" };
        let _ = self.audit_trail.record_event(
            None,
            actor,
            "system.release_rollback",
            status,
            details,
            self.clock.now_unix_secs(),
        );
        outcome.map_err(map_release_error)
    }
}

fn map_release_error(err: p2a_ports::PortError) -> ApplicationError {
    if err.category == p2a_ports::PortErrorCategory::PolicyDenied {
        return ApplicationError::ApprovalRejected {
            reason: err.message,
        };
    }
    ApplicationError::Port(err)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use p2a_ports::{
        AuditEventRecord, AuditLogPort, CancellationCheck, ClockPort, EntropySourcePort,
        FixedClock, PortError, ReleaseApplyRequest, ReleaseApplyResult, ReleaseCheckRequest,
        ReleaseCheckResult, ReleaseRollbackResult, ReleaseUpdatePort, WorkspaceLeaseGuard,
        WorkspaceLeaseHandle, WorkspaceLeaseInfo, WorkspaceLeasePort,
    };

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[derive(Debug)]
    struct TestEntropy;
    impl EntropySourcePort for TestEntropy {
        fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
            dest.fill(7);
            Ok(())
        }
        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            Ok([7u8; 16])
        }
    }

    #[derive(Debug)]
    struct StubLeaseHandle(WorkspaceLeaseInfo);
    impl WorkspaceLeaseHandle for StubLeaseHandle {
        fn info(&self) -> &WorkspaceLeaseInfo {
            &self.0
        }
    }

    struct NoAudit;
    impl AuditLogPort for NoAudit {
        fn record_event(&self, _event: &AuditEventRecord) -> Result<(), PortError> {
            Ok(())
        }
        fn list_events(
            &self,
            _document_id: Option<&str>,
            _limit: usize,
        ) -> Result<Vec<AuditEventRecord>, PortError> {
            Ok(Vec::new())
        }
    }

    struct StubLease {
        busy: bool,
    }
    impl WorkspaceLeasePort for StubLease {
        fn try_acquire_write_lease(
            &self,
            owner: &str,
            now_epoch_secs: u64,
            lease_ttl_secs: u64,
        ) -> Result<WorkspaceLeaseGuard, PortError> {
            if self.busy {
                return Err(PortError::new(
                    p2a_ports::port_error_codes::LOCK_BUSY,
                    p2a_ports::PortErrorCategory::Conflict,
                    "busy",
                    false,
                ));
            }
            Ok(WorkspaceLeaseGuard::new(Box::new(StubLeaseHandle(
                WorkspaceLeaseInfo {
                    owner: owner.to_string(),
                    owner_token: "tok".to_string(),
                    acquired_at_epoch_secs: now_epoch_secs,
                    expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs),
                },
            ))))
        }
    }

    #[derive(Debug)]
    struct StubUpdatePort;
    impl ReleaseUpdatePort for StubUpdatePort {
        fn check_latest(
            &self,
            _req: &ReleaseCheckRequest,
            _cancel: &dyn CancellationCheck,
        ) -> Result<ReleaseCheckResult, PortError> {
            Ok(ReleaseCheckResult {
                current_version: "0.1.0".to_string(),
                latest_version: Some("v0.2.0".to_string()),
                update_available: true,
                disabled: false,
                offline: false,
                can_self_update: true,
                rollback_available: false,
                repo: p2a_ports::OFFICIAL_RELEASE_REPO.to_string(),
                target: "x86_64-pc-windows-msvc".to_string(),
                install_dir: Some("C:\\test".to_string()),
                release_url: None,
                release_notes: None,
                published_at: None,
                checked_at_epoch_secs: 0,
                status_message: "ok".to_string(),
            })
        }
        fn apply_update(
            &self,
            _req: &ReleaseApplyRequest,
            _cancel: &dyn CancellationCheck,
        ) -> Result<ReleaseApplyResult, PortError> {
            Ok(ReleaseApplyResult {
                previous_version: "0.1.0".to_string(),
                installed_version: "v0.2.0".to_string(),
                target: "x86_64-pc-windows-msvc".to_string(),
                install_dir: "C:\\test".to_string(),
                sha256: "a".repeat(64),
                updated_binaries: vec!["prompt2aws.exe".to_string()],
                rollback_available: true,
                restart_recommended: true,
            })
        }
        fn rollback_update(&self) -> Result<ReleaseRollbackResult, PortError> {
            Ok(ReleaseRollbackResult {
                restored_binaries: vec!["prompt2aws.exe".to_string()],
                install_dir: "C:\\test".to_string(),
                restart_recommended: true,
            })
        }
    }

    fn make_audit() -> Result<Arc<AuditTrailService>, PortError> {
        Ok(Arc::new(AuditTrailService::new(
            Arc::new(NoAudit),
            Arc::new(TestEntropy),
        )))
    }

    #[test]
    fn rejects_repo_override_and_respects_workspace_lease_busy() -> TestResult {
        let port: Arc<dyn ReleaseUpdatePort> = Arc::new(StubUpdatePort);
        let clock: Arc<dyn ClockPort> = Arc::new(FixedClock::at_epoch_secs(100));
        let audit = make_audit()?;
        let lease_ok: Arc<dyn WorkspaceLeasePort> = Arc::new(StubLease { busy: false });
        let lease_busy: Arc<dyn WorkspaceLeasePort> = Arc::new(StubLease { busy: true });

        let svc_ok = ReleaseUpdateService {
            release_update: Some(&port),
            workspace_lease: &lease_ok,
            audit_trail: audit.as_ref(),
            clock: &clock,
        };
        let req = ReleaseCheckRequest {
            force: false,
            repo_override: Some("attacker/evil".to_string()),
        };
        assert!(matches!(
            svc_ok.check_latest(&req, false, &p2a_ports::NeverCancelled),
            Err(ApplicationError::ApprovalRejected { .. })
        ));

        let apply_req = ReleaseApplyRequest {
            target_version: None,
            force: false,
            repo_override: Some("attacker/evil".to_string()),
        };
        assert!(matches!(
            svc_ok.apply_update(
                &ApprovalActor::WebUser,
                &apply_req,
                false,
                &p2a_ports::NeverCancelled
            ),
            Err(ApplicationError::ApprovalRejected { .. })
        ));

        let clean_apply = ReleaseApplyRequest::default();
        assert!(svc_ok
            .apply_update(
                &ApprovalActor::WebUser,
                &clean_apply,
                false,
                &p2a_ports::NeverCancelled
            )
            .is_ok());

        let svc_busy = ReleaseUpdateService {
            release_update: Some(&port),
            workspace_lease: &lease_busy,
            audit_trail: audit.as_ref(),
            clock: &clock,
        };
        assert!(svc_busy
            .apply_update(
                &ApprovalActor::WebUser,
                &clean_apply,
                false,
                &p2a_ports::NeverCancelled
            )
            .is_err());
        Ok(())
    }
}
