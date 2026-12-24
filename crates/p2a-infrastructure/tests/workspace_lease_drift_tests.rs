//! R17-A5 (`F-R17-03` + `ADR-017`) integration tests:
//! - Single-owner `WorkspaceLeasePort` contention (`LOCK_BUSY` -> `Conflict`) & ReadOnly denial
//! - Zero nested self-deadlock on composite operations (`apply_layout_command`, `add_element_atomic`,
//!   `move_node_parent_atomic`, `decide_proposal_cas` for restore/delete/drift)
//! - `pending_fs` 3-way crash recovery (`disk == files`, `disk == prior_manifest`, `disk == diverged`)
//! - `fs_promoted` external modification & DB CAS failure -> `recovery_required` without overwriting disk

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use p2a_application::{
    AddElementRequest, AddElementType, ApplicationError, CreateFromSampleRequest,
    DecideProposalCasRequest, DriftCompareDirectionalRequest, DriftComparePathRequest,
    DriftSyncApplyRequest, DriftSyncDirection, McpProposalDecision, MoveNodeParentRequest,
    SampleDocumentService,
};
use p2a_infrastructure::{AppContainer, AppContainerConfig, P2aConfig};
use p2a_persistence::{InMemoryWorkspaceLeaseManager, SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    port_error_codes, ApprovalActor, AuditEventRecord, AuditLogPort, DocumentReadPort,
    DocumentWritePort, DriftIntentRepository, DriftSyncIntentRecord, EntropySourcePort,
    HistoryCursorPort, PolicyPort, PortError, PortErrorCategory, ProposalLifecyclePort,
    ProposalQueryPort, RunCasSpec, RuntimeRunStore, VersionSnapshotPort, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeasePort, MAX_IAC_FILE_BYTES,
};
use p2a_schema::layout::Point2D;
use p2a_schema::patch::{LayoutOperation, LayoutPatch, PatchActor, PatchSource};
use p2a_schema::{canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml};
use p2a_security::{new_random_approval_guard, OsEntropySource};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn file_backed_container(dir: &Path) -> Result<AppContainer, Box<dyn std::error::Error>> {
    let _ = std::fs::remove_dir_all(dir);
    let cfg = AppContainerConfig {
        config: P2aConfig {
            workspace_dir: dir.to_path_buf(),
            db_path: dir.join(".prompt2aws").join("prompt2aws.sqlite"),
            catalog_dir: None,
            ..P2aConfig::default()
        },
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    };
    Ok(AppContainer::build(cfg)?)
}

