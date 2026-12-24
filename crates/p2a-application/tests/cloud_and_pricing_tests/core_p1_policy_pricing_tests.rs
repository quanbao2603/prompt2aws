//! Contract tests for `CORE-P1-5` shared budget policy, `CORE-P1-4` offline pricing
//! (expanded SKUs, multi-page aggregation, hierarchical container roll-up, live hash),
//! `C-P1-3` `IacService` `plugin_dir` pass-through, and `M-P1-2` `runtime_run_mcp.rs`
//! `PROPOSAL_ALREADY_COMMITTED` vs `APP_APPROVAL_REJECTED` + `approved_by_human` restore lookup.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use p2a_application::{
    effective_monthly_budget_usd, estimate_architecture_cost_offline, estimate_offline_for_page,
    evaluate_budget_against_pricing, intersect_mcp_policy_with_catalog,
    resolve_effective_monthly_budget_usd, ArchitectureGovernanceService, AuditSequenceCounter,
    BudgetEvaluationStatus, CatalogService, CommitHumanApprovedProposalRequest,
    CreateRestoreRequestProposal, CreateTypedMcpProposalRequest, DocumentLifecycleService,
    EstimateStatus, IacService, McpPolicyRequest, McpProposalDecision, PricingEstimateOptions,
    ProposalDecisionService, ProposalDispatchService, ProposalServiceConfig, ProposalSubtype,
    ReviewDocumentRequest, SaveDocumentRequest, ToolCapabilityDescriptor, ToolCatalogView,
    WorkspacePolicySpec, MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED,
};
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, CancellationCheck, DocumentHistoryCursor,
    DocumentReadPort, DocumentSummary, DocumentVersionRecord, DocumentVersionSummary,
    DocumentWritePort, EntropySourcePort, HistoryCursorPort, IacCliValidationOutcome,
    IacCliValidationRequest, IacCliValidatorPort, NeverCancelled, PolicyPort, PortError,
    ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort, ProposalRecord,
    ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord,
    RuntimeRunStore, RuntimeRunSyncSummary, VersionSnapshotPort,
};
use p2a_schema::{parse_yaml, ArchitectureDocument};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn lock_or_err<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, PortError> {
    m.lock().map_err(|_| {
        PortError::new(
            "TEST_LOCK",
            p2a_ports::PortErrorCategory::Internal,
            "mutex poisoned",
            false,
        )
    })
}

#[test]
fn core_p1_5_effective_budget_contract_and_policy_intersection() -> TestResult {
    // 1. Clamp fixtures: never allows request to widen policy ceiling.
    assert_eq!(
        effective_monthly_budget_usd(Some(100.0), Some(500.0)),
        Some(100.0)
    );
    assert_eq!(
        effective_monthly_budget_usd(Some(100.0), Some(50.0)),
        Some(50.0)
    );
    assert_eq!(effective_monthly_budget_usd(Some(100.0), None), Some(100.0));
    assert_eq!(effective_monthly_budget_usd(None, Some(50.0)), Some(50.0));
    assert_eq!(effective_monthly_budget_usd(None, None), None);
    assert_eq!(
        effective_monthly_budget_usd(Some(0.0), Some(50.0)),
        Some(0.0)
    );
    assert_eq!(
        effective_monthly_budget_usd(Some(50.0), Some(0.0)),
        Some(0.0)
    );

    // 2. Strict validation rejects NaN, Infinity, and negative values; 0.0 is valid.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.01] {
        assert!(resolve_effective_monthly_budget_usd(Some(bad), None).is_err());
        assert!(resolve_effective_monthly_budget_usd(None, Some(bad)).is_err());
    }
    assert_eq!(
        resolve_effective_monthly_budget_usd(Some(0.0), Some(25.0))?,
        Some(0.0)
    );

    // 3. `EffectiveMcpPolicy.governance_monthly_budget_usd` propagates from WorkspacePolicySpec.
    let catalog = ToolCatalogView::new(
        ["core"],
        ["full"],
        "full",
        vec![ToolCapabilityDescriptor {
            name: "inspect".to_string(),
            toolsets: ["core"].into_iter().map(str::to_string).collect(),
            profiles: Default::default(),
            mutates_workspace_or_db: false,
        }],
    );
    let policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 100.0\n",
        Some(&catalog),
    )?;
    let eff = intersect_mcp_policy_with_catalog(
        &McpPolicyRequest::unrestricted_for(&catalog),
        Some(&policy),
        &catalog,
    )?;
    assert_eq!(eff.governance_monthly_budget_usd, Some(100.0));
    assert!(!eff.monthly_budget_enforced);
    assert!(eff.monthly_budget_advisory_only);

    let zero_policy = WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: 0\n",
        Some(&catalog),
    )?;
    let eff_zero = intersect_mcp_policy_with_catalog(
        &McpPolicyRequest::unrestricted_for(&catalog),
        Some(&zero_policy),
        &catalog,
    )?;
    assert_eq!(eff_zero.governance_monthly_budget_usd, Some(0.0));

    assert!(WorkspacePolicySpec::parse_yaml_with_catalog(
        "schema_version: 1\ngovernance:\n  monthly_budget_usd: .inf\n",
        Some(&catalog),
    )
    .is_err());
    Ok(())
}

