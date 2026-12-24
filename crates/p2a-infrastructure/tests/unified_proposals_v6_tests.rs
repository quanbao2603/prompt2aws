//! Comprehensive tests for 5-kind typed proposals, human-reviewer guard, CAS,
//! create-only sample/import, options-aware pricing, export option guards, and drift recovery.

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_application::{
    AppServicePorts, AppServices, ApplicationError, CanonicalExportFormat,
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateFromSampleRequest,
    CreateRestoreRequestProposal, CreateTypedMcpProposalRequest, DecideProposalCasRequest,
    DocumentExportRequest, DriftCompareDirectionalRequest, DriftComparePathRequest,
    DriftSyncApplyRequest, DriftSyncDirection, ExportArchitectureRequest, ExportFormat,
    McpProposalDecision, McpProposalDecisionOutcome, PricingEstimateOptions,
    PricingWhatIfNodeOverride, ProposalSubtype, SampleDocumentService,
};
use p2a_catalog::CatalogRegistry;
use p2a_persistence::{InMemoryWorkspaceLeaseManager, SqliteRepository, WorkspaceProjectStore};
use p2a_ports::{
    ApprovalActor, ApprovalTokenVerifierPort, AuditLogPort, CancellationCheck, CloudPricingPort,
    CloudTargetKind, DocumentReadPort, DocumentWritePort, DriftIntentRepository, EntropySourcePort,
    HistoryCursorPort, NeverCancelled, PolicyPort, PriceQuote, PriceQuoteRequest,
    ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort, RuntimeRunStore,
    VersionSnapshotPort, WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeasePort,
};
use p2a_schema::layout::ThemePreset;
use p2a_schema::{canonicalize_document, fingerprint_topology, parse_yaml, ArchitectureDocument};
use p2a_security::{new_random_approval_guard, OsEntropySource};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct StubOnlinePricing;
impl CloudPricingPort for StubOnlinePricing {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }
    fn can_price(&self) -> bool {
        true
    }
    fn quote_service<'a>(
        &'a self,
        _req: PriceQuoteRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<Option<PriceQuote>, p2a_ports::PortError>> {
        Box::pin(async { Ok(None) })
    }
}

type TestHarness = (
    Arc<AppServices>,
    Arc<SqliteRepository>,
    WorkspaceProjectStore,
);

