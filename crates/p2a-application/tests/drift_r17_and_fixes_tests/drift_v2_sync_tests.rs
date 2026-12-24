//! Unit tests for Drift v2 application flows: workspace source_content, target files preview,
//! and read-only cloud drift proposals locked to `iac_to_diagram`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::{
    ApplicationError, AuditSequenceCounter, CatalogService, CloudDriftCompareRequest,
    DefaultApprovalPolicy, DriftComparePathRequest, DriftCoordinatorConfig, DriftSyncApplyRequest,
    DriftSyncCoordinator, DriftSyncDirection,
};
use p2a_drift::ArchitectureSourceKind;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort,
    DriftIntentRepository, DriftSyncIntentRecord, EntropySourcePort, HistoryCursorPort, PortError,
    ProposalLifecyclePort, ProposalRecord, ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate,
    VersionSnapshotPort, WorkspaceIacReader, WorkspaceIacWriter,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const AWS_DOC_YAML: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct DeterministicEntropy(AtomicU8);

impl DeterministicEntropy {
    fn new() -> Self {
        Self(AtomicU8::new(7))
    }
}

impl EntropySourcePort for DeterministicEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        let v = self.0.fetch_add(1, Ordering::Relaxed);
        dest.fill(v);
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

struct InMemoryDriftStore {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    proposals: Mutex<BTreeMap<String, ProposalRecord>>,
    receipts: Mutex<BTreeMap<String, ProposalTerminalReceipt>>,
    iac_files: Mutex<BTreeMap<String, String>>,
    intents: Mutex<BTreeMap<String, DriftSyncIntentRecord>>,
}

impl InMemoryDriftStore {
    fn new(seed_doc: ArchitectureDocument) -> Self {
        let mut docs = BTreeMap::new();
        docs.insert(seed_doc.meta.id.clone(), seed_doc);
        Self {
            docs: Mutex::new(docs),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            proposals: Mutex::new(BTreeMap::new()),
            receipts: Mutex::new(BTreeMap::new()),
            iac_files: Mutex::new(BTreeMap::new()),
            intents: Mutex::new(BTreeMap::new()),
        }
    }

    fn lock_err<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, PortError> {
        m.lock().map_err(|_| PortError::conflict("lock poisoned"))
    }
}

impl DocumentReadPort for InMemoryDriftStore {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(Self::lock_err(&self.docs)?.get(id).cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for InMemoryDriftStore {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let mut g = Self::lock_err(&self.docs)?;
        if let Some(exp) = expected_rev {
            let cur = g
                .get(&doc.meta.id)
                .ok_or_else(|| PortError::not_found("document not found"))?;
            if cur.document_revision != exp {
                return Err(PortError::conflict("revision mismatch"));
            }
        }
        let topo_fp = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full_fp = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        g.insert(doc.meta.id.clone(), doc.clone());
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .unwrap_or(0);
        let summary = DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: topo_fp.clone(),
            full_fingerprint: full_fp.clone(),
            updated_at_epoch_secs: ts,
        };
        if let Some(ver) = version_snapshot {
            let mut vg = Self::lock_err(&self.versions)?;
            let vid = ver
                .version_id
                .clone()
                .unwrap_or_else(|| format!("ver_{}", vg.len() + 1));
            vg.push(DocumentVersionSnapshot {
                meta: DocumentVersionSummary {
                    version_id: vid,
                    document_id: doc.meta.id.clone(),
                    document_revision: doc.document_revision,
                    parent_version_id: ver.parent_version_id.clone(),
                    actor: ver.actor.clone(),
                    summary: ver.summary.clone(),
                    topology_fingerprint: topo_fp,
                    full_fingerprint: full_fp,
                    created_at_epoch_secs: ver.created_at_epoch_secs,
                },
                document: doc.clone(),
            });
        }
        if let Some(ev) = audit_event {
            Self::lock_err(&self.audits)?.push(ev.clone());
        }
        if let Some(cas) = run_cas {
            let mut pg = Self::lock_err(&self.proposals)?;
            let rec = pg
                .get_mut(cas.run_id)
                .ok_or_else(|| PortError::not_found("proposal missing"))?;
            if rec.status != cas.expected_status
                || rec.state_revision != cas.expected_state_revision
            {
                return Err(PortError::conflict("proposal CAS conflict"));
            }
            rec.status = cas.new_status.to_string();
            rec.state_revision = rec.state_revision.saturating_add(1);
            if let Some(rcpt) = cas.terminal_receipt {
                Self::lock_err(&self.receipts)?.insert(cas.run_id.to_string(), rcpt.clone());
            }
        }
        Ok(summary)
    }

