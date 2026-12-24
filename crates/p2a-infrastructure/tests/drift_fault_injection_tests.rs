//! Milestone R17-C4: Drift-sync & multi-container fault-injection tests for `p2a-infrastructure`.
//!
//! Covers:
//! 1. Crash at `pending_fs` before disk write (`disk == prior_manifest`) -> `rolled_back` without touching disk
//! 2. Crash at `pending_fs` after disk write (`disk == files`) -> idempotent reconciliation to `completed`
//! 3. Crash at `pending_fs` with external disk divergence (`disk != files && disk != prior_manifest`) -> `recovery_required` without overwriting disk
//! 4. Crash at `fs_promoted` with matching disk & revision -> idempotent CAS completion (`completed`)
//! 5. Crash at `fs_promoted` with external disk modification OR CAS `state_revision` conflict -> `recovery_required` + redacted audit warning + disk never overwritten
//! 6. Concurrent multi-thread writer race across two `AppContainer` instances sharing the same workspace -> winner succeeds, contender receives `LOCK_BUSY` / `Conflict`, zero DB/IaC corruption

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Barrier};
use std::thread;
use std::time::Duration;

use p2a_application::{
    AppServicePortOverrides, AppServices, ApplicationError, DriftCompareDirectionalRequest,
    DriftComparePathOutcome, DriftComparePathRequest, DriftRecoveryOutcome, DriftSyncApplyRequest,
    DriftSyncDirection,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_persistence::{SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    port_error_codes, ApprovalActor, ApprovalTokenVerifierPort, AuditEventRecord, AuditLogPort,
    DocumentReadPort, DocumentWritePort, DriftIntentRepository, DriftSyncIntentRecord,
    EntropySourcePort, HistoryCursorPort, PolicyPort, PortError, PortErrorCategory,
    ProposalLifecyclePort, ProposalQueryPort, RunCasSpec, RunStateCasUpdate, RuntimeRunStore,
    VersionSnapshotPort, WorkspaceIacFileEntry, WorkspaceIacReader, WorkspaceIacWriter,
    WorkspaceLeasePort, MAX_IAC_FILE_BYTES,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, parse_yaml, ArchitectureDocument};
use p2a_security::{load_or_create_workspace_approval_guard, OsEntropySource};
use serde_json::json;

type TestResult = Result<(), Box<dyn Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!(
        "p2a_r17c4_drift_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn file_backed_config(workspace_dir: &Path) -> AppContainerConfig {
    AppContainerConfig {
        config: P2aConfig {
            workspace_dir: workspace_dir.to_path_buf(),
            db_path: workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite"),
            catalog_dir: None,
            ..P2aConfig::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    }
}

fn seed_doc(
    services: &AppServices,
    doc_id: &str,
    now: u64,
) -> Result<ArchitectureDocument, Box<dyn Error>> {
    let mut doc = canonicalize_document(&parse_yaml(GOLDEN_AWS)?);
    doc.meta.id = doc_id.to_string();
    doc.document_revision = 0;
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed doc",
        None,
        now,
    )?;
    Ok(doc)
}

fn make_diagram_to_iac_proposal(
    services: &AppServices,
    doc_id: &str,
    rel_path: &str,
    nonce: &str,
    now: u64,
) -> Result<DriftComparePathOutcome, Box<dyn Error>> {
    Ok(services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: doc_id.to_string(),
                rel_path: rel_path.to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::CliUser,
                nonce: nonce.to_string(),
                now_epoch_secs: now,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::DiagramToIac),
            target_rel_path: Some(rel_path.to_string()),
        })?)
}

fn sha256_via_compare(
    services: &AppServices,
    doc_id: &str,
    rel_path: &str,
    nonce: &str,
    now: u64,
) -> Result<String, Box<dyn Error>> {
    let cmp = make_diagram_to_iac_proposal(services, doc_id, rel_path, nonce, now)?;
    Ok(cmp.source_fingerprint)
}

/// Fault-injecting `DriftIntentRepository` wrapper simulating crashes at specific state
/// transitions (`pending_fs -> fs_promoted` or `complete_drift_intent_with_run_cas`).
struct FaultInjectingDriftIntentRepo {
    inner: Arc<SqliteRepository>,
    fail_on_promote: AtomicBool,
    fail_on_complete: AtomicBool,
    fail_with_secret_err: AtomicBool,
}