fn build_test_app_services(
    ws_dir: &std::path::Path,
) -> Result<TestHarness, Box<dyn std::error::Error>> {
    let repo = Arc::new(SqliteRepository::open_in_memory()?);
    let ws_fs = WorkspaceProjectStore::new(ws_dir)?;
    let catalog = Arc::new(p2a_application::CatalogService::from_embedded()?);
    let verifier: Arc<dyn ApprovalTokenVerifierPort> = Arc::new(new_random_approval_guard()?);
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(OsEntropySource);
    let policy: Arc<dyn PolicyPort> = Arc::new(p2a_application::DefaultApprovalPolicy);
    let doc_reads: Arc<dyn DocumentReadPort> = Arc::clone(&repo) as Arc<dyn DocumentReadPort>;
    let doc_writes: Arc<dyn DocumentWritePort> = Arc::clone(&repo) as Arc<dyn DocumentWritePort>;
    let history_cursor: Arc<dyn HistoryCursorPort> =
        Arc::clone(&repo) as Arc<dyn HistoryCursorPort>;
    let versions: Arc<dyn VersionSnapshotPort> = Arc::clone(&repo) as Arc<dyn VersionSnapshotPort>;
    let audit: Arc<dyn AuditLogPort> = Arc::clone(&repo) as Arc<dyn AuditLogPort>;
    let run_store: Arc<dyn RuntimeRunStore> = Arc::clone(&repo) as Arc<dyn RuntimeRunStore>;
    let proposal_lifecycle: Arc<dyn ProposalLifecyclePort> =
        Arc::clone(&repo) as Arc<dyn ProposalLifecyclePort>;
    let proposal_queries: Arc<dyn ProposalQueryPort> =
        Arc::clone(&repo) as Arc<dyn ProposalQueryPort>;
    let drift_intents: Arc<dyn DriftIntentRepository> =
        Arc::clone(&repo) as Arc<dyn DriftIntentRepository>;
    let workspace_lease: Arc<dyn WorkspaceLeasePort> =
        Arc::new(InMemoryWorkspaceLeaseManager::new());
    let models = Arc::new(
        p2a_application::ModelProfileService::new(
            Arc::new(NoopModelStore),
            Arc::new(NoopModelStore),
            Arc::new(NoopAiFactory),
            Arc::new(NoopAiFactory),
            Arc::new(NoopAiProbe),
            Arc::new(NoopSecrets),
        )
        .with_workspace_lease(Arc::clone(&workspace_lease)),
    );
    let services = Arc::new(AppServices::from_ports(AppServicePorts {
        catalog: Arc::clone(&catalog),
        validator: Arc::new(p2a_application::ValidationService::new(Arc::clone(
            &catalog,
        ))),
        iac: Arc::new(p2a_application::IacService::new(Arc::clone(&catalog), None)),
        simulation: Arc::new(p2a_application::SimulationService::new(Arc::clone(
            &catalog,
        ))),
        governance: p2a_application::ArchitectureGovernanceService::new(),
        pricing: p2a_application::PricingService::new(),
        samples: Arc::new(SampleDocumentService::new(Arc::clone(&catalog))),
        models,
        run_store,
        proposal_lifecycle,
        proposal_queries,
        drift_intents: Some(drift_intents),
        doc_reads,
        doc_writes,
        history_cursor,
        versions,
        audit,
        chat_history: Arc::clone(&repo) as Arc<dyn p2a_ports::ChatHistoryRepository>,
        policy,
        approval_verifier: verifier,
        cloud_discovery_factory: Arc::new(NoopDiscoveryFactory),
        aws_profiles: Arc::new(NoopAwsProfiles),
        workspace_iac_reader: Arc::new(ws_fs.clone()) as Arc<dyn WorkspaceIacReader>,
        workspace_iac_writer: Arc::new(ws_fs.clone()) as Arc<dyn WorkspaceIacWriter>,
        workspace_lease,
        watermark: Some(Arc::clone(&repo) as Arc<dyn p2a_ports::WorkspaceWatermarkPort>),
        cloud_pricing: Some(Arc::new(StubOnlinePricing)),
        cloud_logs: None,
        cloud_governance: None,
        secret_reader: Arc::new(NoopSecrets),
        secret_writer: Arc::new(NoopSecrets),
        entropy,
    }));
    Ok((services, repo, ws_fs))
}

fn sample_doc(id: &str) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let (_, mut doc) = SampleDocumentService::parse_sample("ha_three_tier")?;
    doc.meta.id = id.to_string();
    Ok(canonicalize_document(&doc))
}