    fn delete_document(&self, _expected_revision: u64, _id: &str) -> Result<(), PortError> {
        Err(PortError::not_supported("not used"))
    }

    fn delete_document_with_receipt_atomic(
        &self,
        _expected_revision: u64,
        _id: &str,
        _audit_event: &AuditEventRecord,
        _run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        _receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported("not used"))
    }
}

impl HistoryCursorPort for InMemoryDriftStore {
    fn get_history_cursor(
        &self,
        _document_id: &str,
    ) -> Result<Option<p2a_ports::DocumentHistoryCursor>, PortError> {
        Ok(None)
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        _doc: &ArchitectureDocument,
        _expected_rev: u64,
        _next_cursor: &p2a_ports::DocumentHistoryCursor,
        _audit_event: &AuditEventRecord,
        _now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        Err(PortError::not_supported("not used"))
    }
}

impl VersionSnapshotPort for InMemoryDriftStore {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let mut vg = Self::lock_err(&self.versions)?;
        let meta = DocumentVersionSummary {
            version_id: format!("ver_{}", vg.len() + 1),
            document_id: doc.meta.id.clone(),
            document_revision: doc.document_revision,
            parent_version_id: parent_version_id.map(str::to_string),
            actor: actor.to_string(),
            summary: summary.to_string(),
            topology_fingerprint: fingerprint_topology(doc)
                .map_err(|e| PortError::conflict(e.to_string()))?,
            full_fingerprint: fingerprint_full(doc)
                .map_err(|e| PortError::conflict(e.to_string()))?,
            created_at_epoch_secs,
        };
        vg.push(DocumentVersionSnapshot {
            meta: meta.clone(),
            document: doc.clone(),
        });
        Ok(meta)
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        Ok(Self::lock_err(&self.versions)?
            .iter()
            .rev()
            .filter(|v| v.meta.document_id == document_id)
            .map(|v| v.meta.clone())
            .collect())
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        Ok(Self::lock_err(&self.versions)?
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for InMemoryDriftStore {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        Self::lock_err(&self.audits)?.push(event.clone());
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

impl ProposalLifecyclePort for InMemoryDriftStore {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        Self::lock_err(&self.proposals)?.insert(record.run_id.clone(), record.clone());
        Ok(())
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        Ok(Self::lock_err(&self.proposals)?.get(run_id).cloned())
    }

    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        let mut props = Self::lock_err(&self.proposals)?;
        let rec = props
            .get_mut(update.run_id)
            .ok_or_else(|| PortError::not_found("proposal missing"))?;
        if rec.status != update.expected_status
            || rec.state_revision != update.expected_state_revision
        {
            return Err(PortError::conflict("proposal CAS conflict"));
        }
        rec.status = update.new_status.to_string();
        rec.state_revision = rec.state_revision.saturating_add(1);
        if let Some(rcpt) = update.terminal_receipt {
            Self::lock_err(&self.receipts)?.insert(update.run_id.to_string(), rcpt.clone());
        }
        Ok(rec.clone())
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        Ok(Self::lock_err(&self.receipts)?.get(run_id).cloned())
    }

    fn purge_expired_with_retention(&self, _now: u64, _ret: u64) -> Result<usize, PortError> {
        Ok(0)
    }
}

impl WorkspaceIacReader for InMemoryDriftStore {
    fn list_iac_files(
        &self,
        _max_files: usize,
        _max_depth: usize,
    ) -> Result<Vec<p2a_ports::WorkspaceIacFileEntry>, PortError> {
        Ok(Vec::new())
    }

    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        let g = Self::lock_err(&self.iac_files)?;
        let content = g
            .get(rel_path)
            .ok_or_else(|| PortError::not_found(format!("missing '{rel_path}'")))?;
        if content.len() > max_bytes {
            return Err(PortError::new(
                "SIZE_LIMIT",
                p2a_ports::PortErrorCategory::SizeLimit,
                "too large",
                false,
            ));
        }
        Ok(content.clone())
    }
}