#[test]
fn core_p1_4_and_5_multipage_pricing_rollup_hash_and_governance_coverage() -> TestResult {
    // Expanded slugs + SKUs across 2 pages + shared S3 resource + nested VPC -> AZ -> Subnet hierarchy.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "mp_pricing", title: "Multi-Page Pricing" }
pages:
  - id: "p1"
    name: "App Page"
    topology:
      containers:
        - { id: "vpc_1", kind: "vpc", label: "VPC" }
        - { id: "az_1", kind: "az", label: "AZ-A", parent: "vpc_1" }
        - { id: "sub_1", kind: "private_subnet", label: "Priv Subnet", parent: "az_1" }
      nodes:
        - id: "ec2_grav"
          label: "Graviton App"
          parent: "sub_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2" }
          pricing: { sku: "t4g.medium", quantity: 2 }
        - id: "br_1"
          label: "Bedrock Inference"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
        - id: "shared_s3"
          label: "Shared Lake"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          aws_ref: { arn: "arn:aws:s3:::shared-lake", source: "manual" }
  - id: "p2"
    name: "Data Page"
    topology:
      nodes:
        - id: "shared_s3_ref"
          label: "Shared Lake Copy"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          aws_ref: { arn: "arn:aws:s3:::shared-lake", source: "manual" }
        - id: "sf_1"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sfn", kind: "service", slug: "aws-step-functions" }
        - id: "sm_1"
          label: "DB Secret"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sm", kind: "service", slug: "aws-secrets-manager" }
        - id: "gpu_1"
          label: "SageMaker GPU"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sagemaker", kind: "service", slug: "amazon-sagemaker" }
          pricing: { sku: "ml.g5.xlarge" }