#[test]
fn five_kind_proposal_lifecycle_human_guard_cas_and_delete_receipt() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_app_v6_life_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (services, repo, _) = build_test_app_services(&dir)?;
    let now = 1_700_000_000u64;

    // 1. Pre-doc draft create via mcp_proposal (GeneratePreview) + mark_approved + MCP commit.
    let draft_doc = sample_doc("draft_v6_doc")?;
    let draft_fp = fingerprint_topology(&draft_doc)?;
    let agent = ApprovalActor::McpAgent {
        client: "claude".to_string(),
    };
    services
        .proposal_workflow()
        .create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
            proposal_id: "prop_draft_1".to_string(),
            document_id: "draft_v6_doc".to_string(),
            subtype: ProposalSubtype::GeneratePreview,
            is_pre_document_draft: true,
            base_document_revision: 0,
            base_topology_fingerprint: draft_fp.clone(),
            proposer_actor: agent.clone(),
            proposed_document: draft_doc.clone(),
            diff: serde_json::json!({ "patch_summary": "Create draft_v6_doc" }),
            approval_binding: None,
            engine_version: "mcp/2".to_string(),
            created_at_epoch_secs: now,
            ttl_secs: 900,
        })?;

    // Human-reviewer guard: McpAgent and AiAssistant MUST be rejected!
    let agent_decide = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: "prop_draft_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "n1".to_string(),
            },
            reviewer_actor: agent.clone(),
            expected_document_revision: None,
            expected_state_revision: None,
            now_epoch_secs: now + 1,
        });
    assert!(matches!(
        agent_decide,
        Err(ApplicationError::ApprovalRejected { .. })
    ));

    // Human marks approved -> CAS state_revision 0 -> 1.
    let marked = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: "prop_draft_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "n_human_1".to_string(),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 2,
        })?;
    assert!(matches!(
        marked,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));

    // Second reviewer racing on stale state_revision 0 MUST fail.
    let race = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: "prop_draft_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::Reject,
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: None,
            expected_state_revision: Some(0),
            now_epoch_secs: now + 3,
        });
    assert!(matches!(race, Err(ApplicationError::Conflict { .. })));

    // MCP commits human-approved pre-doc draft atomically -> creates doc at rev 0 + links FK.
    let committed = services
        .proposal_workflow()
        .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: "draft_v6_doc".to_string(),
            proposal_id: "prop_draft_1".to_string(),
            expected_document_revision: 0,
            actor: agent.clone(),
            approval_token_id: None,
            now_epoch_secs: now + 4,
        })?;
    assert_eq!(committed.document.document_revision, 0);

    // 2. Create-only sample collision fails with Conflict.
    let dup_sample = services.document_commands().create_from_sample_create_only(
        CreateFromSampleRequest {
            sample_id: "blank".to_string(),
            document_id: Some("draft_v6_doc".to_string()),
            title: None,
        },
        &ApprovalActor::CliUser,
        now + 5,
    );
    assert!(matches!(
        dup_sample,
        Err(ApplicationError::Port(pe)) if pe.category == p2a_ports::PortErrorCategory::Conflict
    ));

    // 3. Import/replace updates doc to rev 1, then restore_request restores v0 -> rev 2.
    let mut updated = committed.document.clone();
    updated.meta.title = "Updated Title".to_string();
    let (sum_r1, ver_r1, _) = services.document_commands().import_or_replace_document(
        updated,
        Some(0),
        &ApprovalActor::CliUser,
        "Update title",
        now + 6,
    )?;
    assert_eq!(sum_r1.document_revision, 1);

    // Agent overwrite via import_or_replace_document is rejected.
    let agent_ow = services.document_commands().import_or_replace_document(
        committed.document.clone(),
        Some(1),
        &agent,
        "Sneaky",
        now + 7,
    );
    assert!(matches!(
        agent_ow,
        Err(ApplicationError::ApprovalRejected { .. })
    ));

    services
        .proposal_workflow()
        .create_restore_request_proposal(CreateRestoreRequestProposal {
            proposal_id: "prop_restore_1".to_string(),
            document_id: "draft_v6_doc".to_string(),
            version_id: committed.version.version_id.clone(),
            expected_revision: 1,
            proposer_actor: agent.clone(),
            approval_binding: None,
            created_at_epoch_secs: now + 8,
            ttl_secs: 900,
        })?;
    let restore_preview = services
        .proposal_workflow()
        .preview_mcp_proposal_workspace(None, "prop_restore_1", now + 9)?;
    assert_eq!(restore_preview.preview_kind, "restore_snapshot");
    assert!(restore_preview.restore_info.is_some());

    let restore_res =
        services
            .proposal_workflow()
            .decide_proposal_cas(DecideProposalCasRequest {
                proposal_id: "prop_restore_1".to_string(),
                document_id: None,
                decision: McpProposalDecision::ApproveAndCommit {
                    approval_token: None,
                    fallback_nonce: Some("nonce_rest_1".to_string()),
                },
                reviewer_actor: ApprovalActor::WebUser,
                expected_document_revision: Some(1),
                expected_state_revision: None,
                now_epoch_secs: now + 10,
            })?;
    assert!(
        matches!(restore_res, McpProposalDecisionOutcome::Committed(c) if c.document.document_revision == 2)
    );
    let _ = ver_r1;

    // 4. Delete request: preview has NO proposed_document; commit deletes doc + preserves terminal receipt!
    services
        .proposal_workflow()
        .create_delete_request_proposal(CreateDeleteRequestProposal {
            proposal_id: "prop_delete_1".to_string(),
            document_id: "draft_v6_doc".to_string(),
            expected_revision: 2,
            proposer_actor: agent,
            approval_binding: None,
            created_at_epoch_secs: now + 11,
            ttl_secs: 900,
        })?;
    let del_preview = services
        .proposal_workflow()
        .preview_mcp_proposal_workspace(None, "prop_delete_1", now + 12)?;
    assert_eq!(del_preview.preview_kind, "delete_impact");
    assert!(del_preview.proposed_document.is_none());
    assert!(del_preview.delete_impact.is_some());

    let del_res = services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: "prop_delete_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("nonce_del_1".to_string()),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(2),
            expected_state_revision: None,
            now_epoch_secs: now + 13,
        })?;
    assert!(matches!(
        del_res,
        McpProposalDecisionOutcome::Applied(ref a) if a.status == "deleted"
    ));

    // After document deletion (cascade), terminal receipt is still readable (even past proposal TTL!).
    let receipt_summary = services.proposal_workflow().get_proposal_summary(
        "prop_delete_1",
        Some("draft_v6_doc"),
        now + 10_000,
    )?;
    assert_eq!(receipt_summary.status, "deleted");
    assert_eq!(receipt_summary.persisted_status, "deleted");
    let (paged, _) = services.proposal_workflow().list_proposals_paged(
        &ProposalQueryFilter {
            document_id: Some("draft_v6_doc".to_string()),
            include_terminal: true,
            include_receipts: true,
            limit: 20,
            ..Default::default()
        },
        now + 10_000,
    )?;
    assert!(paged.iter().any(|p| p.proposal_id == "prop_delete_1"
        && p.status == "deleted"
        && !p.is_pre_document_draft));
    let (raw_paged, _) = repo.query_proposals_paged(&ProposalQueryFilter {
        document_id: Some("draft_v6_doc".to_string()),
        include_terminal: true,
        include_receipts: true,
        limit: 20,
        ..Default::default()
    })?;
    assert!(raw_paged
        .iter()
        .any(|r| r.run_id == "prop_delete_1" && !r.is_pre_document_draft));

    // Direct delete_document_approved must reject MCP/AI agents before touching docs.
    let agent_del = services.document_commands().delete_document_approved(
        0,
        "draft_v6_doc",
        &ApprovalActor::McpAgent {
            client: "claude".to_string(),
        },
        None,
        now + 14,
    );
    assert!(matches!(
        agent_del,
        Err(ApplicationError::ApprovalRejected { .. })
    ));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn drift_sync_multi_file_bundle_stale_source_and_crash_recovery() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_app_v6_drift_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (services, repo, ws_fs) = build_test_app_services(&dir)?;
    let now = 1_700_000_000u64;

    services
        .document_commands()
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id: "ha_three_tier".to_string(),
                document_id: Some("drift_doc".to_string()),
                title: None,
            },
            &ApprovalActor::CliUser,
            now,
        )?;
    ws_fs.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "resource \"aws_s3_bucket\" \"b\" {}\n".to_string(),
    )])?;

    let compared = services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "drift_doc".to_string(),
                rel_path: "infra/main.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::CliUser,
                nonce: "nonce_drift_dir_1".to_string(),
                now_epoch_secs: now + 1,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::DiagramToIac),
            target_rel_path: Some("infra/main.tf".to_string()),
        })?;

    // Substituting direction or target_rel_path MUST be rejected.
    let doc = services
        .document_queries()
        .get_document("drift_doc")?
        .ok_or("missing")?;
    let wrong_dir = services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "drift_doc".to_string(),
            direction: DriftSyncDirection::IacToDiagram,
            proposal_id: compared.proposal_id.clone(),
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: compared.base_topology_fingerprint.clone(),
            approval_token: compared.approval_token.clone(),
            actor: ApprovalActor::CliUser,
            request_id: "req_wrong_dir".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 2,
        });
    assert!(matches!(
        wrong_dir,
        Err(ApplicationError::ApprovalRejected { .. })
    ));

    // Apply diagram_to_iac writes full multi-file Terraform bundle into infra/.
    let applied = services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "drift_doc".to_string(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: compared.proposal_id.clone(),
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: compared.base_topology_fingerprint.clone(),
            approval_token: compared.approval_token,
            actor: ApprovalActor::CliUser,
            request_id: "req_ok_tf".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 3,
        })?;
    assert!(applied.written_rel_paths.len() > 1);
    assert!(applied
        .written_rel_paths
        .iter()
        .any(|p| p == "infra/main.tf"));
    assert!(applied
        .written_rel_paths
        .iter()
        .any(|p| p == "infra/variables.tf"));

    // Simulate crash recovery when a promoted intent remained in `fs_promoted`.
    let cmp2 = services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "drift_doc".to_string(),
                rel_path: "infra/main.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::CliUser,
                nonce: "nonce_drift_rec_2".to_string(),
                now_epoch_secs: now + 4,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::DiagramToIac),
            target_rel_path: Some("infra/main.tf".to_string()),
        })?;
    let live_main = services
        .governance_drift()
        .read_workspace_iac_file("infra/main.tf", 512 * 1024)?;
    let cmp2_rec = services
        .proposal_workflow()
        .get_proposal_record(&cmp2.proposal_id)?
        .ok_or("missing cmp2")?;
    let sha = cmp2_rec
        .artifact
        .get("source_fingerprint")
        .and_then(|v| v.as_str())
        .ok_or("missing source_fingerprint")?
        .to_string();
    repo.save_drift_intent(&p2a_ports::DriftSyncIntentRecord {
        intent_id: "dint_crash_1".to_string(),
        proposal_id: cmp2.proposal_id.clone(),
        document_id: "drift_doc".to_string(),
        direction: "diagram_to_iac".to_string(),
        target_rel_path: "infra/main.tf".to_string(),
        expected_state_revision: 0,
        bundle_manifest_json: serde_json::json!({
            "files": [{ "rel_path": "infra/main.tf", "sha256": sha, "bytes": live_main.len() }]
        }),
        intent_state: "fs_promoted".to_string(),
        created_at_epoch_secs: now + 5,
        updated_at_epoch_secs: now + 5,
    })?;
    let rec = services
        .governance_drift()
        .recover_drift_sync_intents(now + 6, 10)?;
    assert_eq!(rec.completed.len(), 1);
    assert_eq!(rec.completed[0].proposal_id, cmp2.proposal_id);

    // Source modified after preview -> DRIFT_SOURCE_STALE.
    let cmp3 = services
        .governance_drift()
        .compare_drift_directional_from_workspace_path(&DriftCompareDirectionalRequest {
            base: DriftComparePathRequest {
                document_id: "drift_doc".to_string(),
                rel_path: "infra/main.tf".to_string(),
                source_kind: Some("terraform".to_string()),
                policy: None,
                actor: ApprovalActor::CliUser,
                nonce: "nonce_drift_stale_3".to_string(),
                now_epoch_secs: now + 7,
                page_id: None,
            },
            direction: Some(DriftSyncDirection::IacToDiagram),
            target_rel_path: Some("infra/main.tf".to_string()),
        })?;
    ws_fs.write_iac_files_atomic(&[(
        "infra/main.tf".to_string(),
        "# modified externally\n".to_string(),
    )])?;
    let stale_err = services
        .governance_drift()
        .apply_drift_sync(&DriftSyncApplyRequest {
            document_id: "drift_doc".to_string(),
            direction: DriftSyncDirection::IacToDiagram,
            proposal_id: cmp3.proposal_id,
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: cmp3.base_topology_fingerprint,
            approval_token: cmp3.approval_token,
            actor: ApprovalActor::CliUser,
            request_id: "req_stale".to_string(),
            target_rel_path: Some("infra/main.tf".to_string()),
            now_epoch_secs: now + 8,
        });
    assert!(matches!(
        stale_err,
        Err(ApplicationError::Conflict {
            code: "DRIFT_SOURCE_STALE",
            ..
        })
    ));

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn pricing_options_delta_online_capability_and_export_option_guards() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_app_v6_opts_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (services, _, _) = build_test_app_services(&dir)?;

    let before = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?;
    let after = before.clone();
    if let Some(n) = after.pages[0].topology.nodes.first() {
        let mut ov = BTreeMap::new();
        ov.insert(
            n.id.clone(),
            PricingWhatIfNodeOverride {
                sku: Some("m6i.xlarge".to_string()),
                quantity: Some(2.0),
            },
        );
        let delta = services
            .cloud_pricing()
            .compute_pricing_delta_with_options(
                &before,
                &after,
                &PricingEstimateOptions {
                    region: Some("eu-west-1".to_string()),
                    page_id: Some(before.pages[0].id.clone()),
                    what_if_overrides: ov.clone(),
                    ..Default::default()
                },
            )?;
        assert_eq!(delta.delta_monthly_usd, 0.0);
        assert_eq!(delta.before_estimate.region, "eu-west-1");

        // Zero-baseline does not fabricate 100%.
        let mut empty_doc = sample_doc("empty_price")?;
        empty_doc.pages[0].topology.nodes.clear();
        empty_doc.pages[0].topology.containers.clear();
        empty_doc.pages[0].topology.edges.clear();
        let zero_delta = services
            .cloud_pricing()
            .compute_pricing_delta_with_options(
                &empty_doc,
                &after,
                &PricingEstimateOptions::default(),
            )?;
        assert_eq!(zero_delta.before_estimate.total_monthly_usd_min, 0.0);
        assert_eq!(zero_delta.percentage_delta, 0.0);

        // Online pricing unlocks --page / --what-if (Wave P2); it must NEVER reject with
        // NotSupported. When compiled with aws-live it returns Poll::Pending (async I/O);
        // without aws-live it returns CapabilityDisabled.
        use std::future::Future as _;
        let opts = PricingEstimateOptions {
            page_id: Some(before.pages[0].id.clone()),
            what_if_overrides: BTreeMap::new(),
            region: None,
            ..Default::default()
        };
        let pricing_facade = services.cloud_pricing();
        let rt =
            std::pin::pin!(pricing_facade.estimate_online_cost(&before, &opts, &NeverCancelled));
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match rt.poll(&mut cx) {
            std::task::Poll::Ready(res) => assert!(
                !matches!(
                    res,
                    Err(ApplicationError::Port(pe))
                        if pe.category == p2a_ports::PortErrorCategory::NotSupported
                ),
                "online pricing must unlock --page/--what-if (never NotSupported)"
            ),
            std::task::Poll::Pending => {
                // Async live AWS pricing in progress (expected under `--features aws-live`).
            }
        }
    }

    // Export guards: DrawioMultipage rejects non-default theme; non-PNG rejects scale != 1.0.
    let bad_theme = services.render_export().export_document(
        &before,
        &DocumentExportRequest {
            format: CanonicalExportFormat::DrawioMultipage,
            theme: ThemePreset::Dark,
            strict_aws: false,
            block_on_errors: false,
            ..Default::default()
        },
        &NeverCancelled,
    );
    assert!(matches!(
        bad_theme,
        Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            ..
        })
    ));

    let bad_doc_scale = services.render_export().export_document_with_scale(
        &before,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Yaml,
            ..Default::default()
        },
        2.0,
        &NeverCancelled,
    );
    assert!(matches!(
        bad_doc_scale,
        Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            ..
        })
    ));

    let bad_svg_scale = services.render_export().export_architecture_with_scale(
        &before,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        Some(2.0),
        &NeverCancelled,
    );
    assert!(matches!(
        bad_svg_scale,
        Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            ..
        })
    ));

    let _ = CatalogRegistry::from_embedded()?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