impl FaultInjectingDriftIntentRepo {
    fn new(inner: Arc<SqliteRepository>) -> Self {
        Self {
            inner,
            fail_on_promote: AtomicBool::new(false),
            fail_on_complete: AtomicBool::new(false),
            fail_with_secret_err: AtomicBool::new(false),
        }
    }
}

impl DriftIntentRepository for FaultInjectingDriftIntentRepo {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        self.inner.save_drift_intent(intent)
    }

    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        if self.fail_on_promote.load(Ordering::SeqCst)
            && expected_state == "pending_fs"
            && new_state == "fs_promoted"
        {
            return Err(PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!(
                    "simulated process crash after write_iac_files_atomic before fs_promoted ({intent_id})"
                ),
                false,
            ));
        }
        self.inner.update_drift_intent_state(
            intent_id,
            expected_state,
            new_state,
            updated_at_epoch_secs,
        )
    }

    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        self.inner.list_pending_drift_intents(limit)
    }

    fn get_drift_intent(
        &self,
        intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        self.inner.get_drift_intent(intent_id)
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        if self.fail_on_complete.load(Ordering::SeqCst) {
            let msg = if self.fail_with_secret_err.load(Ordering::SeqCst) {
                "simulated DB outage containing secret AKIAIOSFODNN7EXAMPLE sk-proj-secret1234567890abcdef".to_string()
            } else {
                format!(
                    "simulated DB crash after fs_promoted ({intent_id} / {expected_intent_state})"
                )
            };
            return Err(PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                msg,
                false,
            ));
        }
        self.inner.complete_drift_intent_with_run_cas(
            intent_id,
            expected_intent_state,
            run_cas,
            audit_event,
        )
    }
}

fn services_with_fault_intent_repo(
    container: &AppContainer,
    fault_repo: Arc<FaultInjectingDriftIntentRepo>,
) -> Result<Arc<AppServices>, Box<dyn Error>> {
    let base = container.services();
    let repo = Arc::clone(&fault_repo.inner);
    let state_dir = container
        .config
        .db_path
        .parent()
        .ok_or("missing db parent")?;
    let verifier: Arc<dyn ApprovalTokenVerifierPort> = Arc::new(
        load_or_create_workspace_approval_guard(&state_dir.join(".approval_hmac_key"))?,
    );
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
    let policy: Arc<dyn PolicyPort> = Arc::new(p2a_application::DefaultApprovalPolicy);
    let lease: Arc<dyn WorkspaceLeasePort> = Arc::new(
        p2a_persistence::FileWorkspaceLeaseManager::new(container.write_lock_path()),
    );
    let doc_reads = Arc::clone(&repo) as Arc<dyn DocumentReadPort>;
    let doc_writes = Arc::clone(&repo) as Arc<dyn DocumentWritePort>;
    let history_cursor = Arc::clone(&repo) as Arc<dyn HistoryCursorPort>;
    let versions = Arc::clone(&repo) as Arc<dyn VersionSnapshotPort>;
    let audit = Arc::clone(&repo) as Arc<dyn AuditLogPort>;
    let run_store = Arc::clone(&repo) as Arc<dyn RuntimeRunStore>;
    let proposal_lifecycle = Arc::clone(&repo) as Arc<dyn ProposalLifecyclePort>;
    let proposal_queries = Arc::clone(&repo) as Arc<dyn ProposalQueryPort>;
    let iac_arc = Arc::new(WorkspaceProjectStore::new(container.workspace_root())?);
    Ok(Arc::new(base.with_port_overrides(
        AppServicePortOverrides {
            run_store: Some(run_store),
            proposal_lifecycle: Some(proposal_lifecycle),
            proposal_queries: Some(proposal_queries),
            drift_intents: Some(Some(fault_repo as Arc<dyn DriftIntentRepository>)),
            doc_reads: Some(doc_reads),
            doc_writes: Some(doc_writes),
            history_cursor: Some(history_cursor),
            versions: Some(versions),
            audit: Some(audit),
            policy: Some(policy),
            approval_verifier: Some(verifier),
            workspace_iac_reader: Some(Arc::clone(&iac_arc) as Arc<dyn WorkspaceIacReader>),
            workspace_iac_writer: Some(iac_arc as Arc<dyn WorkspaceIacWriter>),
            workspace_lease: Some(lease),
            entropy: Some(entropy),
            ..Default::default()
        },
    )))
}