"#,
    )?;

    let full_rep = estimate_architecture_cost_offline(&doc, Some("us-east-1"))?;
    let p1_rep = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            page_id: Some("p1".to_string()),
            ..Default::default()
        },
    )?;
    // All-page report aggregates p1 + p2 (6 unique nodes, shared_s3 deduplicated once!).
    assert_eq!(full_rep.line_items.len(), 6);
    assert!(full_rep.total_monthly_usd_est > p1_rep.total_monthly_usd_est);
    // Expected: 2*t4g.medium (49.0) + bedrock (45.0) + s3 (12.0) + step-functions (12.5) + secrets-manager (2.0) + ml.g5.xlarge (883.3) = 1003.8
    assert!((full_rep.total_monthly_usd_est - 1003.8).abs() < 0.05);
    assert!(full_rep.unpriced_node_ids.is_empty());
    assert!(full_rep.unknown_sku_node_ids.is_empty());

    // Hierarchical container roll-up: sub_1 (49.0) -> az_1 (49.0) -> vpc_1 (49.0 + 45.0 = 94.0).
    assert_eq!(
        full_rep.totals_by_container.get("sub_1").copied(),
        Some(49.0)
    );
    assert_eq!(
        full_rep.totals_by_container.get("az_1").copied(),
        Some(49.0)
    );
    assert_eq!(
        full_rep.totals_by_container.get("vpc_1").copied(),
        Some(94.0)
    );
    assert!(full_rep.price_table_hash.starts_with("sha256:"));
    assert_eq!(full_rep.price_table_hash.len(), 71);

    // Governance + shared budget evaluation on complete estimate: policy=100, request=500 -> effective=100 (Exceeded).
    let gov = ArchitectureGovernanceService::new();
    let bundle = gov.review_document_with_budget_policy(ReviewDocumentRequest {
        doc: &doc,
        policy_budget_usd: Some(100.0),
        request_budget_usd: Some(500.0),
        waivers: Vec::new(),
        now_epoch_secs: 1_700_000_000,
        strict_guardrails: true,
        include_not_applicable: false,
    })?;
    assert_eq!(
        bundle.budget_evaluation.effective_monthly_budget_usd,
        Some(100.0)
    );
    assert_eq!(
        bundle.budget_evaluation.estimate_status,
        EstimateStatus::Complete
    );
    assert_eq!(
        bundle.budget_evaluation.budget_evaluation,
        BudgetEvaluationStatus::Exceeded
    );
    assert!(bundle.budget_evaluation.monthly_budget_estimate_enforced);
    assert!(!bundle.budget_evaluation.monthly_budget_enforced);
    assert_eq!(
        bundle.budget_evaluation.monthly_budget_advisory_mode,
        MONTHLY_BUDGET_ADVISORY_MODE
    );
    const {
        assert!(!MONTHLY_BUDGET_ENFORCED);
    }
    assert!(bundle
        .review
        .findings
        .iter()
        .any(|f| f.rule_id == "COST-BUDGET-EXCEEDED-001" && !f.affected_ids.is_empty()));

    // Partial/Unknown pricing under budget MUST NEVER return UnderLimit or enforced=true.
    let partial_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "partial_doc", title: "Partial Doc" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "s3_ok"
          label: "Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "custom_unpriced"
          label: "Proprietary Appliance"
"#,
    )?;
    let partial_bundle = gov.review_document_with_budget_policy(ReviewDocumentRequest {
        doc: &partial_doc,
        policy_budget_usd: Some(500.0),
        request_budget_usd: None,
        waivers: Vec::new(),
        now_epoch_secs: 1_700_000_000,
        strict_guardrails: false,
        include_not_applicable: false,
    })?;
    assert_eq!(
        partial_bundle.budget_evaluation.estimate_status,
        EstimateStatus::Partial
    );
    assert_eq!(
        partial_bundle.budget_evaluation.budget_evaluation,
        BudgetEvaluationStatus::Unavailable
    );
    assert!(
        !partial_bundle
            .budget_evaluation
            .monthly_budget_estimate_enforced
    );

    // Pure unavailable pricing (0 priced nodes) -> Unavailable.
    let unavail_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "unavail_doc", title: "Unavail Doc" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "only_unknown"
          label: "Custom Box"
"#,
    )?;
    let unavail_rep = estimate_architecture_cost_offline(&unavail_doc, None)?;
    let unavail_eval = evaluate_budget_against_pricing(&unavail_rep, Some(500.0));
    assert_eq!(unavail_eval.estimate_status, EstimateStatus::Unavailable);
    assert_eq!(
        unavail_eval.budget_evaluation,
        BudgetEvaluationStatus::Unavailable
    );
    assert!(!unavail_eval.monthly_budget_estimate_enforced);

    Ok(())
}