// Minimal no-op stubs for non-tested ports in build_test_app_services.
struct NoopModelStore;
impl p2a_ports::ModelProfileRepository for NoopModelStore {
    fn list_profiles(&self) -> Result<Vec<p2a_ports::SessionModelProfile>, p2a_ports::PortError> {
        Ok(Vec::new())
    }
    fn save_profile_with_clear(
        &self,
        _p: p2a_ports::SessionModelProfile,
        _k: Option<&p2a_ports::SecretString>,
        _clear_api_key: bool,
    ) -> Result<p2a_ports::SessionModelProfile, p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
    fn delete_profile(&self, _id: &str) -> Result<(), p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
    fn get_profile_with_secret(
        &self,
        _id: &str,
    ) -> Result<
        Option<(
            p2a_ports::SessionModelProfile,
            Option<p2a_ports::SecretString>,
        )>,
        p2a_ports::PortError,
    > {
        Ok(None)
    }
    fn persistent_storage_mode(&self) -> p2a_ports::ModelStorageMode {
        p2a_ports::ModelStorageMode::Memory
    }
}
impl p2a_ports::SessionByokStore for NoopModelStore {
    fn get_session_provider_secret(
        &self,
        _provider: &str,
    ) -> Result<Option<p2a_ports::SecretString>, p2a_ports::PortError> {
        Ok(None)
    }
    fn set_session_provider_secret(
        &self,
        _provider: &str,
        _k: Option<&p2a_ports::SecretString>,
    ) -> Result<(), p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
    fn delete_session_provider_secret(&self, _provider: &str) -> Result<(), p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, p2a_ports::PortError> {
        Ok(None)
    }
    fn set_openai_compatible_base_url(&self, _u: Option<&str>) -> Result<(), p2a_ports::PortError> {
        Ok(())
    }
}
struct NoopAiFactory;
impl p2a_ports::AiProviderFactoryPort for NoopAiFactory {
    fn build_provider(
        &self,
        _req: &p2a_ports::AiProviderBuildRequest,
    ) -> Result<Arc<dyn p2a_ports::AiProviderPort>, p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
}
impl p2a_ports::EndpointUrlValidatorPort for NoopAiFactory {
    fn normalize_and_validate_endpoint(
        &self,
        _protocol: &str,
        endpoint: &str,
    ) -> Result<String, p2a_ports::PortError> {
        Ok(endpoint.to_string())
    }
}
struct NoopAiProbe;
impl p2a_ports::AiProviderProbePort for NoopAiProbe {
    fn probe_provider<'a>(
        &'a self,
        _req: p2a_ports::AiProbeRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<p2a_ports::AiProbeResponse, p2a_ports::PortError>> {
        Box::pin(async { Err(p2a_ports::PortError::not_supported("noop")) })
    }
}
struct NoopSecrets;
impl p2a_ports::SecretReader for NoopSecrets {
    fn get_secret(
        &self,
        _key: &p2a_ports::SecretKey,
    ) -> Result<Option<p2a_ports::SecretString>, p2a_ports::PortError> {
        Ok(None)
    }
}
impl p2a_ports::SecretWriter for NoopSecrets {
    fn set_secret(
        &self,
        _key: &p2a_ports::SecretKey,
        _value: &p2a_ports::SecretString,
    ) -> Result<(), p2a_ports::PortError> {
        Ok(())
    }
    fn delete_secret(&self, _key: &p2a_ports::SecretKey) -> Result<(), p2a_ports::PortError> {
        Ok(())
    }
}
struct NoopDiscoveryFactory;
impl p2a_ports::CloudDiscoveryFactoryPort for NoopDiscoveryFactory {
    fn build_discovery(
        &self,
        _req: &p2a_ports::CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn p2a_ports::CloudDiscoveryPort>, p2a_ports::PortError> {
        Err(p2a_ports::PortError::not_supported("noop"))
    }
    fn supported_targets(&self) -> Vec<p2a_ports::CloudDiscoveryTargetInfo> {
        Vec::new()
    }
}
struct NoopAwsProfiles;
impl p2a_ports::cloud::AwsProfileDiscoveryPort for NoopAwsProfiles {
    fn list_available_profiles(&self) -> p2a_ports::cloud::AvailableAwsProfiles {
        p2a_ports::cloud::AvailableAwsProfiles {
            names: Vec::new(),
            source: "unavailable".to_string(),
            redacted_status: "missing".to_string(),
        }
    }
}