#[test]
fn crash_at_pending_fs_before_disk_write_marks_rolled_back_without_touching_disk() -> TestResult {
    let dir = unique_temp_dir("pending_before_write");
    let container = AppContainer::build(file_backed_config(&dir))?;
    let services = container.services();
    let now = 1_733_700_000u64;

    let _doc = seed_doc(&services, "doc_pending_prior", now)?;
    let prior_main = "# prior main tf\nresource \"aws_s3_bucket\" \"prior\" { bucket = \"p\" }\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), prior_main.to_string())])?;

    let cmp = make_diagram_to_iac_proposal(
        &services,
        "doc_pending_prior",
        "infra/main.tf",
        "nonce_prior_1",
        now + 1,
    )?;
    let prior_sha = cmp.source_fingerprint.clone();

    let repo = SqliteRepository::open(&container.config.db_path)?;
    repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_pending_before_disk".to_string(),
        proposal_id: cmp.proposal_id.clone(),
        document_id: "doc_pending_prior".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: json!({
            "schema_version": 2,
            "files": [
                {
                    "rel_path": "infra/main.tf",
                    "sha256": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
                    "bytes": 64
                },
                {
                    "rel_path": "infra/outputs.tf",
                    "sha256": "sha256:2222222222222222222222222222222222222222222222222222222222222222",
                    "bytes": 32
                }
            ],
            "prior_manifest": [
                { "rel_path": "infra/main.tf", "existed": true, "sha256": prior_sha },
                { "rel_path": "infra/outputs.tf", "existed": false, "sha256": null }
            ]
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: now + 2,
        updated_at_epoch_secs: now + 2,
    })?;

    let rec = services
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(rec.rolled_back.len(), 1, "expected rolled_back: {rec:?}");
    assert_eq!(rec.rolled_back[0].intent_id, "dint_pending_before_disk");
    assert!(rec.completed.is_empty());
    assert!(rec.recovery_required.is_empty());

    let intent = repo
        .get_drift_intent("dint_pending_before_disk")?
        .ok_or("missing recovered intent")?;
    assert_eq!(intent.intent_state, "rolled_back");
    assert!(repo.list_pending_drift_intents(20)?.is_empty());

    // Disk must remain untouched.
    assert_eq!(
        services
            .governance_drift()
            .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        prior_main
    );
    assert!(!dir.join("infra/outputs.tf").exists());

    let audits = services
        .workspace_policy()
        .list_audit_events(Some("doc_pending_prior"), 20)?;
    assert!(audits
        .iter()
        .any(|e| e.action == "drift_sync_recover" && e.status == "rolled_back"));

    // Second recovery call is an idempotent no-op.
    let rec2: DriftRecoveryOutcome = services
        .governance_drift()
        .recover_drift_sync_intents(now + 4, 20)?;
    assert!(rec2.completed.is_empty());
    assert!(rec2.rolled_back.is_empty());
    assert!(rec2.recovery_required.is_empty());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn crash_at_pending_fs_after_disk_write_reconciles_idempotently_to_completed() -> TestResult {
    let dir = unique_temp_dir("pending_after_write");
    let container = AppContainer::build(file_backed_config(&dir))?;
    let now = 1_733_701_000u64;

    let doc = seed_doc(&container.services(), "doc_pending_after", now)?;
    WorkspaceProjectStore::new(container.workspace_root())?.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "# prior baseline\n".to_string(),
    )])?;
    let cmp = make_diagram_to_iac_proposal(
        &container.services(),
        "doc_pending_after",
        "infra/main.tf",
        "nonce_after_1",
        now + 1,
    )?;

    // Inject a process crash immediately after `write_iac_files_atomic` promotes the real bundle,
    // before `pending_fs -> fs_promoted` can be persisted.
    let raw_repo = Arc::new(SqliteRepository::open(&container.config.db_path)?);
    let fault_repo = Arc::new(FaultInjectingDriftIntentRepo::new(Arc::clone(&raw_repo)));
    fault_repo.fail_on_promote.store(true, Ordering::SeqCst);
    let fault_services = services_with_fault_intent_repo(&container, Arc::clone(&fault_repo))?;

    let fp = fingerprint_topology(&doc)?;
    let apply_err = fault_services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "doc_pending_after".to_string(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: cmp.proposal_id.clone(),
            expected_document_revision: 0,
            base_topology_fingerprint: fp,
            approval_token: cmp.approval_token,
            actor: ApprovalActor::CliUser,
            request_id: "req_crash_pending_after".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 2,
        })
        .err()
        .ok_or("expected simulated crash after write_iac_files_atomic")?;
    assert!(matches!(
        apply_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::Internal
    ));

    let intent_id = format!("dint_{}_{}", cmp.proposal_id, now + 2);
    let crashed_intent = raw_repo
        .get_drift_intent(&intent_id)?
        .ok_or("missing crashed pending_fs intent")?;
    assert_eq!(crashed_intent.intent_state, "pending_fs");

    // Disable fault injection and recover via fresh container services.
    let rec = container
        .services()
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(rec.completed.len(), 1, "expected completed: {rec:?}");
    assert_eq!(rec.completed[0].intent_id, intent_id);
    assert!(rec.rolled_back.is_empty());
    assert!(rec.recovery_required.is_empty());

    let done_intent = raw_repo
        .get_drift_intent(&intent_id)?
        .ok_or("missing completed intent")?;
    assert_eq!(done_intent.intent_state, "completed");

    let prop = raw_repo
        .get_proposal(&cmp.proposal_id)?
        .ok_or("missing applied proposal")?;
    assert_eq!(prop.status, "applied");
    assert_eq!(prop.state_revision, 1);
    assert!(raw_repo.get_terminal_receipt(&cmp.proposal_id)?.is_some());

    // Second recovery invocation must be an idempotent no-op.
    let rec2 = container
        .services()
        .governance_drift()
        .recover_drift_sync_intents(now + 4, 20)?;
    assert!(rec2.completed.is_empty());
    assert!(rec2.rolled_back.is_empty());
    assert!(rec2.recovery_required.is_empty());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn crash_at_pending_fs_with_external_disk_divergence_marks_recovery_required_without_overwrite(
) -> TestResult {
    let dir = unique_temp_dir("pending_diverged");
    let container = AppContainer::build(file_backed_config(&dir))?;
    let services = container.services();
    let now = 1_733_702_000u64;

    let _doc = seed_doc(&services, "doc_pending_div", now)?;
    WorkspaceProjectStore::new(container.workspace_root())?.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "# prior content\n".to_string(),
    )])?;
    let cmp = make_diagram_to_iac_proposal(
        &services,
        "doc_pending_div",
        "infra/main.tf",
        "nonce_div_1",
        now + 1,
    )?;
    let prior_sha = cmp.source_fingerprint.clone();

    let external_edit = "# manual engineer hotfix - MUST NOT BE OVERWRITTEN\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), external_edit.to_string())])?;

    let repo = SqliteRepository::open(&container.config.db_path)?;
    repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_pending_diverged".to_string(),
        proposal_id: cmp.proposal_id,
        document_id: "doc_pending_div".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: json!({
            "schema_version": 2,
            "files": [{
                "rel_path": "infra/main.tf",
                "sha256": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "bytes": 50
            }],
            "prior_manifest": [{
                "rel_path": "infra/main.tf",
                "existed": true,
                "sha256": prior_sha
            }]
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: now + 2,
        updated_at_epoch_secs: now + 2,
    })?;

    let rec = services
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(rec.recovery_required.len(), 1);
    assert_eq!(rec.recovery_required[0].intent_id, "dint_pending_diverged");
    assert!(rec.completed.is_empty());
    assert!(rec.rolled_back.is_empty());

    let intent = repo
        .get_drift_intent("dint_pending_diverged")?
        .ok_or("missing recovery_required intent")?;
    assert_eq!(intent.intent_state, "recovery_required");

    // External disk edit MUST survive untouched.
    assert_eq!(
        services
            .governance_drift()
            .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        external_edit
    );
    let audits = services
        .workspace_policy()
        .list_audit_events(Some("doc_pending_div"), 20)?;
    assert!(audits
        .iter()
        .any(|e| e.action == "drift_sync_recovery_required" && e.status == "warning"));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn crash_at_fs_promoted_with_matching_disk_and_revision_completes_cas_idempotently() -> TestResult {
    let dir = unique_temp_dir("fs_promoted_ok");
    let container = AppContainer::build(file_backed_config(&dir))?;
    let now = 1_733_703_000u64;

    let doc = seed_doc(&container.services(), "doc_fs_prom_ok", now)?;
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), "# prior\n".to_string())])?;
    let cmp = make_diagram_to_iac_proposal(
        &container.services(),
        "doc_fs_prom_ok",
        "infra/main.tf",
        "nonce_prom_ok",
        now + 1,
    )?;

    // Inject DB crash at `complete_drift_intent_with_run_cas` AFTER `fs_promoted` is persisted.
    let raw_repo = Arc::new(SqliteRepository::open(&container.config.db_path)?);
    let fault_repo = Arc::new(FaultInjectingDriftIntentRepo::new(Arc::clone(&raw_repo)));
    fault_repo.fail_on_complete.store(true, Ordering::SeqCst);
    let fault_services = services_with_fault_intent_repo(&container, Arc::clone(&fault_repo))?;

    let fp = fingerprint_topology(&doc)?;
    let apply_err = fault_services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "doc_fs_prom_ok".to_string(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: cmp.proposal_id.clone(),
            expected_document_revision: 0,
            base_topology_fingerprint: fp,
            approval_token: cmp.approval_token,
            actor: ApprovalActor::CliUser,
            request_id: "req_crash_fs_promoted".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 2,
        })
        .err()
        .ok_or("expected simulated DB crash after fs_promoted")?;
    assert!(matches!(
        apply_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::Internal
    ));

    let intent_id = format!("dint_{}_{}", cmp.proposal_id, now + 2);
    let promoted_intent = raw_repo
        .get_drift_intent(&intent_id)?
        .ok_or("missing fs_promoted intent")?;
    assert_eq!(promoted_intent.intent_state, "fs_promoted");

    // Recovery completes CAS idempotently.
    let rec = container
        .services()
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(rec.completed.len(), 1);
    assert_eq!(rec.completed[0].intent_id, intent_id);
    assert!(rec.recovery_required.is_empty());

    let completed = raw_repo
        .get_drift_intent(&intent_id)?
        .ok_or("missing completed intent")?;
    assert_eq!(completed.intent_state, "completed");

    let prop = raw_repo
        .get_proposal(&cmp.proposal_id)?
        .ok_or("missing applied proposal")?;
    assert_eq!(prop.status, "applied");
    assert_eq!(prop.state_revision, 1);
    assert!(raw_repo.get_terminal_receipt(&cmp.proposal_id)?.is_some());

    // Second recovery call is an idempotent no-op.
    let rec2 = container
        .services()
        .governance_drift()
        .recover_drift_sync_intents(now + 4, 20)?;
    assert!(rec2.completed.is_empty());
    assert!(rec2.rolled_back.is_empty());
    assert!(rec2.recovery_required.is_empty());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn crash_at_fs_promoted_with_external_edit_or_cas_conflict_marks_recovery_required_redacted(
) -> TestResult {
    let dir = unique_temp_dir("fs_prom_conflict");
    let container = AppContainer::build(file_backed_config(&dir))?;
    let services = container.services();
    let now = 1_733_704_000u64;

    let _doc = seed_doc(&services, "doc_prom_faults", now)?;
    let repo = SqliteRepository::open(&container.config.db_path)?;

    // Sub-case A: `fs_promoted` with external disk modification -> `recovery_required` without overwrite.
    let promoted_body =
        "# promoted bundle v1\nresource \"aws_s3_bucket\" \"p\" { bucket = \"p\" }\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/sub_a.tf".to_string(), promoted_body.to_string())])?;
    let cmp_a = make_diagram_to_iac_proposal(
        &services,
        "doc_prom_faults",
        "infra/sub_a.tf",
        "nonce_prom_a",
        now + 1,
    )?;
    let promoted_sha = cmp_a.source_fingerprint.clone();

    let external_disk_edit = "# external operator change with secret AKIAIOSFODNN7EXAMPLE\n";
    WorkspaceProjectStore::new(container.workspace_root())?.write_iac_files_atomic(&[(
        "infra/sub_a.tf".to_string(),
        external_disk_edit.to_string(),
    )])?;

    repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_fs_prom_ext_edit".to_string(),
        proposal_id: cmp_a.proposal_id,
        document_id: "doc_prom_faults".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/sub_a.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: json!({
            "schema_version": 2,
            "files": [{
                "rel_path": "infra/sub_a.tf",
                "sha256": promoted_sha,
                "bytes": promoted_body.len()
            }]
        }),
        intent_state: "fs_promoted".to_string(),
        created_at_epoch_secs: now + 2,
        updated_at_epoch_secs: now + 2,
    })?;

    let rec_a = services
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(rec_a.recovery_required.len(), 1);
    assert_eq!(
        rec_a.recovery_required[0].intent_id,
        "dint_fs_prom_ext_edit"
    );
    assert_eq!(
        fs::read_to_string(dir.join("infra/sub_a.tf"))?,
        external_disk_edit,
        "external disk edits must NEVER be overwritten"
    );
    assert_eq!(
        repo.get_drift_intent("dint_fs_prom_ext_edit")?
            .ok_or("missing intent")?
            .intent_state,
        "recovery_required"
    );

    // Sub-case B: `fs_promoted` with matching disk, BUT CAS `state_revision` conflict in `runtime_runs`!
    let target_b =
        "# intact promoted file B\nresource \"aws_s3_bucket\" \"b\" { bucket = \"b\" }\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/sub_b.tf".to_string(), target_b.to_string())])?;
    let cmp_b = make_diagram_to_iac_proposal(
        &services,
        "doc_prom_faults",
        "infra/sub_b.tf",
        "nonce_prom_b",
        now + 4,
    )?;
    let sha_b = sha256_via_compare(
        &services,
        "doc_prom_faults",
        "infra/sub_b.tf",
        "nonce_sha_b",
        now + 4,
    )?;
    // Advance proposal `state_revision` from 0 -> 1 so `expected_state_revision = 0` conflicts!
    repo.transition_run_cas(RunStateCasUpdate {
        run_id: &cmp_b.proposal_id,
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "approved_by_human",
        updated_artifact: None,
        now_epoch_secs: now + 5,
        audit_event: None,
        terminal_receipt: None,
    })?;

    repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_fs_prom_cas_conflict".to_string(),
        proposal_id: cmp_b.proposal_id,
        document_id: "doc_prom_faults".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/sub_b.tf".to_string(),
        expected_state_revision: 0, // stale vs live state_revision=1!
        bundle_manifest_json: json!({
            "schema_version": 2,
            "files": [{
                "rel_path": "infra/sub_b.tf",
                "sha256": sha_b,
                "bytes": target_b.len()
            }]
        }),
        intent_state: "fs_promoted".to_string(),
        created_at_epoch_secs: now + 6,
        updated_at_epoch_secs: now + 6,
    })?;

    let rec_b = services
        .governance_drift()
        .recover_drift_sync_intents(now + 7, 20)?;
    assert!(rec_b
        .recovery_required
        .iter()
        .any(|i| i.intent_id == "dint_fs_prom_cas_conflict"));
    assert_eq!(
        repo.get_drift_intent("dint_fs_prom_cas_conflict")?
            .ok_or("missing cas conflict intent")?
            .intent_state,
        "recovery_required"
    );
    assert_eq!(
        fs::read_to_string(dir.join("infra/sub_b.tf"))?,
        target_b,
        "promoted disk file must NEVER be overwritten on CAS conflict"
    );

    // Sub-case C: Simulated DB outage carrying raw secrets -> redacted audit warning written.
    let raw_repo = Arc::new(SqliteRepository::open(&container.config.db_path)?);
    let fault_repo = Arc::new(FaultInjectingDriftIntentRepo::new(Arc::clone(&raw_repo)));
    fault_repo.fail_on_complete.store(true, Ordering::SeqCst);
    fault_repo
        .fail_with_secret_err
        .store(true, Ordering::SeqCst);
    let fault_services = services_with_fault_intent_repo(&container, Arc::clone(&fault_repo))?;

    let target_c = "# intact promoted file C\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/sub_c.tf".to_string(), target_c.to_string())])?;
    let cmp_c = make_diagram_to_iac_proposal(
        &services,
        "doc_prom_faults",
        "infra/sub_c.tf",
        "nonce_prom_c",
        now + 8,
    )?;
    raw_repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_fs_prom_secret_err".to_string(),
        proposal_id: cmp_c.proposal_id,
        document_id: "doc_prom_faults".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/sub_c.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: json!({
            "schema_version": 2,
            "files": [{
                "rel_path": "infra/sub_c.tf",
                "sha256": cmp_c.source_fingerprint,
                "bytes": target_c.len()
            }]
        }),
        intent_state: "fs_promoted".to_string(),
        created_at_epoch_secs: now + 9,
        updated_at_epoch_secs: now + 9,
    })?;

    let rec_c = fault_services
        .governance_drift()
        .recover_drift_sync_intents(now + 10, 20)?;
    assert!(rec_c
        .recovery_required
        .iter()
        .any(|i| i.intent_id == "dint_fs_prom_secret_err"));

    let audits = services
        .workspace_policy()
        .list_audit_events(Some("doc_prom_faults"), 50)?;
    let warning_audits: Vec<_> = audits
        .iter()
        .filter(|e| e.action == "drift_sync_recovery_required" && e.status == "warning")
        .collect();
    assert!(
        warning_audits.len() >= 3,
        "expected recovery_required audit warnings, got {}",
        warning_audits.len()
    );
    for evt in &warning_audits {
        let dumped = evt.details_redacted.to_string();
        assert!(!dumped.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!dumped.contains("sk-proj-secret1234567890"));
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// `WorkspaceIacReader + WorkspaceIacWriter` wrapper that pauses inside `write_iac_files_atomic` while the
/// caller holds the single-owner `.workspace_write.lock`, enabling deterministic cross-container
/// contention testing.
struct BarrierSignalingIacPort<W: WorkspaceIacReader + WorkspaceIacWriter> {
    inner: W,
    entered_tx: mpsc::Sender<()>,
    proceed_rx: std::sync::Mutex<mpsc::Receiver<()>>,
}

impl<W: WorkspaceIacReader + WorkspaceIacWriter> WorkspaceIacReader for BarrierSignalingIacPort<W> {
    fn list_iac_files(
        &self,
        max_files: usize,
        max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        self.inner.list_iac_files(max_files, max_depth)
    }

    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        self.inner.read_bounded_iac_file(rel_path, max_bytes)
    }
}