#[test]
fn c_p1_3_iac_service_forwards_plugin_dir_to_sandbox_port() -> TestResult {
    struct CapturingIacPort(Mutex<Option<String>>);
    impl IacCliValidatorPort for CapturingIacPort {
        fn validate_hcl(
            &self,
            request: &IacCliValidationRequest,
            _cancel: &dyn CancellationCheck,
        ) -> Result<IacCliValidationOutcome, PortError> {
            *lock_or_err(&self.0)? = request.plugin_dir.clone();
            Ok(IacCliValidationOutcome {
                valid: true,
                exit_code: 0,
                stdout_redacted: "{\"valid\":true}".to_string(),
                stderr_redacted: String::new(),
                runner_version: "terraform/1.9.0".to_string(),
            })
        }
    }

    let catalog = Arc::new(CatalogService::from_embedded()?);
    let port = Arc::new(CapturingIacPort(Mutex::new(None)));
    let iac = IacService::new(catalog, Some(port.clone()));
    let mut files = BTreeMap::new();
    files.insert(
        "main.tf".to_string(),
        "resource \"aws_s3_bucket\" \"b\" { bucket = \"ok\" }".to_string(),
    );

    let res = iac.validate_hcl_with_sandbox_with_plugin_dir(
        &files,
        Some("  /opt/tf-plugins  "),
        None,
        &NeverCancelled,
    )?;
    assert!(res.cli.valid);
    assert_eq!(lock_or_err(&port.0)?.as_deref(), Some("/opt/tf-plugins"));
    Ok(())
}