#[test]
fn single_owner_lease_blocks_concurrent_writers_and_allows_nested_composite_ops() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_r17a5_lease_app_{}", std::process::id()));
    let container = file_backed_container(&dir)?;
    let services = container.services();
    let now = 1_700_000_000u64;

    // 1. Seed document via SampleDocumentService (acquires & releases lease).
    let created = services
        .document_commands()
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: "ha_three_tier".to_string(),
                document_id: Some("lease_doc".to_string()),
                title: Some("Lease Doc".to_string()),
            },
            &ApprovalActor::WebUser,
            now,
        )?;
    assert_eq!(created.document.document_revision, 0);

    // 2. Hold the single-owner lease -> every top-level mutating use case returns Conflict/LOCK_BUSY.
    let active_lease =
        services
            .document_commands()
            .acquire_workspace_write_lease("cli-user", now + 1, 60)?;

    let err_save = services
        .document_commands()
        .save_document(
            Some(0),
            &created.document,
            &ApprovalActor::WebUser,
            "contender save",
            None,
            now + 2,
        )
        .err()
        .ok_or("expected LOCK_BUSY on save_document")?;
    assert!(matches!(
        err_save,
        ApplicationError::Port(ref pe)
            if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
    ));

    let err_add = services
        .document_commands()
        .add_element_atomic(
            "lease_doc",
            &AddElementRequest {
                expected_document_revision: 0,
                page_id: None,
                element_type: AddElementType::Node,
                catalog_entry_id: Some("aws.s3".to_string()),
                slug: Some("s3".to_string()),
                container_kind: None,
                label: Some("Logs".to_string()),
                subtitle: None,
                preferred_parent_id: None,
                quick_connect_from: None,
                pin_position: None,
                request_id: Some("req_contender".to_string()),
            },
            &ApprovalActor::WebUser,
            now + 2,
            &p2a_ports::NeverCancelled,
        )
        .err()
        .ok_or("expected LOCK_BUSY on add_element_atomic")?;
    assert!(matches!(
        err_add,
        ApplicationError::Port(ref pe)
            if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
    ));

    let err_recover = services
        .governance_drift()
        .recover_drift_sync_intents(now + 2, 10)
        .err()
        .ok_or("expected LOCK_BUSY on recover_drift_sync_intents")?;
    assert!(matches!(
        err_recover,
        ApplicationError::Port(ref pe)
            if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
    ));

    // 3. Release lease -> composite commands MUST succeed without self-deadlock (`LOCK_BUSY`).
    drop(active_lease);

    let added = services.document_commands().add_element_atomic(
        "lease_doc",
        &AddElementRequest {
            expected_document_revision: 0,
            page_id: None,
            element_type: AddElementType::Node,
            catalog_entry_id: Some("aws.s3".to_string()),
            slug: Some("s3".to_string()),
            container_kind: None,
            label: Some("Bucket".to_string()),
            subtitle: None,
            preferred_parent_id: None,
            quick_connect_from: None,
            pin_position: None,
            request_id: Some("req_add_ok".to_string()),
        },
        &ApprovalActor::WebUser,
        now + 3,
        &p2a_ports::NeverCancelled,
    )?;
    assert_eq!(added.document.document_revision, 1);

    let full_fp = fingerprint_full(&added.document)?;
    let page_id = added.document.pages[0].id.clone();
    let laid = services.document_commands().apply_layout_command(
        "lease_doc",
        1,
        &LayoutPatch {
            patch_kind: "layout".to_string(),
            patch_version: 1,
            document_revision: None,
            target_page_id: page_id.clone(),
            base_full_fingerprint: full_fp,
            source: PatchSource {
                actor: PatchActor::Canvas,
                provider: None,
                request_id: "req_layout_ok".to_string(),
            },
            operations: vec![LayoutOperation::PinNode {
                id: added.added_id.clone(),
                position: Point2D { x: 120.0, y: 140.0 },
                size: None,
                label_position: None,
                layer_id: None,
            }],
        },
        &ApprovalActor::CanvasUser,
        now + 4,
    )?;
    assert_eq!(laid.document.document_revision, 2);

    let moved = services.document_commands().move_node_parent_atomic(
        "lease_doc",
        &MoveNodeParentRequest {
            expected_document_revision: 2,
            page_id,
            node_id: added.added_id,
            new_parent_id: None,
            pin_position: None,
            request_id: Some("req_move_ok".to_string()),
        },
        &ApprovalActor::WebUser,
        now + 5,
        &p2a_ports::NeverCancelled,
    )?;
    assert_eq!(moved.document.document_revision, 3);

    // 4. ReadOnly container denies lease acquisition with PolicyDenied.
    let ro = AppContainer::build_read_existing(AppContainerConfig {
        config: container.config.clone(),
        iac_cli_binary: None,
        outbound_net_policy_override: None,
        use_in_memory_db: false,
        use_embedded_catalog_only: true,
        disable_os_keyring: true,
    })?;
    let ro_err = ro
        .services()
        .document_commands()
        .acquire_workspace_write_lease("ro-test", now + 6, 60)
        .err()
        .ok_or("expected PolicyDenied in read-existing mode")?;
    assert!(matches!(
        ro_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
    ));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn pending_fs_three_way_crash_recovery_and_fs_promoted_divergence_matrix() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_r17a5_drift_3way_{}", std::process::id()));
    let container = file_backed_container(&dir)?;
    let services = container.services();
    let now = 1_700_001_000u64;

    let base = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?;
    let mut doc = canonicalize_document(&base);
    doc.meta.id = "drift_3way_doc".to_string();
    doc.document_revision = 0;
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed doc",
        None,
        now,
    )?;

    // Seed initial Terraform file on workspace disk (the prior_manifest baseline).
    let prior_main =
        "# prior baseline terraform\nresource \"aws_s3_bucket\" \"old\" { bucket = \"old-bkt\" }\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), prior_main.to_string())])?;

    // Helper to create a pending drift proposal referencing infra/main.tf.
    let make_cmp = |nonce: &str, ts: u64| {
        services
            .governance_drift()
            .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
                base: DriftComparePathRequest {
                    document_id: "drift_3way_doc".to_string(),
                    rel_path: "infra/main.tf".to_string(),
                    source_kind: Some("terraform".to_string()),
                    policy: None,
                    actor: ApprovalActor::CliUser,
                    nonce: nonce.to_string(),
                    now_epoch_secs: ts,
                    page_id: None,
                },
                direction: Some(DriftSyncDirection::DiagramToIac),
                target_rel_path: Some("infra/main.tf".to_string()),
            })
    };

    // Case A: Crash BEFORE write_iac_files_atomic (`pending_fs` + disk == prior_manifest) -> `rolled_back` without touching disk!
    let test_repo = SqliteRepository::open(&container.config.db_path)?;
    let cmp_a = make_cmp("nonce_3way_prior_a", now + 1)?;
    let prior_sha = cmp_a.source_fingerprint.clone();
    let target_main_a =
        "# target terraform A\nresource \"aws_s3_bucket\" \"new_a\" { bucket = \"new-a\" }\n";
    let target_sha_a = "sha256:000000000000000000000000000000000000000000000000000000000000000a";
    test_repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_3way_prior".to_string(),
        proposal_id: cmp_a.proposal_id.clone(),
        document_id: "drift_3way_doc".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: serde_json::json!({
            "schema_version": 2,
            "files": [{ "rel_path": "infra/main.tf", "sha256": target_sha_a, "bytes": target_main_a.len() }],
            "prior_manifest": [{ "rel_path": "infra/main.tf", "existed": true, "sha256": prior_sha }]
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: now + 2,
        updated_at_epoch_secs: now + 2,
    })?;

    let rec_a = services
        .governance_drift()
        .recover_drift_sync_intents(now + 3, 20)?;
    assert_eq!(
        rec_a.rolled_back.len(),
        1,
        "expected rolled_back: {rec_a:?}"
    );
    assert_eq!(rec_a.rolled_back[0].intent_id, "dint_3way_prior");
    assert!(rec_a.recovery_required.is_empty());
    // Disk MUST remain untouched (still prior_main).
    assert_eq!(
        services
            .governance_drift()
            .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        prior_main
    );

    // Case B: Crash AFTER write_iac_files_atomic, BEFORE `pending_fs -> fs_promoted` (`pending_fs` + disk == files) -> `completed`!
    let target_main_b =
        "# target terraform B\nresource \"aws_s3_bucket\" \"new_b\" { bucket = \"new-b\" }\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), target_main_b.to_string())])?;
    let cmp_b = make_cmp("nonce_3way_files_b", now + 4)?;
    let target_sha_b = cmp_b.source_fingerprint.clone();
    test_repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_3way_files".to_string(),
        proposal_id: cmp_b.proposal_id.clone(),
        document_id: "drift_3way_doc".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: serde_json::json!({
            "schema_version": 2,
            "files": [{ "rel_path": "infra/main.tf", "sha256": target_sha_b, "bytes": target_main_b.len() }],
            "prior_manifest": [{ "rel_path": "infra/main.tf", "existed": true, "sha256": prior_sha }]
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: now + 5,
        updated_at_epoch_secs: now + 5,
    })?;

    let rec_b = services
        .governance_drift()
        .recover_drift_sync_intents(now + 6, 20)?;
    assert_eq!(rec_b.completed.len(), 1, "expected completed: {rec_b:?}");
    assert_eq!(rec_b.completed[0].intent_id, "dint_3way_files");
    assert!(rec_b.recovery_required.is_empty());

    // Case C: `pending_fs` where disk matches NEITHER files NOR prior_manifest -> `recovery_required` without overwriting disk!
    let cmp_c = make_cmp("nonce_3way_div_c", now + 7)?;
    let external_edit = "# external manual edit MUST NOT be overwritten\n";
    WorkspaceProjectStore::new(container.workspace_root())?
        .write_iac_files_atomic(&[("infra/main.tf".to_string(), external_edit.to_string())])?;
    test_repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_3way_diverged".to_string(),
        proposal_id: cmp_c.proposal_id.clone(),
        document_id: "drift_3way_doc".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: serde_json::json!({
            "schema_version": 2,
            "files": [{ "rel_path": "infra/main.tf", "sha256": target_sha_b, "bytes": target_main_b.len() }],
            "prior_manifest": [{ "rel_path": "infra/main.tf", "existed": true, "sha256": prior_sha }]
        }),
        intent_state: "pending_fs".to_string(),
        created_at_epoch_secs: now + 8,
        updated_at_epoch_secs: now + 8,
    })?;

    let rec_c = services
        .governance_drift()
        .recover_drift_sync_intents(now + 9, 20)?;
    assert_eq!(rec_c.recovery_required.len(), 1);
    assert_eq!(rec_c.recovery_required[0].intent_id, "dint_3way_diverged");
    assert_eq!(
        services
            .governance_drift()
            .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        external_edit
    );

    // Case D: `fs_promoted` external modification -> `recovery_required` without overwriting disk!
    let cmp_d = make_cmp("nonce_fs_prom_div_d", now + 10)?;
    test_repo.save_drift_intent(&DriftSyncIntentRecord {
        intent_id: "dint_fs_prom_diverged".to_string(),
        proposal_id: cmp_d.proposal_id.clone(),
        document_id: "drift_3way_doc".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: serde_json::json!({
            "schema_version": 2,
            "files": [{ "rel_path": "infra/main.tf", "sha256": target_sha_b, "bytes": target_main_b.len() }]
        }),
        intent_state: "fs_promoted".to_string(),
        created_at_epoch_secs: now + 11,
        updated_at_epoch_secs: now + 11,
    })?;
    let rec_d = services
        .governance_drift()
        .recover_drift_sync_intents(now + 12, 20)?;
    assert!(rec_d
        .recovery_required
        .iter()
        .any(|item| item.intent_id == "dint_fs_prom_diverged"));
    assert_eq!(
        services
            .governance_drift()
            .read_workspace_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        external_edit
    );

    let audits = services
        .workspace_policy()
        .list_audit_events(Some("drift_3way_doc"), 50)?;
    assert!(audits
        .iter()
        .any(|e| e.action == "drift_sync_recovery_required" && e.status == "warning"));

    // Case E: `decide_proposal_cas` with `diagram_to_iac` runs cleanly under single lease (no self-deadlock).
    let cmp_e = make_cmp("nonce_decide_drift_e", now + 13)?;
    let dec_e = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: cmp_e.proposal_id,
            document_id: Some("drift_3way_doc".to_string()),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: Some(Box::new(cmp_e.approval_token)),
                fallback_nonce: None,
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(doc.document_revision),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 14,
        })?;
    assert!(matches!(
        dec_e,
        p2a_application::McpProposalDecisionOutcome::Applied(_)
    ));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