impl<W: WorkspaceIacReader + WorkspaceIacWriter> WorkspaceIacWriter for BarrierSignalingIacPort<W> {
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        let _ = self.entered_tx.send(());
        if let Ok(rx) = self.proceed_rx.lock() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        self.inner.write_iac_files_atomic(files)
    }
}

#[test]
fn concurrent_multi_thread_writer_race_across_two_app_containers_rejects_with_lock_busy(
) -> TestResult {
    let dir = unique_temp_dir("two_container_race");
    let container_a = AppContainer::build(file_backed_config(&dir))?;
    let container_b = AppContainer::build(file_backed_config(&dir))?;
    let now = 1_733_705_000u64;

    let doc = seed_doc(&container_a.services(), "doc_two_containers", now)?;
    WorkspaceProjectStore::new(container_a.workspace_root())?.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "# initial shared workspace tf\n".to_string(),
    )])?;
    let cmp_a = make_diagram_to_iac_proposal(
        &container_a.services(),
        "doc_two_containers",
        "infra/main.tf",
        "nonce_race_a",
        now + 1,
    )?;
    let cmp_b = make_diagram_to_iac_proposal(
        &container_b.services(),
        "doc_two_containers",
        "infra/main.tf",
        "nonce_race_b",
        now + 2,
    )?;

    // Part 1: Deterministic synchronized contention across two independent `AppContainer`s.
    let (entered_tx, entered_rx) = mpsc::channel();
    let (proceed_tx, proceed_rx) = mpsc::channel();
    let wrapped_iac = Arc::new(BarrierSignalingIacPort {
        inner: WorkspaceProjectStore::new(container_a.workspace_root())?,
        entered_tx,
        proceed_rx: std::sync::Mutex::new(proceed_rx),
    });
    let services_a_sync = Arc::new(container_a.services().with_port_overrides(
        AppServicePortOverrides {
            workspace_iac_reader: Some(Arc::clone(&wrapped_iac) as Arc<dyn WorkspaceIacReader>),
            workspace_iac_writer: Some(wrapped_iac as Arc<dyn WorkspaceIacWriter>),
            ..Default::default()
        },
    ));

    let fp = fingerprint_topology(&doc)?;
    let fp_a = fp.clone();
    let services_a_thread = Arc::clone(&services_a_sync);
    let handle_a = thread::spawn(move || {
        services_a_thread
            .governance_drift()
            .apply_drift_sync(&DriftSyncApplyRequest {
                document_id: "doc_two_containers".to_string(),
                direction: DriftSyncDirection::DiagramToIac,
                proposal_id: cmp_a.proposal_id,
                expected_document_revision: 0,
                base_topology_fingerprint: fp_a,
                approval_token: cmp_a.approval_token,
                actor: ApprovalActor::CliUser,
                request_id: "req_race_a".to_string(),
                target_rel_path: Some("infra/main.tf".to_string()),
                now_epoch_secs: now + 3,
            })
    });

    // Wait until Container A holds `.workspace_write.lock` inside `apply_drift_sync`.
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "Container A did not enter write_iac_files_atomic in time")?;
    assert!(container_a.write_lock_path().exists());

    // Container B contending via `apply_drift_sync` AND `save_document` MUST receive LOCK_BUSY / Conflict.
    let err_b_drift = container_b
        .services()
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "doc_two_containers".to_string(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: cmp_b.proposal_id,
            expected_document_revision: 0,
            base_topology_fingerprint: fp,
            approval_token: cmp_b.approval_token,
            actor: ApprovalActor::WebUser,
            request_id: "req_race_b".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 4,
        })
        .err()
        .ok_or("expected LOCK_BUSY on Container B apply_drift_sync")?;
    assert!(
        matches!(
            err_b_drift,
            ApplicationError::Port(ref pe)
                if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
        ),
        "unexpected error on Container B apply_drift_sync: {err_b_drift:?}"
    );

    let err_b_save = container_b
        .services()
        .document_commands()
        .save_document(
            Some(0),
            &doc,
            &ApprovalActor::WebUser,
            "contender save",
            None,
            now + 4,
        )
        .err()
        .ok_or("expected LOCK_BUSY on Container B save_document")?;
    assert!(
        matches!(
            err_b_save,
            ApplicationError::Port(ref pe)
                if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
        ),
        "unexpected error on Container B save_document: {err_b_save:?}"
    );

    // Unblock Container A and confirm it completes cleanly.
    let _ = proceed_tx.send(());
    let outcome_a = handle_a
        .join()
        .map_err(|_| "Container A writer thread panicked")??;
    assert!(!outcome_a.written_rel_paths.is_empty());
    assert!(!container_a.write_lock_path().exists());

    // Part 2: Un-mocked 4-thread concurrent `save_document` burst across Container A & Container B.
    let barrier = Arc::new(Barrier::new(4));
    let mut race_handles = Vec::with_capacity(4);
    for idx in 0..4usize {
        let svc = if idx % 2 == 0 {
            container_a.services()
        } else {
            container_b.services()
        };
        let b = Arc::clone(&barrier);
        let mut next_doc = doc.clone();
        next_doc.document_revision = 1;
        next_doc.meta.title = format!("Race Winner {idx}");
        race_handles.push(thread::spawn(move || -> Result<bool, String> {
            b.wait();
            match svc.document_commands().save_document(
                Some(0),
                &next_doc,
                &ApprovalActor::WebUser,
                &format!("race_{idx}"),
                None,
                now + 10 + idx as u64,
            ) {
                Ok(_) => Ok(true),
                Err(ApplicationError::Port(ref pe))
                    if pe.category == PortErrorCategory::Conflict =>
                {
                    Ok(false)
                }
                Err(ApplicationError::EditGateConflict { .. }) => Ok(false),
                Err(other) => Err(format!("unexpected non-conflict error in race: {other:?}")),
            }
        }));
    }
    let mut winners = 0usize;
    for h in race_handles {
        if h.join().map_err(|_| "race thread panicked")?? {
            winners += 1;
        }
    }
    assert_eq!(winners, 1, "exactly one thread must win rev 0 -> 1");

    // Verify DB & IaC files remain completely consistent and uncorrupted.
    let verify_repo = SqliteRepository::open(&container_a.config.db_path)?;
    verify_repo.verify_integrity()?;
    let final_doc = container_b
        .services()
        .document_queries()
        .get_document("doc_two_containers")?
        .ok_or("missing final document")?;
    assert_eq!(final_doc.document_revision, 1);
    let main_tf = container_b
        .services()
        .governance_drift()
        .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?;
    assert!(main_tf.contains("resource \""));

    drop(verify_repo);
    drop(container_a);
    drop(container_b);
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