impl WorkspaceIacWriter for InMemoryDriftStore {
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        let mut g = Self::lock_err(&self.iac_files)?;
        for (path, content) in files {
            g.insert(path.clone(), content.clone());
        }
        Ok(())
    }
}

impl DriftIntentRepository for InMemoryDriftStore {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        Self::lock_err(&self.intents)?.insert(intent.intent_id.clone(), intent.clone());
        Ok(())
    }

    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        let mut g = Self::lock_err(&self.intents)?;
        let rec = g
            .get_mut(intent_id)
            .ok_or_else(|| PortError::not_found("intent missing"))?;
        if rec.intent_state != expected_state {
            return Err(PortError::conflict("intent state mismatch"));
        }
        rec.intent_state = new_state.to_string();
        rec.updated_at_epoch_secs = updated_at_epoch_secs;
        Ok(())
    }

    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        Ok(Self::lock_err(&self.intents)?
            .values()
            .take(limit)
            .cloned()
            .collect())
    }

    fn get_drift_intent(
        &self,
        intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        Ok(Self::lock_err(&self.intents)?.get(intent_id).cloned())
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        let mut g = Self::lock_err(&self.intents)?;
        let rec = g
            .get_mut(intent_id)
            .ok_or_else(|| PortError::not_found("intent missing"))?;
        if rec.intent_state != expected_intent_state {
            return Err(PortError::conflict("intent state mismatch"));
        }
        rec.intent_state = "completed".to_string();
        let doc_id = rec.document_id.clone();
        drop(g);
        let doc = self
            .get_document(&doc_id)?
            .ok_or_else(|| PortError::not_found("document missing"))?;
        self.commit_atomic(&doc, None, None, Some(audit_event), Some(run_cas))?;
        Ok(())
    }
}

#[test]
fn workspace_drift_populates_source_content_and_target_files_for_tf_only() -> TestResult {
    let mut doc = parse_yaml(AWS_DOC_YAML)?;
    doc.meta.id = "drift_v2_ws_doc".to_string();
    doc.document_revision = 1;
    let store = InMemoryDriftStore::new(doc.clone());
    {
        let mut files = store.iac_files.lock().map_err(|e| e.to_string())?;
        files.insert(
            "terraform/main.tf".to_string(),
            "resource \"aws_s3_bucket\" \"extra\" {\n  bucket = \"extra-data\"\n}\n".to_string(),
        );
        files.insert(
            "infra/template.yaml".to_string(),
            "AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  ExtraBucket:\n    Type: AWS::S3::Bucket\n".to_string(),
        );
    }

    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicEntropy::new();
    let guard = ApprovalTokenGuard::from_key_bytes([0x33u8; 32]);
    let audit_seq = Arc::new(AuditSequenceCounter::default());
    let cfg = DriftCoordinatorConfig {
        proposal_lifecycle: &store,
        doc_reads: &store,
        doc_writes: &store,
        history_cursor: &store,
        versions: &store,
        audit: &store,
        policy: &policy,
        verifier: &guard,
        catalog: &catalog,
        drift_intents: None,
        entropy: &entropy,
        audit_seq: &audit_seq,
        workspace_lease: None,
    };
    let coord = DriftSyncCoordinator::from_config(cfg);

    let tf_outcome = coord.compare_drift_from_workspace_path(
        &store,
        &DriftComparePathRequest {
            document_id: doc.meta.id.clone(),
            rel_path: "terraform/main.tf".to_string(),
            source_kind: None,
            policy: Some("manual_approval_merge".to_string()),
            actor: ApprovalActor::WebUser,
            nonce: "a".repeat(32),
            now_epoch_secs: 1_700_000_100,
            page_id: None,
        },
    )?;
    assert!(tf_outcome
        .source_content
        .as_deref()
        .is_some_and(|c| c.contains("aws_s3_bucket")));
    assert!(!tf_outcome.diagram_to_iac_target_files.is_empty());
    assert!(tf_outcome
        .diagram_to_iac_target_files
        .iter()
        .any(|p| p.starts_with("terraform/")));

    let cfn_outcome = coord.compare_drift_from_workspace_path(
        &store,
        &DriftComparePathRequest {
            document_id: doc.meta.id.clone(),
            rel_path: "infra/template.yaml".to_string(),
            source_kind: None,
            policy: Some("manual_approval_merge".to_string()),
            actor: ApprovalActor::WebUser,
            nonce: "b".repeat(32),
            now_epoch_secs: 1_700_000_101,
            page_id: None,
        },
    )?;
    assert!(cfn_outcome
        .source_content
        .as_deref()
        .is_some_and(|c| c.contains("AWS::S3::Bucket")));
    assert!(
        cfn_outcome.diagram_to_iac_target_files.is_empty(),
        "CloudFormation sources must not preview Terraform write targets"
    );
    Ok(())
}