#[test]
fn m_p1_2_distinguishes_already_committed_vs_rejected_and_executes_approved_restore_by_proposal_id(
) -> TestResult {
    #[derive(Default)]
    struct MemStore {
        docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
        versions: Mutex<BTreeMap<(String, String), p2a_ports::DocumentVersionSnapshot>>,
        runs: Mutex<BTreeMap<String, ProposalRecord>>,
        receipts: Mutex<BTreeMap<String, ProposalTerminalReceipt>>,
        audits: Mutex<Vec<AuditEventRecord>>,
    }
    impl MemStore {
        fn save_document_inner(
            &self,
            _exp: Option<u64>,
            doc: &ArchitectureDocument,
            updated_at: u64,
        ) -> Result<DocumentSummary, PortError> {
            lock_or_err(&self.docs)?.insert(doc.meta.id.clone(), doc.clone());
            Ok(DocumentSummary {
                id: doc.meta.id.clone(),
                title: doc.meta.title.clone(),
                schema_version: doc.schema_version,
                spec_revision: doc.spec_revision.clone(),
                document_revision: doc.document_revision,
                topology_fingerprint: p2a_schema::fingerprint_topology(doc).unwrap_or_default(),
                full_fingerprint: p2a_schema::fingerprint_full(doc).unwrap_or_default(),
                updated_at_epoch_secs: updated_at,
            })
        }
    }
    impl DocumentReadPort for MemStore {
        fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
            Ok(Vec::new())
        }
        fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
            Ok(lock_or_err(&self.docs)?.get(id).cloned())
        }
    }
    impl DocumentWritePort for MemStore {
        fn commit_atomic(
            &self,
            doc: &ArchitectureDocument,
            _exp: Option<u64>,
            ver: Option<&DocumentVersionRecord>,
            audit: Option<&AuditEventRecord>,
            run_cas: Option<RunCasSpec<'_>>,
        ) -> Result<DocumentSummary, PortError> {
            let summary =
                self.save_document_inner(None, doc, ver.map_or(1, |v| v.created_at_epoch_secs))?;
            if let Some(v) = ver {
                let vid = v.version_id.clone().unwrap_or_else(|| "v1".to_string());
                lock_or_err(&self.versions)?.insert(
                    (doc.meta.id.clone(), vid.clone()),
                    p2a_ports::DocumentVersionSnapshot {
                        meta: DocumentVersionSummary {
                            version_id: vid,
                            document_id: doc.meta.id.clone(),
                            document_revision: doc.document_revision,
                            parent_version_id: v.parent_version_id.clone(),
                            actor: v.actor.clone(),
                            summary: v.summary.clone(),
                            topology_fingerprint: summary.topology_fingerprint.clone(),
                            full_fingerprint: summary.full_fingerprint.clone(),
                            created_at_epoch_secs: v.created_at_epoch_secs,
                        },
                        document: doc.clone(),
                    },
                );
            }
            if let Some(a) = audit {
                lock_or_err(&self.audits)?.push(a.clone());
            }
            if let Some(cas) = run_cas {
                let mut runs = lock_or_err(&self.runs)?;
                let r = runs
                    .get_mut(cas.run_id)
                    .ok_or_else(|| PortError::not_found("missing run"))?;
                if r.status != cas.expected_status
                    || r.state_revision != cas.expected_state_revision
                {
                    return Err(PortError::conflict("CAS mismatch"));
                }
                r.status = cas.new_status.to_string();
                r.state_revision += 1;
                if let Some(rcpt) = cas.terminal_receipt {
                    lock_or_err(&self.receipts)?.insert(cas.run_id.to_string(), rcpt.clone());
                }
            }
            Ok(summary)
        }
        fn delete_document(&self, _exp: u64, id: &str) -> Result<(), PortError> {
            lock_or_err(&self.docs)?.remove(id);
            Ok(())
        }
        fn delete_document_with_receipt_atomic(
            &self,
            _exp: u64,
            id: &str,
            _audit: &AuditEventRecord,
            _cas: Option<RunCasSpec<'_>>,
            _rcpt: &ProposalTerminalReceipt,
        ) -> Result<(), PortError> {
            lock_or_err(&self.docs)?.remove(id);
            Ok(())
        }
    }
    impl HistoryCursorPort for MemStore {
        fn get_history_cursor(
            &self,
            _doc_id: &str,
        ) -> Result<Option<DocumentHistoryCursor>, PortError> {
            Ok(None)
        }
        fn apply_history_cursor_transition_atomic(
            &self,
            _doc: &ArchitectureDocument,
            _exp: u64,
            _cursor: &DocumentHistoryCursor,
            _a: &AuditEventRecord,
            _ts: u64,
        ) -> Result<DocumentSummary, PortError> {
            Err(PortError::not_supported("unused"))
        }
    }
    impl VersionSnapshotPort for MemStore {
        fn create_version(
            &self,
            doc: &ArchitectureDocument,
            p: Option<&str>,
            a: &str,
            s: &str,
            ts: u64,
        ) -> Result<DocumentVersionSummary, PortError> {
            let vid = format!("ver_{}", doc.document_revision);
            let meta = DocumentVersionSummary {
                version_id: vid.clone(),
                document_id: doc.meta.id.clone(),
                document_revision: doc.document_revision,
                parent_version_id: p.map(str::to_string),
                actor: a.to_string(),
                summary: s.to_string(),
                topology_fingerprint: p2a_schema::fingerprint_topology(doc).unwrap_or_default(),
                full_fingerprint: p2a_schema::fingerprint_full(doc).unwrap_or_default(),
                created_at_epoch_secs: ts,
            };
            lock_or_err(&self.versions)?.insert(
                (doc.meta.id.clone(), vid),
                p2a_ports::DocumentVersionSnapshot {
                    meta: meta.clone(),
                    document: doc.clone(),
                },
            );
            Ok(meta)
        }
        fn list_versions(&self, doc_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
            Ok(lock_or_err(&self.versions)?
                .iter()
                .filter(|((d, _), _)| d == doc_id)
                .map(|(_, v)| v.meta.clone())
                .collect())
        }
        fn get_version_snapshot(
            &self,
            doc_id: &str,
            vid: &str,
        ) -> Result<Option<p2a_ports::DocumentVersionSnapshot>, PortError> {
            Ok(lock_or_err(&self.versions)?
                .get(&(doc_id.to_string(), vid.to_string()))
                .cloned())
        }
    }
    impl AuditLogPort for MemStore {
        fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
            lock_or_err(&self.audits)?.push(event.clone());
            Ok(())
        }
        fn list_events(
            &self,
            _d: Option<&str>,
            _l: usize,
        ) -> Result<Vec<AuditEventRecord>, PortError> {
            Ok(Vec::new())
        }
    }
    impl RuntimeRunStore for MemStore {
        fn save_run(&self, _r: &RuntimeRunRecord) -> Result<(), PortError> {
            Ok(())
        }
        fn get_run(&self, _id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
            Ok(None)
        }
        fn list_runs(
            &self,
            _d: &str,
            _k: Option<&str>,
            _l: usize,
        ) -> Result<Vec<RuntimeRunRecord>, PortError> {
            Ok(Vec::new())
        }
        fn list_run_sync_summaries(
            &self,
            _k: &str,
            _l: usize,
        ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
            Ok(Vec::new())
        }
        fn purge_expired_runs(&self, _now: u64) -> Result<usize, PortError> {
            Ok(0)
        }
    }
    impl ProposalLifecyclePort for MemStore {
        fn save_proposal(&self, r: &ProposalRecord) -> Result<(), PortError> {
            lock_or_err(&self.runs)?.insert(r.run_id.clone(), r.clone());
            Ok(())
        }
        fn get_proposal(&self, id: &str) -> Result<Option<ProposalRecord>, PortError> {
            Ok(lock_or_err(&self.runs)?.get(id).cloned())
        }
        fn transition_run_cas(
            &self,
            u: RunStateCasUpdate<'_>,
        ) -> Result<ProposalRecord, PortError> {
            let mut runs = lock_or_err(&self.runs)?;
            let r = runs
                .get_mut(u.run_id)
                .ok_or_else(|| PortError::not_found("missing"))?;
            if r.status != u.expected_status || r.state_revision != u.expected_state_revision {
                return Err(PortError::conflict("CAS mismatch"));
            }
            r.status = u.new_status.to_string();
            r.state_revision += 1;
            if let Some(art) = u.updated_artifact {
                r.artifact = art.clone();
            }
            if let Some(rcpt) = u.terminal_receipt {
                lock_or_err(&self.receipts)?.insert(u.run_id.to_string(), rcpt.clone());
            }
            Ok(r.clone())
        }
        fn get_terminal_receipt(
            &self,
            id: &str,
        ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
            Ok(lock_or_err(&self.receipts)?.get(id).cloned())
        }
        fn purge_expired_with_retention(&self, _now: u64, _ret: u64) -> Result<usize, PortError> {
            Ok(0)
        }
    }
    impl ProposalQueryPort for MemStore {
        fn query_proposals_paged(
            &self,
            _f: &ProposalQueryFilter,
        ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
            Ok((Vec::new(), None))
        }
        fn list_proposal_sync_summaries_paged(
            &self,
            _k: &[&str],
            _c: Option<&str>,
            _l: usize,
        ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
            Ok((Vec::new(), None))
        }
    }
    struct StubPolicy;
    impl PolicyPort for StubPolicy {
        fn evaluate_approval(
            &self,
            actor: &ApprovalActor,
            _action: &p2a_ports::ProposedAction,
        ) -> p2a_ports::ApprovalDecision {
            if matches!(actor, ApprovalActor::McpAgent { .. }) {
                p2a_ports::ApprovalDecision::RequiresApproval {
                    reason: "human approval required".to_string(),
                    summary: "human approval required".to_string(),
                }
            } else {
                p2a_ports::ApprovalDecision::Allowed
            }
        }
    }
    struct StubEntropy(Mutex<u8>);
    impl EntropySourcePort for StubEntropy {
        fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
            let mut n = lock_or_err(&self.0)?;
            *n = n.wrapping_add(1);
            dest.fill(*n);
            Ok(())
        }
        fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
            let mut b = [0u8; 16];
            self.fill_bytes(&mut b)?;
            Ok(b)
        }
    }

    let store = Arc::new(MemStore::default());
    let entropy = Arc::new(StubEntropy(Mutex::new(1)));
    let verifier = Arc::new(ApprovalTokenGuard::from_entropy(entropy.as_ref())?);
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy = Arc::new(StubPolicy);
    let cfg = ProposalServiceConfig {
        run_store: store.clone(),
        proposal_lifecycle: store.clone(),
        proposal_queries: store.clone(),
        doc_reads: store.clone(),
        doc_writes: store.clone(),
        history_cursor: store.clone(),
        versions: store.clone(),
        audit: store.clone(),
        policy: policy.clone(),
        verifier: verifier.clone(),
        catalog: catalog.clone(),
        entropy: entropy.clone(),
        audit_seq: Arc::new(AuditSequenceCounter::new()),
        drift_intents: None,
        workspace_lease: None,
    };
    let dispatch = ProposalDispatchService::from_config(cfg.clone());
    let decisions = ProposalDecisionService::from_config(cfg);

    let base_doc = parse_yaml("schema_version: 1\nmeta: { id: \"mcp_doc\", title: \"Base\" }\npages:\n  - id: \"p1\"\n    name: \"Main\"\n    topology:\n      nodes:\n        - id: \"s3_1\"\n          label: \"Bucket\"\n          catalog_ref: { catalog_id: \"aws-icons\", entry_id: \"service:storage:amazon-simple-storage-service\", kind: \"service\", slug: \"amazon-simple-storage-service\" }\n")?;
    let ws = DocumentLifecycleService::new(
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        policy.as_ref(),
        entropy.as_ref(),
    );
    let (_, v0) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &base_doc,
        catalog: &catalog.snapshot(),
        actor: &ApprovalActor::CliUser,
        summary: "init",
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: 100,
    })?;
    let mut v1_doc = base_doc.clone();
    v1_doc.document_revision = 1;
    v1_doc.meta.title = "Modified".to_string();
    ws.save_document(SaveDocumentRequest {
        expected_revision: Some(0),
        doc: &v1_doc,
        catalog: &catalog.snapshot(),
        actor: &ApprovalActor::CliUser,
        summary: "edit",
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: 110,
    })?;

    // 1. Committed proposal replay returns PROPOSAL_ALREADY_COMMITTED (NOT APP_APPROVAL_REJECTED), while rejected returns APP_APPROVAL_REJECTED.
    let mut prop_doc = v1_doc.clone();
    prop_doc.meta.title = "Proposal Commit".to_string();
    let fp1 = p2a_schema::fingerprint_topology(&v1_doc)?;
    let mcp_actor = ApprovalActor::McpAgent {
        client: "cursor".to_string(),
    };
    dispatch.create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
        proposal_id: "prop_commit_1".to_string(),
        document_id: "mcp_doc".to_string(),
        subtype: ProposalSubtype::TopologyPatch,
        is_pre_document_draft: false,
        base_document_revision: 1,
        base_topology_fingerprint: fp1.clone(),
        proposer_actor: mcp_actor.clone(),
        proposed_document: prop_doc.clone(),
        diff: serde_json::json!({"patch_summary": "Rename"}),
        approval_binding: None,
        engine_version: "test".to_string(),
        created_at_epoch_secs: 120,
        ttl_secs: 600,
    })?;
    decisions.decide_proposal_cas(
        p2a_application::DecideProposalCasRequest {
            proposal_id: "prop_commit_1".to_string(),
            document_id: Some("mcp_doc".to_string()),
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("n1".to_string()),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(1),
            expected_state_revision: None,
            now_epoch_secs: 130,
        },
        None,
    )?;
    let already_committed_err = dispatch
        .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: "mcp_doc".to_string(),
            proposal_id: "prop_commit_1".to_string(),
            expected_document_revision: 1,
            actor: mcp_actor.clone(),
            approval_token_id: None,
            now_epoch_secs: 135,
        })
        .err()
        .ok_or("expected PROPOSAL_ALREADY_COMMITTED")?;
    assert_eq!(
        already_committed_err.error_code(),
        "PROPOSAL_ALREADY_COMMITTED"
    );
    let ctx = dispatch.committed_proposal_context("prop_commit_1", "mcp_doc");
    assert_eq!(ctx["live_document_revision"], 2);
    assert!(ctx["terminal_receipt"].is_object());

    // Rejected proposal -> APP_APPROVAL_REJECTED.
    let fp2 = p2a_schema::fingerprint_topology(&prop_doc)?;
    dispatch.create_signed_typed_mcp_proposal(CreateTypedMcpProposalRequest {
        proposal_id: "prop_rej_1".to_string(),
        document_id: "mcp_doc".to_string(),
        subtype: ProposalSubtype::TopologyPatch,
        is_pre_document_draft: false,
        base_document_revision: 2,
        base_topology_fingerprint: fp2.clone(),
        proposer_actor: mcp_actor.clone(),
        proposed_document: prop_doc,
        diff: serde_json::json!({"patch_summary": "Rejected"}),
        approval_binding: None,
        engine_version: "test".to_string(),
        created_at_epoch_secs: 140,
        ttl_secs: 600,
    })?;
    decisions.decide_proposal_cas(
        p2a_application::DecideProposalCasRequest {
            proposal_id: "prop_rej_1".to_string(),
            document_id: Some("mcp_doc".to_string()),
            decision: McpProposalDecision::Reject,
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(2),
            expected_state_revision: None,
            now_epoch_secs: 145,
        },
        None,
    )?;
    let rejected_err = dispatch
        .commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: "mcp_doc".to_string(),
            proposal_id: "prop_rej_1".to_string(),
            expected_document_revision: 2,
            actor: mcp_actor.clone(),
            approval_token_id: None,
            now_epoch_secs: 150,
        })
        .err()
        .ok_or("expected APP_APPROVAL_REJECTED")?;
    assert_eq!(rejected_err.error_code(), "APP_APPROVAL_REJECTED");

    // 2. Restore lookup by proposal_id after --mark-only (`approved_by_human`), refusing pending_approval!
    dispatch.create_signed_restore_request_proposal(
        CreateRestoreRequestProposal {
            proposal_id: "rst_prop_1".to_string(),
            document_id: "mcp_doc".to_string(),
            version_id: v0.version_id.clone(),
            expected_revision: 2,
            proposer_actor: mcp_actor.clone(),
            approval_binding: None,
            created_at_epoch_secs: 160,
            ttl_secs: 600,
        },
        &fp2,
    )?;
    let pending_restore =
        dispatch.execute_approved_restore_by_proposal("mcp_doc", "rst_prop_1", 2, &mcp_actor, 162);
    assert_eq!(
        pending_restore.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    decisions.decide_proposal_cas(
        p2a_application::DecideProposalCasRequest {
            proposal_id: "rst_prop_1".to_string(),
            document_id: Some("mcp_doc".to_string()),
            decision: McpProposalDecision::MarkApproved {
                nonce: "rst_nonce_1".to_string(),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(2),
            expected_state_revision: None,
            now_epoch_secs: 165,
        },
        None,
    )?;
    let restored = dispatch.execute_approved_restore_by_proposal(
        "mcp_doc",
        "rst_prop_1",
        2,
        &mcp_actor,
        170,
    )?;
    assert_eq!(restored.document.document_revision, 3);
    assert_eq!(restored.document.meta.title, "Base");
    let replay_restore =
        dispatch.execute_approved_restore_by_proposal("mcp_doc", "rst_prop_1", 3, &mcp_actor, 175);
    assert_eq!(
        replay_restore.err().map(|e| e.error_code()),
        Some("PROPOSAL_ALREADY_COMMITTED")
    );
    Ok(())
}