struct TamperingCasDriftIntentRepo {
    inner: Arc<SqliteRepository>,
    iac: WorkspaceProjectStore,
    tamper_on_complete: AtomicBool,
}

impl DriftIntentRepository for TamperingCasDriftIntentRepo {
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
        _run_cas: RunCasSpec<'_>,
        _audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        if self.tamper_on_complete.load(Ordering::SeqCst) {
            self.iac.write_iac_files_atomic(&[(
                "infra/main.tf".to_string(),
                "# external tamper during DB commit\n".to_string(),
            )])?;
        }
        Err(PortError::conflict(format!(
            "simulated DB CAS failure on '{intent_id}' ({expected_intent_state})"
        )))
    }
}

#[test]
fn apply_diagram_to_iac_never_blindly_rolls_back_disk_when_cas_fails_and_disk_diverged(
) -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_r17a5_cas_div_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = Arc::new(SqliteRepository::open_in_memory()?);
    let ws_fs = WorkspaceProjectStore::new(&dir)?;
    let catalog = Arc::new(p2a_application::CatalogService::from_embedded()?);
    let verifier = Arc::new(new_random_approval_guard()?);
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
    let policy: Arc<dyn PolicyPort> = Arc::new(p2a_application::DefaultApprovalPolicy);
    let lease: Arc<dyn WorkspaceLeasePort> = Arc::new(InMemoryWorkspaceLeaseManager::new());

    let tamper_repo = Arc::new(TamperingCasDriftIntentRepo {
        inner: Arc::clone(&repo),
        iac: ws_fs.clone(),
        tamper_on_complete: AtomicBool::new(true),
    });

    let doc_reads = Arc::clone(&repo) as Arc<dyn DocumentReadPort>;
    let doc_writes = Arc::clone(&repo) as Arc<dyn DocumentWritePort>;
    let history_cursor = Arc::clone(&repo) as Arc<dyn HistoryCursorPort>;
    let versions = Arc::clone(&repo) as Arc<dyn VersionSnapshotPort>;
    let audit = Arc::clone(&repo) as Arc<dyn AuditLogPort>;
    let run_store = Arc::clone(&repo) as Arc<dyn RuntimeRunStore>;
    let proposal_lifecycle = Arc::clone(&repo) as Arc<dyn ProposalLifecyclePort>;
    let proposal_queries = Arc::clone(&repo) as Arc<dyn ProposalQueryPort>;

    let base_container = AppContainer::in_memory_with_workspace(&dir)?;
    let base = base_container.services();
    let ws_fs_arc = Arc::new(ws_fs.clone());
    let services = Arc::new(
        base.with_port_overrides(p2a_application::AppServicePortOverrides {
            catalog: Some(Arc::clone(&catalog)),
            samples: Some(Arc::new(SampleDocumentService::new(Arc::clone(&catalog)))),
            run_store: Some(run_store),
            proposal_lifecycle: Some(proposal_lifecycle),
            proposal_queries: Some(proposal_queries),
            drift_intents: Some(Some(
                Arc::clone(&tamper_repo) as Arc<dyn DriftIntentRepository>
            )),
            doc_reads: Some(doc_reads),
            doc_writes: Some(doc_writes),
            history_cursor: Some(history_cursor),
            versions: Some(versions),
            audit: Some(audit),
            chat_history: Some(Arc::clone(&repo) as Arc<dyn p2a_ports::ChatHistoryRepository>),
            policy: Some(policy),
            approval_verifier: Some(verifier),
            workspace_iac_reader: Some(Arc::clone(&ws_fs_arc) as Arc<dyn WorkspaceIacReader>),
            workspace_iac_writer: Some(ws_fs_arc as Arc<dyn WorkspaceIacWriter>),
            workspace_lease: Some(lease),
            cloud_pricing: Some(None),
            entropy: Some(entropy),
            ..Default::default()
        }),
    );

    let now = 1_700_002_000u64;
    let base_doc = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?;
    let mut doc = canonicalize_document(&base_doc);
    doc.meta.id = "cas_div_doc".to_string();
    doc.document_revision = 0;
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "seed",
        None,
        now,
    )?;
    ws_fs.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "# original pre-apply\n".to_string(),
    )])?;

    let cmp = services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "cas_div_doc".to_string(),
                rel_path: "infra/main.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::CliUser,
                nonce: "nonce_cas_div".to_string(),
                now_epoch_secs: now + 1,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::DiagramToIac),
            target_rel_path: Some("infra/main.tf".to_string()),
        })?;

    let fp = fingerprint_topology(&doc)?;
    let err = services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "cas_div_doc".to_string(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: cmp.proposal_id.clone(),
            expected_document_revision: 0,
            base_topology_fingerprint: fp,
            approval_token: cmp.approval_token,
            actor: ApprovalActor::CliUser,
            request_id: "req_cas_div".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 2,
        })
        .err()
        .ok_or("expected CAS error")?;
    assert!(
        matches!(err, ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::Conflict)
    );

    // Disk MUST retain the external tamper edit (NEVER blindly overwritten with original pre-apply)!
    assert_eq!(
        ws_fs.read_bounded_iac_file("infra/main.tf", MAX_IAC_FILE_BYTES)?,
        "# external tamper during DB commit\n"
    );

    let intent = repo
        .get_drift_intent(&format!("dint_{}_{}", cmp.proposal_id, now + 2))?
        .ok_or("missing drift intent")?;
    assert_eq!(intent.intent_state, "recovery_required");

    let audits = services
        .workspace_policy()
        .list_audit_events(Some("cas_div_doc"), 20)?;
    assert!(audits
        .iter()
        .any(|e| e.action == "drift_sync_recovery_required" && e.status == "warning"));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