#[test]
fn cloud_drift_proposal_is_locked_to_iac_to_diagram_and_rejects_diagram_to_iac() -> TestResult {
    let mut doc = parse_yaml(AWS_DOC_YAML)?;
    doc.meta.id = "drift_v2_cloud_doc".to_string();
    doc.document_revision = 1;
    let store = InMemoryDriftStore::new(doc.clone());

    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicEntropy::new();
    let guard = ApprovalTokenGuard::from_key_bytes([0x55u8; 32]);
    let audit_seq = Arc::new(AuditSequenceCounter::default());
    let cfg = DriftCoordinatorConfig {
        proposal_lifecycle: &store,
        doc_reads: &store,
        doc_writes: &store,
        history_cursor: &store,
        versions: &store,
        audit: &store,
        policy: &policy,
        verifier: &guard,
        catalog: &catalog,
        drift_intents: None,
        entropy: &entropy,
        audit_seq: &audit_seq,
        workspace_lease: None,
    };
    let coord = DriftSyncCoordinator::from_config(cfg);

    let mut discovered = doc.clone();
    discovered.meta.id = "discovered_cloud".to_string();
    discovered.pages[0].topology.nodes.push(p2a_schema::Node {
        id: "extra_sqs".to_string(),
        kind: p2a_schema::NodeKind::Service,
        label: "Extra SQS".to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    });

    // 1. Attempting Diagram -> Cloud apply on a cloud drift proposal MUST be rejected.
    let p1 = coord.create_cloud_drift_comparison_proposal(&CloudDriftCompareRequest {
        document_id: doc.meta.id.clone(),
        source_kind: ArchitectureSourceKind::MiniStack,
        source_id: "ministack:local:us-east-1".to_string(),
        discovered_doc: discovered.clone(),
        policy: Some("cloud_account_first".to_string()),
        actor: ApprovalActor::WebUser,
        now_epoch_secs: 1_700_000_200,
        ttl_secs: 900,
        page_id: None,
    })?;
    let rejected = coord.apply_drift_sync(
        &store,
        &store,
        &DriftSyncApplyRequest {
            document_id: doc.meta.id.clone(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: p1.proposal_id.clone(),
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: p1.base_topology_fingerprint.clone(),
            approval_token: p1.approval_token.clone(),
            actor: ApprovalActor::WebUser,
            request_id: "req-cloud-d2i".to_string(),
            target_rel_path: Some("main.tf".to_string()),
            now_epoch_secs: 1_700_000_201,
        },
    );
    assert!(
        matches!(rejected, Err(ApplicationError::ApprovalRejected { .. })),
        "expected ApprovalRejected for diagram_to_iac on cloud drift proposal, got {rejected:?}"
    );

    // 2. Fresh cloud proposal with IacToDiagram apply succeeds and updates the document revision.
    let p2 = coord.create_cloud_drift_comparison_proposal(&CloudDriftCompareRequest {
        document_id: doc.meta.id.clone(),
        source_kind: ArchitectureSourceKind::MiniStack,
        source_id: "ministack:local:us-east-1".to_string(),
        discovered_doc: discovered,
        policy: Some("cloud_account_first".to_string()),
        actor: ApprovalActor::WebUser,
        now_epoch_secs: 1_700_000_210,
        ttl_secs: 900,
        page_id: None,
    })?;
    assert!(p2.diagram_to_iac_target_files.is_empty());
    assert!(!p2.comparison.diagram_to_iac_proposal.requires_approval);

    let applied = coord.apply_drift_sync(
        &store,
        &store,
        &DriftSyncApplyRequest {
            document_id: doc.meta.id.clone(),
            direction: DriftSyncDirection::IacToDiagram,
            proposal_id: p2.proposal_id.clone(),
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: p2.base_topology_fingerprint.clone(),
            approval_token: p2.approval_token.clone(),
            actor: ApprovalActor::WebUser,
            request_id: "req-cloud-i2d".to_string(),
            target_rel_path: None,
            now_epoch_secs: 1_700_000_211,
        },
    )?;
    assert_eq!(applied.direction, DriftSyncDirection::IacToDiagram);
    assert!(applied.committed_document.is_some());
    assert!(applied.document_revision > doc.document_revision);
    Ok(())
}

#[test]
fn multipage_drift_scopes_comparison_and_apply_to_selected_page() -> TestResult {
    let base = parse_yaml(AWS_DOC_YAML)?;
    let base_page = base.pages[0].clone();

    let mut page_1 = base_page.clone();
    page_1.id = "page_1".to_string();
    page_1.name = "Ingress".to_string();

    let mut page_2 = base_page.clone();
    page_2.id = "page_2".to_string();
    page_2.name = "Data".to_string();
    page_2.topology.containers = base_page
        .topology
        .containers
        .iter()
        .filter(|c| c.id == "aws_cloud")
        .cloned()
        .collect();
    page_2.topology.nodes = vec![p2a_schema::Node {
        id: "s3_page2".to_string(),
        kind: p2a_schema::NodeKind::Service,
        label: "Page2 Bucket".to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }];
    page_2.topology.edges.clear();

    let mut doc = base;
    doc.meta.id = "drift_multipage_doc".to_string();
    doc.document_revision = 1;
    doc.pages = vec![page_1, page_2];
    let full_fp = fingerprint_topology(&doc)?;
    let page1_nodes_before = doc.pages[0].topology.nodes.clone();

    let store = InMemoryDriftStore::new(doc.clone());
    {
        let mut files = store.iac_files.lock().map_err(|e| e.to_string())?;
        files.insert(
            "infra/data.tf".to_string(),
            "resource \"aws_s3_bucket\" \"s3_page2\" {\n  bucket = \"page2-bucket\"\n}\nresource \"aws_s3_bucket\" \"s3_added_page2\" {\n  bucket = \"added-bucket\"\n}\n".to_string(),
        );
    }

    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicEntropy::new();
    let guard = ApprovalTokenGuard::from_key_bytes([0x77u8; 32]);
    let audit_seq = Arc::new(AuditSequenceCounter::default());
    let cfg = DriftCoordinatorConfig {
        proposal_lifecycle: &store,
        doc_reads: &store,
        doc_writes: &store,
        history_cursor: &store,
        versions: &store,
        audit: &store,
        policy: &policy,
        verifier: &guard,
        catalog: &catalog,
        drift_intents: Some(&store),
        entropy: &entropy,
        audit_seq: &audit_seq,
        workspace_lease: None,
    };
    let coord = DriftSyncCoordinator::from_config(cfg);

    // 1. Invalid page_id returns PageNotFound.
    let bad_page = coord.compare_drift_from_workspace_path(
        &store,
        &DriftComparePathRequest {
            document_id: doc.meta.id.clone(),
            rel_path: "infra/data.tf".to_string(),
            source_kind: Some("terraform".to_string()),
            policy: Some("manual_approval_merge".to_string()),
            actor: ApprovalActor::WebUser,
            nonce: "c".repeat(32),
            now_epoch_secs: 1_700_000_300,
            page_id: Some("missing_page".to_string()),
        },
    );
    assert!(matches!(
        bad_page,
        Err(ApplicationError::PageNotFound { .. })
    ));

    // 2. Scoped compare on page_2 must NOT flag page_1 nodes as stale and must preserve full doc fingerprint.
    let outcome = coord.compare_drift_from_workspace_path(
        &store,
        &DriftComparePathRequest {
            document_id: doc.meta.id.clone(),
            rel_path: "infra/data.tf".to_string(),
            source_kind: Some("terraform".to_string()),
            policy: Some("manual_approval_merge".to_string()),
            actor: ApprovalActor::WebUser,
            nonce: "d".repeat(32),
            now_epoch_secs: 1_700_000_305,
            page_id: Some("page_2".to_string()),
        },
    )?;
    assert_eq!(outcome.base_topology_fingerprint, full_fp);
    assert_eq!(
        outcome
            .comparison
            .source_to_diagram_proposal
            .topology_patch
            .target_page_id,
        "page_2"
    );
    assert_eq!(
        outcome
            .comparison
            .source_to_diagram_proposal
            .topology_patch
            .base_topology_fingerprint,
        full_fp
    );
    let page1_node_ids: Vec<String> = page1_nodes_before.iter().map(|n| n.id.clone()).collect();
    assert!(
        !outcome
            .comparison
            .drift
            .stale_candidates
            .iter()
            .any(|id| page1_node_ids.contains(id)),
        "page_1 resources must not appear as stale candidates when scoped to page_2: {:?}",
        outcome.comparison.drift.stale_candidates
    );

    // 3. Apply IacToDiagram updates page_2 only, leaving page_1 untouched.
    let applied = coord.apply_drift_sync(
        &store,
        &store,
        &DriftSyncApplyRequest {
            document_id: doc.meta.id.clone(),
            direction: DriftSyncDirection::IacToDiagram,
            proposal_id: outcome.proposal_id.clone(),
            expected_document_revision: doc.document_revision,
            base_topology_fingerprint: outcome.base_topology_fingerprint.clone(),
            approval_token: outcome.approval_token.clone(),
            actor: ApprovalActor::WebUser,
            request_id: "req-mp-i2d".to_string(),
            target_rel_path: None,
            now_epoch_secs: 1_700_000_306,
        },
    )?;
    let updated = applied
        .committed_document
        .as_ref()
        .ok_or("missing committed_document")?;
    let mut page1_ids_after: Vec<String> = updated.pages[0]
        .topology
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let mut page1_ids_before = page1_node_ids.clone();
    page1_ids_after.sort();
    page1_ids_before.sort();
    assert_eq!(page1_ids_after, page1_ids_before);
    assert!(updated.pages[1]
        .topology
        .nodes
        .iter()
        .any(|n| n.id.contains("s3_added_page2")));

    // 4. DiagramToIac on page_2 generates Terraform containing page_2 resources only.
    let p_d2i = coord.compare_drift_from_workspace_path(
        &store,
        &DriftComparePathRequest {
            document_id: doc.meta.id.clone(),
            rel_path: "infra/data.tf".to_string(),
            source_kind: Some("terraform".to_string()),
            policy: Some("manual_approval_merge".to_string()),
            actor: ApprovalActor::WebUser,
            nonce: "e".repeat(32),
            now_epoch_secs: 1_700_000_310,
            page_id: Some("page_2".to_string()),
        },
    )?;
    // Note: source file changed after apply? No, infra/data.tf wasn't modified, only diagram revision changed.
    let d2i_applied = coord.apply_drift_sync(
        &store,
        &store,
        &DriftSyncApplyRequest {
            document_id: doc.meta.id.clone(),
            direction: DriftSyncDirection::DiagramToIac,
            proposal_id: p_d2i.proposal_id.clone(),
            expected_document_revision: updated.document_revision,
            base_topology_fingerprint: p_d2i.base_topology_fingerprint.clone(),
            approval_token: p_d2i.approval_token.clone(),
            actor: ApprovalActor::WebUser,
            request_id: "req-mp-d2i".to_string(),
            target_rel_path: Some("out/main.tf".to_string()),
            now_epoch_secs: 1_700_000_311,
        },
    )?;
    assert!(!d2i_applied.written_rel_paths.is_empty());
    let written_main = store.read_bounded_iac_file("out/main.tf", 256 * 1024)?;
    assert!(written_main.contains("s3_added_page2"));
    assert!(
        !written_main.contains("cloudfront") && !written_main.contains("neptune"),
        "DiagramToIac scoped to page_2 must not include page_1 nodes"
    );
    Ok(())
}
