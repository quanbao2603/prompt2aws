//! Acceptance tests for Wave S0 (`S0-1`, `S0-5`) P0 fixes in `p2a-application`.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::SemanticHealStatus;
use p2a_application::{
    compare_pricing_reports, estimate_online_cost, replace_document_proposal_id,
    AiLongSpecRunConfig, AiLongSpecRunCoordinator, AiProposalPreview, AppServicePorts, AppServices,
    ApplicationError, ApplyTopologyCommandRequest, ApprovalTokenService,
    ArchitectureGovernanceService, AuditSequenceCounter, CanvasEditService, CatalogService,
    CommitHumanApprovedProposalRequest, CreateRestoreRequestProposal,
    CreateTypedMcpProposalRequest, DefaultApprovalPolicy, DeleteDocumentWithReceiptRequest,
    DocumentLifecycleService, ExportArchitectureRequest, ExportFormat, IacService,
    IssueActionTokenRequest, ModelProfileService, PricingService, ProposalDispatchService,
    ProposalPreviewService, ProposalProvenance, ProposalServiceConfig, ProposalSubtype,
    RequestDeleteDocumentApprovalRequest, RuntimeRunRecordService, SampleDocumentService,
    SaveDocumentRequest, SimulationService, UndoRedoService, ValidationService,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};
use p2a_ports::{
    port_error_codes, AiProbeRequest, AiProbeResponse, AiProviderBuildRequest,
    AiProviderCapabilities, AiProviderFactoryPort, AiProviderPort, AiProviderProbePort,
    ApprovalAction, ApprovalActor, ApprovalTokenVerifierPort, AuditEventRecord, AuditLogPort,
    BoxFuture, CancellationCheck, ChatHistoryRepository, ChatMessageRecord,
    CloudDiscoveryFactoryPort, CloudDiscoveryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudPricingPort, CloudTargetKind, DocumentHistoryCursor,
    DocumentReadPort, DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot,
    DocumentVersionSummary, DocumentWritePort, EndpointUrlValidatorPort, EntropySourcePort,
    HistoryCursorPort, IconAssetResolverPort, ModelProfileRepository, ModelStorageMode,
    NetworkState, NeverCancelled, PolicyPort, PortError, PortErrorCategory, PriceQuote,
    PriceQuoteRequest, ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort,
    ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate,
    RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary, SecretKey, SecretReader,
    SecretString, SecretWriter, SessionByokStore, SessionModelProfile, VersionSnapshotPort,
    WorkspaceIacFileEntry, WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeaseGuard,
    WorkspaceLeaseHandle, WorkspaceLeaseInfo, WorkspaceLeasePort,
};
use p2a_schema::patch::{PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{
    fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, ValidationReport,
};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn lock_err<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, PortError> {
    m.lock().map_err(|_| PortError::conflict("mutex poisoned"))
}

fn block_on_ready<F: std::future::Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = std::pin::pin!(fut);
    match pinned.as_mut().poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Pending in synchronous test future".into()),
    }
}

#[derive(Debug)]
struct SeqEntropy(AtomicU64);

impl SeqEntropy {
    fn new() -> Self {
        Self(AtomicU64::new(1))
    }
}

impl EntropySourcePort for SeqEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        let n = self.0.fetch_add(1, Ordering::Relaxed).to_le_bytes();
        for (i, b) in dest.iter_mut().enumerate() {
            *b = n[i % n.len()].wrapping_add(u8::try_from((i * 13 + 7) % 251).unwrap_or(1));
        }
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

/// Strict single-owner non-reentrant file-backed lease manager mirroring `FileWorkspaceLeaseManager`
/// semantics (intra-process mutex + exclusive `.lock` file creation via `create_new`).
#[derive(Debug)]
struct StrictFileLockLeasePort {
    lock_path: PathBuf,
    active: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
    seq: AtomicU64,
}

impl StrictFileLockLeasePort {
    fn new(lock_path: PathBuf) -> Self {
        let _ = std::fs::remove_file(&lock_path);
        Self {
            lock_path,
            active: Arc::new(Mutex::new(None)),
            seq: AtomicU64::new(1),
        }
    }
}

impl Drop for StrictFileLockLeasePort {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

#[derive(Debug)]
struct StrictFileLockHandle {
    info: WorkspaceLeaseInfo,
    lock_path: PathBuf,
    active: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
}

impl WorkspaceLeaseHandle for StrictFileLockHandle {
    fn info(&self) -> &WorkspaceLeaseInfo {
        &self.info
    }
}

impl Drop for StrictFileLockHandle {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_path);
        if let Ok(mut guard) = self.active.lock() {
            if guard
                .as_ref()
                .is_some_and(|cur| cur.owner_token == self.info.owner_token)
            {
                *guard = None;
            }
        }
    }
}

impl WorkspaceLeasePort for StrictFileLockLeasePort {
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        let mut slot = lock_err(&self.active)?;
        if let Some(active) = slot.as_ref() {
            if active.expires_at_epoch_secs > now_epoch_secs {
                return Err(PortError::new(
                    port_error_codes::LOCK_BUSY,
                    PortErrorCategory::Conflict,
                    format!("workspace write lock busy (owner='{}')", active.owner),
                    true,
                ));
            }
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.lock_path)
            .map_err(|e| {
                PortError::new(
                    port_error_codes::LOCK_BUSY,
                    PortErrorCategory::Conflict,
                    format!("lock file busy: {e}"),
                    true,
                )
            })?;
        let token = format!("tok_{}", self.seq.fetch_add(1, Ordering::Relaxed));
        let info = WorkspaceLeaseInfo {
            owner: owner.to_string(),
            owner_token: token,
            acquired_at_epoch_secs: now_epoch_secs,
            expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs.max(5)),
        };
        *slot = Some(info.clone());
        Ok(WorkspaceLeaseGuard::new(Box::new(StrictFileLockHandle {
            info,
            lock_path: self.lock_path.clone(),
            active: Arc::clone(&self.active),
        })))
    }
}

#[derive(Debug, Default)]
struct MemTestRepo {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    cursors: Mutex<BTreeMap<String, DocumentHistoryCursor>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    proposals: Mutex<BTreeMap<String, ProposalRecord>>,
    receipts: Mutex<BTreeMap<String, ProposalTerminalReceipt>>,
}

impl MemTestRepo {
    fn raw_audits(&self) -> Result<Vec<AuditEventRecord>, PortError> {
        Ok(lock_err(&self.audits)?.clone())
    }
}

impl MemTestRepo {
    fn save_document_inner(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let mut docs = lock_err(&self.docs)?;
        match (expected_revision, docs.get(&doc.meta.id)) {
            (None, Some(_)) => return Err(PortError::conflict("exists")),
            (Some(exp), Some(cur)) if cur.document_revision != exp => {
                return Err(PortError::conflict("revision mismatch"));
            }
            (Some(_), None) => return Err(PortError::not_found("missing")),
            _ => {}
        }
        let topo = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        docs.insert(doc.meta.id.clone(), doc.clone());
        Ok(DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: topo,
            full_fingerprint: full,
            updated_at_epoch_secs,
        })
    }
}

impl DocumentReadPort for MemTestRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(lock_err(&self.docs)?.get(id).cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for MemTestRepo {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        ver: Option<&DocumentVersionRecord>,
        audit: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        let ts = ver.map(|v| v.created_at_epoch_secs).unwrap_or(0);
        let summary = self.save_document_inner(expected_rev, doc, ts)?;
        if let Some(v) = ver {
            let mut vers = lock_err(&self.versions)?;
            let vid = v
                .version_id
                .clone()
                .unwrap_or_else(|| format!("ver_{}", vers.len() + 1));
            vers.push(DocumentVersionSnapshot {
                meta: DocumentVersionSummary {
                    version_id: vid.clone(),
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
            });
            lock_err(&self.cursors)?.insert(
                doc.meta.id.clone(),
                DocumentHistoryCursor {
                    document_id: doc.meta.id.clone(),
                    current_version_id: Some(vid),
                    redo_stack: Vec::new(),
                },
            );
        }
        if let Some(ev) = audit {
            self.record_event(ev)?;
        }
        if let Some(rc) = run_cas {
            self.transition_run_cas(RunStateCasUpdate {
                run_id: rc.run_id,
                expected_status: rc.expected_status,
                expected_state_revision: rc.expected_state_revision,
                new_status: rc.new_status,
                updated_artifact: None,
                now_epoch_secs: rc.now_epoch_secs,
                audit_event: None,
                terminal_receipt: rc.terminal_receipt,
            })?;
        }
        Ok(summary)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        let mut docs = lock_err(&self.docs)?;
        let Some(cur) = docs.get(id) else {
            return Err(PortError::not_found("missing"));
        };
        if cur.document_revision != expected_revision {
            return Err(PortError::conflict("revision mismatch"));
        }
        docs.remove(id);
        Ok(())
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<RunCasSpec<'_>>,
        receipt: &ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        self.delete_document(expected_revision, id)?;
        self.record_event(audit_event)?;
        if let Some(rc) = run_cas {
            let mut props = lock_err(&self.proposals)?;
            let prop = props
                .get_mut(rc.run_id)
                .ok_or_else(|| PortError::not_found("missing proposal"))?;
            if prop.status != rc.expected_status
                || prop.state_revision != rc.expected_state_revision
            {
                return Err(PortError::conflict("run cas conflict"));
            }
            prop.status = rc.new_status.to_string();
            prop.state_revision += 1;
        }
        lock_err(&self.receipts)?.insert(receipt.run_id.clone(), receipt.clone());
        Ok(())
    }
}

impl HistoryCursorPort for MemTestRepo {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        Ok(lock_err(&self.cursors)?.get(document_id).cloned())
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        next_cursor: &DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let summary = self.save_document_inner(Some(expected_rev), doc, now_epoch_secs)?;
        lock_err(&self.cursors)?.insert(doc.meta.id.clone(), next_cursor.clone());
        self.record_event(audit_event)?;
        Ok(summary)
    }
}

impl VersionSnapshotPort for MemTestRepo {
    fn create_version(
        &self,
        _doc: &ArchitectureDocument,
        _parent: Option<&str>,
        _actor: &str,
        _summary: &str,
        _ts: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        Err(PortError::not_supported("unused"))
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        Ok(lock_err(&self.versions)?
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
        Ok(lock_err(&self.versions)?
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for MemTestRepo {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        lock_err(&self.audits)?.push(event.clone());
        Ok(())
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        Ok(lock_err(&self.audits)?
            .iter()
            .filter(|e| document_id.is_none_or(|d| e.document_id.as_deref() == Some(d)))
            .take(limit)
            .cloned()
            .collect())
    }
}

impl RuntimeRunStore for MemTestRepo {
    fn save_run(&self, _run: &RuntimeRunRecord) -> Result<(), PortError> {
        Ok(())
    }
    fn get_run(&self, _run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        Ok(None)
    }
    fn list_runs(
        &self,
        _doc_id: &str,
        _kind: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        Ok(Vec::new())
    }
    fn purge_expired_runs(&self, _now: u64) -> Result<usize, PortError> {
        Ok(0)
    }
    fn list_run_sync_summaries(
        &self,
        _kind: &str,
        _limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        Ok(Vec::new())
    }
}
impl ProposalLifecyclePort for MemTestRepo {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        lock_err(&self.proposals)?.insert(record.run_id.clone(), record.clone());
        Ok(())
    }
    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        Ok(lock_err(&self.proposals)?.get(run_id).cloned())
    }
    fn transition_run_cas(&self, u: RunStateCasUpdate<'_>) -> Result<ProposalRecord, PortError> {
        let mut props = lock_err(&self.proposals)?;
        let r = props
            .get_mut(u.run_id)
            .ok_or_else(|| PortError::not_found("missing proposal"))?;
        if r.status != u.expected_status || r.state_revision != u.expected_state_revision {
            return Err(PortError::conflict("proposal CAS conflict"));
        }
        r.status = u.new_status.to_string();
        r.state_revision += 1;
        if let Some(art) = u.updated_artifact {
            r.artifact = art.clone();
        }
        if let Some(rcpt) = u.terminal_receipt {
            lock_err(&self.receipts)?.insert(u.run_id.to_string(), rcpt.clone());
        }
        Ok(r.clone())
    }
    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        Ok(lock_err(&self.receipts)?.get(run_id).cloned())
    }
    fn purge_expired_with_retention(&self, _now: u64, _ret: u64) -> Result<usize, PortError> {
        Ok(0)
    }
}
impl ProposalQueryPort for MemTestRepo {
    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        let items = lock_err(&self.proposals)?
            .values()
            .filter(|r| {
                filter
                    .document_id
                    .as_deref()
                    .is_none_or(|d| r.target_document_id == d)
            })
            .take(filter.limit)
            .cloned()
            .collect();
        Ok((items, None))
    }
    fn list_proposal_sync_summaries_paged(
        &self,
        _kinds: &[&str],
        _cursor: Option<&str>,
        _limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        Ok((Vec::new(), None))
    }
}

#[derive(Debug)]
struct NoopPortStub;

impl ChatHistoryRepository for NoopPortStub {
    fn list_messages(&self, _: &str, _: usize) -> Result<Vec<ChatMessageRecord>, PortError> {
        Ok(Vec::new())
    }
    fn append_message(&self, _: &ChatMessageRecord) -> Result<(), PortError> {
        Ok(())
    }
    fn clear_messages(&self, _: &str) -> Result<usize, PortError> {
        Ok(0)
    }
}
impl ModelProfileRepository for NoopPortStub {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        Ok(Vec::new())
    }
    fn get_profile_with_secret(
        &self,
        _: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        Ok(None)
    }
    fn save_profile_with_clear(
        &self,
        p: SessionModelProfile,
        _: Option<&SecretString>,
        _: bool,
    ) -> Result<SessionModelProfile, PortError> {
        Ok(p)
    }
    fn delete_profile(&self, _: &str) -> Result<(), PortError> {
        Ok(())
    }
    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}
impl SessionByokStore for NoopPortStub {
    fn get_session_provider_secret(&self, _: &str) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
    fn set_session_provider_secret(
        &self,
        _: &str,
        _: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Ok(())
    }
    fn delete_session_provider_secret(&self, _: &str) -> Result<(), PortError> {
        Ok(())
    }
    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }
    fn set_openai_compatible_base_url(&self, _: Option<&str>) -> Result<(), PortError> {
        Ok(())
    }
}
impl AiProviderFactoryPort for NoopPortStub {
    fn build_provider(
        &self,
        _: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError> {
        Err(PortError::not_supported("noop"))
    }
}
impl EndpointUrlValidatorPort for NoopPortStub {
    fn normalize_and_validate_endpoint(&self, _: &str, url: &str) -> Result<String, PortError> {
        Ok(url.to_string())
    }
}
impl AiProviderProbePort for NoopPortStub {
    fn probe_provider<'a>(
        &'a self,
        _: AiProbeRequest,
        _: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, PortError>> {
        Box::pin(async { Err(PortError::not_supported("noop")) })
    }
}
impl SecretReader for NoopPortStub {
    fn get_secret(&self, _: &SecretKey) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }
}
impl SecretWriter for NoopPortStub {
    fn set_secret(&self, _: &SecretKey, _: &SecretString) -> Result<(), PortError> {
        Ok(())
    }
    fn delete_secret(&self, _: &SecretKey) -> Result<(), PortError> {
        Ok(())
    }
}
impl CloudDiscoveryFactoryPort for NoopPortStub {
    fn build_discovery(
        &self,
        _: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        Err(PortError::not_supported("noop"))
    }
    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        Vec::new()
    }
}
impl AwsProfileDiscoveryPort for NoopPortStub {
    fn list_available_profiles(&self) -> AvailableAwsProfiles {
        AvailableAwsProfiles {
            names: vec!["default".to_string()],
            source: "shared_credentials_file".to_string(),
            redacted_status: "ok".to_string(),
        }
    }
}
impl WorkspaceIacReader for NoopPortStub {
    fn list_iac_files(&self, _: usize, _: usize) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        Ok(Vec::new())
    }
    fn read_bounded_iac_file(&self, _: &str, _: usize) -> Result<String, PortError> {
        Err(PortError::not_found("noop"))
    }
}
impl WorkspaceIacWriter for NoopPortStub {
    fn write_iac_files_atomic(&self, _: &[(String, String)]) -> Result<(), PortError> {
        Ok(())
    }
}

fn simple_aws_doc(id: &str) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    Ok(parse_yaml(&format!(
        r#"
schema_version: 1
document_revision: 0
meta:
  id: "{id}"
  title: "S0 Fix Test"
pages:
  - id: "p1"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - {{ id: "vpc_1", kind: "vpc", label: "VPC" }}
      nodes:
        - id: "lambda_1"
          kind: "service"
          label: "Handler"
          parent: "vpc_1"
          catalog_ref: {{ catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }}
        - id: "s3_1"
          kind: "service"
          label: "Bucket"
          catalog_ref: {{ catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }}
      edges:
        - id: "e_1"
          from: "lambda_1"
          to: "s3_1"
          relation: "data_write"
          label: "put"
"#
    ))?)
}

#[test]
fn s0_1_delete_document_with_receipt_atomic_single_lease_no_deadlock() -> TestResult {
    let lock_path =
        std::env::temp_dir().join(format!("p2a_s0_del_lease_{}.lock", std::process::id()));
    let lease_port = StrictFileLockLeasePort::new(lock_path);
    let repo = Arc::new(MemTestRepo::default());
    let entropy = SeqEntropy::new();
    let policy = DefaultApprovalPolicy;
    let verifier = ApprovalTokenGuard::from_entropy(&entropy)?;
    let catalog = CatalogRegistry::from_embedded()?;
    let ws = DocumentLifecycleService::new(
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        &policy,
        &entropy,
    )
    .with_workspace_lease(&lease_port);

    let now = 1_700_000_000u64;
    let doc = simple_aws_doc("del_lease_doc")?;
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "init",
        approval_token: None,
        verifier: &verifier,
        now_epoch_secs: now,
    })?;

    let challenge = ws.request_delete_document_approval(RequestDeleteDocumentApprovalRequest {
        document_id: "del_lease_doc",
        expected_revision: 0,
        actor: ApprovalActor::WebUser,
        nonce: "del_nonce_1".to_string(),
        verifier: &verifier,
        now_epoch_secs: now + 1,
    })?;
    let proposal_id = "prop_del_lease_1";
    repo.save_proposal(&ProposalRecord {
        run_id: proposal_id.to_string(),
        target_document_id: "del_lease_doc".to_string(),
        document_id: Some("del_lease_doc".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_delete_request".to_string(),
        document_revision: 0,
        fingerprint: challenge.topology_fingerprint.clone(),
        engine_version: "p2a-delete/2".to_string(),
        status: "approved_by_human".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({ "approved_by": "web-user" }),
        created_at_epoch_secs: now,
        expires_at_epoch_secs: Some(now + 900),
        updated_at_epoch_secs: None,
    })?;
    let receipt = ProposalTerminalReceipt {
        run_id: proposal_id.to_string(),
        target_document_id: "del_lease_doc".to_string(),
        kind: "mcp_delete_request".to_string(),
        terminal_status: "deleted".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:claude".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: Some("web-user".to_string()),
        summary_redacted: "Deleted document".to_string(),
        result_metadata_json: serde_json::json!({}),
        created_at_epoch_secs: now,
        decided_at_epoch_secs: now + 2,
        retain_until_epoch_secs: now + 86_400,
    };

    // Contention check: while external holder holds the lock, outer entrypoint fails with LOCK_BUSY.
    let lifecycle = DocumentLifecycleService::new(
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        &policy,
        &entropy,
    )
    .with_workspace_lease(&lease_port);
    let held = lease_port.try_acquire_write_lease("external-cli", now + 2, 60)?;
    let busy_err = lifecycle
        .delete_document_with_receipt_atomic(DeleteDocumentWithReceiptRequest {
            expected_revision: 0,
            document_id: "del_lease_doc",
            actor: &ApprovalActor::WebUser,
            approval_token: &challenge.approval_token,
            verifier: &verifier,
            run_cas: RunCasSpec {
                run_id: proposal_id,
                expected_status: "approved_by_human",
                expected_state_revision: 0,
                new_status: "deleted",
                now_epoch_secs: now + 2,
                terminal_receipt: None,
            },
            receipt: &receipt,
            now_epoch_secs: now + 2,
        })
        .err()
        .ok_or("expected LOCK_BUSY when external writer holds lease")?;
    assert!(matches!(
        busy_err,
        ApplicationError::Port(ref pe)
            if pe.category == PortErrorCategory::Conflict && pe.code == port_error_codes::LOCK_BUSY
    ));
    drop(held);

    // Regression check: outer entrypoint acquires lease once; `_inner` MUST NOT re-acquire -> succeeds!
    let summary =
        lifecycle.delete_document_with_receipt_atomic(DeleteDocumentWithReceiptRequest {
            expected_revision: 0,
            document_id: "del_lease_doc",
            actor: &ApprovalActor::WebUser,
            approval_token: &challenge.approval_token,
            verifier: &verifier,
            run_cas: RunCasSpec {
                run_id: proposal_id,
                expected_status: "approved_by_human",
                expected_state_revision: 0,
                new_status: "deleted",
                now_epoch_secs: now + 3,
                terminal_receipt: None,
            },
            receipt: &receipt,
            now_epoch_secs: now + 3,
        })?;
    assert_eq!(summary.id, "del_lease_doc");
    assert!(repo.get_document("del_lease_doc")?.is_none());
    assert!(repo.get_terminal_receipt(proposal_id)?.is_some());

    // Lease MUST be released cleanly after return so next operation acquires successfully.
    let reacquired = lease_port.try_acquire_write_lease("next-writer", now + 4, 60)?;
    drop(reacquired);
    Ok(())
}

#[derive(Debug)]
struct S3LambdaSvgIconResolver;

impl IconAssetResolverPort for S3LambdaSvgIconResolver {
    fn resolve_svg_bytes(&self, relative_asset_path: &str) -> Result<Option<Vec<u8>>, PortError> {
        let svg = match relative_asset_path {
            "icons/services/storage/amazon-simple-storage-service.svg" => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M4 4 H44 V44 H4 Z" fill="#3F8624"/></svg>"##
            }
            "icons/services/compute/aws-lambda.svg" => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M8 40 L24 8 L40 40 Z" fill="#ED7100"/></svg>"##
            }
            "icons/groups/virtual-private-cloud-vpc.svg" => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M6 6 H42 V42 H6 Z" fill="#8C4FFF"/></svg>"##
            }
            _ => return Ok(None),
        };
        Ok(Some(svg.as_bytes().to_vec()))
    }

    fn asset_mode_str(&self) -> &'static str {
        "test-verified-svg"
    }
}

#[test]
fn s0_1_export_architecture_with_scale_preserves_verified_svg_icons() -> TestResult {
    let catalog = Arc::new(CatalogService::new(
        Arc::new(CatalogRegistry::from_embedded()?),
        None,
        None,
        Arc::new(S3LambdaSvgIconResolver),
    ));
    let repo = Arc::new(MemTestRepo::default());
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(SeqEntropy::new());
    let verifier: Arc<dyn ApprovalTokenVerifierPort> =
        Arc::new(ApprovalTokenGuard::from_entropy(entropy.as_ref())?);
    let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let noop = Arc::new(NoopPortStub);
    let models = Arc::new(ModelProfileService::new(
        Arc::clone(&noop) as Arc<dyn ModelProfileRepository>,
        Arc::clone(&noop) as Arc<dyn SessionByokStore>,
        Arc::clone(&noop) as Arc<dyn AiProviderFactoryPort>,
        Arc::clone(&noop) as Arc<dyn EndpointUrlValidatorPort>,
        Arc::clone(&noop) as Arc<dyn AiProviderProbePort>,
        Arc::clone(&noop) as Arc<dyn SecretReader>,
    ));
    let lease = Arc::new(StrictFileLockLeasePort::new(
        std::env::temp_dir().join(format!("p2a_s0_svg_scale_{}.lock", std::process::id())),
    ));
    let services = AppServices::from_ports(AppServicePorts {
        catalog: Arc::clone(&catalog),
        validator: Arc::new(ValidationService::new(Arc::clone(&catalog))),
        iac: Arc::new(IacService::new(Arc::clone(&catalog), None)),
        simulation: Arc::new(SimulationService::new(Arc::clone(&catalog))),
        governance: ArchitectureGovernanceService::new(),
        pricing: PricingService::new(),
        samples: Arc::new(SampleDocumentService::new(Arc::clone(&catalog))),
        models,
        run_store: Arc::clone(&repo) as Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc::clone(&repo) as Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc::clone(&repo) as Arc<dyn ProposalQueryPort>,
        drift_intents: None,
        doc_reads: Arc::clone(&repo) as Arc<dyn DocumentReadPort>,
        doc_writes: Arc::clone(&repo) as Arc<dyn DocumentWritePort>,
        history_cursor: Arc::clone(&repo) as Arc<dyn HistoryCursorPort>,
        versions: Arc::clone(&repo) as Arc<dyn VersionSnapshotPort>,
        audit: Arc::clone(&repo) as Arc<dyn AuditLogPort>,
        chat_history: Arc::clone(&noop) as Arc<dyn ChatHistoryRepository>,
        policy,
        approval_verifier: verifier,
        cloud_discovery_factory: Arc::clone(&noop) as Arc<dyn CloudDiscoveryFactoryPort>,
        aws_profiles: Arc::clone(&noop) as Arc<dyn AwsProfileDiscoveryPort>,
        workspace_iac_reader: Arc::clone(&noop) as Arc<dyn WorkspaceIacReader>,
        workspace_iac_writer: Arc::clone(&noop) as Arc<dyn WorkspaceIacWriter>,
        workspace_lease: lease,
        watermark: None,
        cloud_pricing: None,
        cloud_logs: None,
        cloud_governance: None,
        secret_reader: Arc::clone(&noop) as Arc<dyn SecretReader>,
        secret_writer: Arc::clone(&noop) as Arc<dyn SecretWriter>,
        entropy,
    });

    let doc = simple_aws_doc("svg_icon_doc")?;
    let req = ExportArchitectureRequest {
        format: ExportFormat::Svg,
        ..Default::default()
    };
    let render = services.render_export();
    let baseline = render.export_architecture(&doc, &req, &NeverCancelled)?;
    let with_scale =
        render.export_architecture_with_scale(&doc, &req, Some(1.0), &NeverCancelled)?;

    assert_eq!(with_scale.output.bytes, baseline.output.bytes);
    assert_eq!(with_scale.output.provenance.icons_embedded, 3);
    assert_eq!(with_scale.output.provenance.icons_fallback, 0);
    let svg_text = std::str::from_utf8(&with_scale.output.bytes)?;
    assert!(svg_text.contains("<symbol"));
    assert!(svg_text.contains("M4 4 H44 V44 H4 Z"));
    assert!(svg_text.contains("M8 40 L24 8 L40 40 Z"));
    assert!(render
        .export_architecture_with_scale(&doc, &req, Some(2.0), &NeverCancelled)
        .is_err());
    Ok(())
}

#[derive(Debug, Default)]
struct MigrationFailingRunRepo {
    legacy_calls: AtomicUsize,
}

impl RuntimeRunStore for MigrationFailingRunRepo {
    fn save_run(&self, _: &RuntimeRunRecord) -> Result<(), PortError> {
        self.legacy_calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn get_run(&self, _: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        self.legacy_calls.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }
    fn list_runs(
        &self,
        _: &str,
        _: Option<&str>,
        _: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        self.legacy_calls.fetch_add(1, Ordering::Relaxed);
        Ok(Vec::new())
    }
    fn purge_expired_runs(&self, _: u64) -> Result<usize, PortError> {
        Ok(0)
    }
    fn list_run_sync_summaries(
        &self,
        _: &str,
        _: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        Ok(Vec::new())
    }
}
impl ProposalLifecyclePort for MigrationFailingRunRepo {
    fn save_proposal(&self, _: &ProposalRecord) -> Result<(), PortError> {
        Err(PortError::migration_required(
            "v6 migration required on save_proposal",
        ))
    }
    fn get_proposal(&self, _: &str) -> Result<Option<ProposalRecord>, PortError> {
        Err(PortError::migration_required(
            "v6 migration required on get_proposal",
        ))
    }
    fn transition_run_cas(&self, _: RunStateCasUpdate<'_>) -> Result<ProposalRecord, PortError> {
        Err(PortError::migration_required("v6 migration required"))
    }
    fn get_terminal_receipt(&self, _: &str) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        Err(PortError::migration_required("v6 migration required"))
    }
    fn purge_expired_with_retention(&self, _: u64, _: u64) -> Result<usize, PortError> {
        Err(PortError::migration_required("v6 migration required"))
    }
}
impl ProposalQueryPort for MigrationFailingRunRepo {
    fn query_proposals_paged(
        &self,
        _: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        Err(PortError::migration_required(
            "v6 migration required on query_proposals_paged",
        ))
    }
    fn list_proposal_sync_summaries_paged(
        &self,
        _: &[&str],
        _: Option<&str>,
        _: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        Err(PortError::migration_required("v6 migration required"))
    }
}

#[test]
fn s0_5_migration_required_propagates_without_legacy_fallback() -> TestResult {
    let failing_runs = Arc::new(MigrationFailingRunRepo::default());
    let mem = Arc::new(MemTestRepo::default());
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(SeqEntropy::new());
    let verifier: Arc<dyn ApprovalTokenVerifierPort> =
        Arc::new(ApprovalTokenGuard::from_entropy(entropy.as_ref())?);
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let audit_seq = Arc::new(AuditSequenceCounter::new());
    let records = RuntimeRunRecordService::new(
        Arc::clone(&failing_runs) as Arc<dyn RuntimeRunStore>,
        Arc::clone(&failing_runs) as Arc<dyn ProposalLifecyclePort>,
        Arc::clone(&failing_runs) as Arc<dyn ProposalQueryPort>,
    );
    let previews = ProposalPreviewService::new(
        Arc::clone(&failing_runs) as Arc<dyn RuntimeRunStore>,
        Arc::clone(&failing_runs) as Arc<dyn ProposalLifecyclePort>,
        Arc::clone(&failing_runs) as Arc<dyn ProposalQueryPort>,
        Arc::clone(&mem) as Arc<dyn DocumentReadPort>,
        Arc::clone(&mem) as Arc<dyn VersionSnapshotPort>,
        Arc::clone(&catalog),
    );
    let long_spec = AiLongSpecRunCoordinator::from_config(AiLongSpecRunConfig {
        proposal_lifecycle: failing_runs.as_ref(),
        doc_reads: mem.as_ref(),
        doc_writes: mem.as_ref(),
        history_cursor: mem.as_ref(),
        versions: mem.as_ref(),
        audit: mem.as_ref(),
        policy: policy.as_ref(),
        verifier: verifier.as_ref(),
        catalog: &catalog,
        entropy: entropy.as_ref(),
        audit_seq: &audit_seq,
        workspace_lease: None,
    });

    let assert_mig = |res: Result<(), ApplicationError>| {
        assert!(matches!(
            res,
            Err(ApplicationError::Port(ref pe)) if pe.code == port_error_codes::MIGRATION_REQUIRED
        ));
    };

    assert_mig(
        previews
            .list_mcp_proposals_inbox_workspace(Some("doc_1"), 100, 10)
            .map(|_| ()),
    );
    assert_mig(records.get_proposal_record("prop_1").map(|_| ()));
    assert_mig(
        previews
            .preview_mcp_proposal_workspace(Some("doc_1"), "prop_1", 100)
            .map(|_| ()),
    );
    assert_mig(
        long_spec
            .load_long_spec_preview("prop_1", "doc_1", 100)
            .map(|_| ()),
    );

    let preview = AiProposalPreview {
        status: SemanticHealStatus::ReadyForApproval,
        provenance: ProposalProvenance {
            proposal_id: "prop_ls_1".to_string(),
            document_id: "doc_1".to_string(),
            page_id: "p1".to_string(),
            base_document_revision: 0,
            base_topology_fingerprint: "fp_0".to_string(),
            base_full_fingerprint: "ffp_0".to_string(),
            provider_id: "mock".to_string(),
            model_id: "mock".to_string(),
            request_id: "req_1".to_string(),
            capabilities: AiProviderCapabilities {
                provider_id: "mock".to_string(),
                model_id: "mock".to_string(),
                supports_structured_json: true,
                supports_streaming: false,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 32_768,
                max_output_tokens: 4_096,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            },
            created_at_epoch_secs: 100,
            expires_at_epoch_secs: 900,
            nonce: "n1".to_string(),
            prompt_redactions: 0,
        },
        rounds_used: 1,
        traces: Vec::new(),
        proposed_document: None,
        pass1_document: None,
        patch: None,
        diff: None,
        conflicts: Vec::new(),
        validation: ValidationReport::default(),
        layout_preview: None,
        page_layouts: Vec::new(),
        blueprint: None,
        coverage_report: None,
        long_spec_provenance: None,
        normalization_report: None,
        approval_decision: p2a_ports::ApprovalDecision::Allowed,
        requires_approval: false,
        last_raw_response_redacted: None,
    };
    assert_mig(long_spec.save_long_spec_preview(&preview));
    assert_eq!(failing_runs.legacy_calls.load(Ordering::Relaxed), 0);
    Ok(())
}

#[test]
fn s0_5_approved_by_actor_preserved_on_commit_and_restore_receipts() -> TestResult {
    let repo = Arc::new(MemTestRepo::default());
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(SeqEntropy::new());
    let verifier: Arc<dyn ApprovalTokenVerifierPort> =
        Arc::new(ApprovalTokenGuard::from_entropy(entropy.as_ref())?);
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy: Arc<dyn PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let svc = ProposalDispatchService::from_config(ProposalServiceConfig {
        run_store: Arc::clone(&repo) as Arc<dyn RuntimeRunStore>,
        proposal_lifecycle: Arc::clone(&repo) as Arc<dyn ProposalLifecyclePort>,
        proposal_queries: Arc::clone(&repo) as Arc<dyn ProposalQueryPort>,
        doc_reads: Arc::clone(&repo) as Arc<dyn DocumentReadPort>,
        doc_writes: Arc::clone(&repo) as Arc<dyn DocumentWritePort>,
        history_cursor: Arc::clone(&repo) as Arc<dyn HistoryCursorPort>,
        versions: Arc::clone(&repo) as Arc<dyn VersionSnapshotPort>,
        audit: Arc::clone(&repo) as Arc<dyn AuditLogPort>,
        policy: Arc::clone(&policy),
        verifier: Arc::clone(&verifier),
        catalog: Arc::clone(&catalog),
        entropy: Arc::clone(&entropy),
        audit_seq: Arc::new(AuditSequenceCounter::new()),
        drift_intents: None,
        workspace_lease: None,
    });
    let ws = DocumentLifecycleService::new(
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        policy.as_ref(),
        entropy.as_ref(),
    );

    let now = 1_700_000_000u64;
    let doc0 = simple_aws_doc("actor_doc")?;
    let cat_reg = catalog.snapshot();
    let (_, ver0) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc0,
        catalog: &cat_reg,
        actor: &ApprovalActor::CliUser,
        summary: "v0",
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: now,
    })?;
    let fp0 = fingerprint_topology(&doc0)?;

    // 1. Commit proposal approved by `CliUser` -> terminal receipt MUST record `"cli-user"`.
    let mut doc1 = doc0.clone();
    doc1.meta.title = "Updated by CLI approval".to_string();
    let prop_commit = "prop_commit_cli";
    let agent = ApprovalActor::McpAgent {
        client: "claude".to_string(),
    };
    let tok_commit = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: prop_commit,
            action: ApprovalAction::CommitAiProposal,
            actor: agent.clone(),
            document_id: "actor_doc",
            expected_revision: 0,
            topology_fingerprint: &fp0,
            now_epoch_secs: now + 1,
            ttl_secs: 900,
            nonce: "nonce_commit_cli".to_string(),
        },
        verifier.as_ref(),
    )?;
    let created_commit = svc.create_typed_mcp_proposal(CreateTypedMcpProposalRequest {
        proposal_id: prop_commit.to_string(),
        document_id: "actor_doc".to_string(),
        is_pre_document_draft: false,
        subtype: ProposalSubtype::TopologyPatch,
        base_document_revision: 0,
        base_topology_fingerprint: fp0,
        engine_version: "p2a/1".to_string(),
        proposer_actor: agent.clone(),
        proposed_document: doc1,
        diff: serde_json::json!({ "patch_summary": "Update title" }),
        approval_binding: Some(tok_commit),
        created_at_epoch_secs: now + 1,
        ttl_secs: 900,
    })?;
    repo.transition_run_cas(RunStateCasUpdate {
        run_id: &created_commit.run_id,
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "approved_by_human",
        updated_artifact: Some(&serde_json::json!({
            "schema_version": 2,
            "proposer_actor": agent.audit_label(),
            "approved_by": "cli-user",
            "proposed_doc": created_commit.artifact["proposed_doc"],
            "diff": created_commit.artifact["diff"],
            "approval_binding": created_commit.artifact["approval_binding"],
        })),
        now_epoch_secs: now + 2,
        audit_event: None,
        terminal_receipt: None,
    })?;
    svc.commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
        document_id: "actor_doc".to_string(),
        proposal_id: prop_commit.to_string(),
        expected_document_revision: 0,
        actor: agent.clone(),
        approval_token_id: None,
        now_epoch_secs: now + 3,
    })?;
    let commit_rcpt = repo
        .get_terminal_receipt(prop_commit)?
        .ok_or("missing commit receipt")?;
    assert_eq!(commit_rcpt.reviewer_actor.as_deref(), Some("cli-user"));

    // 2. Restore proposal approved by `CanvasUser` -> terminal receipt MUST record `"canvas-user"`.
    let live_doc1 = repo.get_document("actor_doc")?.ok_or("missing doc rev 1")?;
    let fp1 = fingerprint_topology(&live_doc1)?;
    let prop_restore = "prop_restore_canvas";
    let tok_restore = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: prop_restore,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::CanvasUser,
            document_id: "actor_doc",
            expected_revision: 1,
            topology_fingerprint: &fp1,
            now_epoch_secs: now + 4,
            ttl_secs: 900,
            nonce: "nonce_restore_canvas".to_string(),
        },
        verifier.as_ref(),
    )?;
    let created_restore = svc.create_restore_request_proposal(CreateRestoreRequestProposal {
        proposal_id: prop_restore.to_string(),
        document_id: "actor_doc".to_string(),
        version_id: ver0.version_id.clone(),
        expected_revision: 1,
        proposer_actor: agent.clone(),
        approval_binding: Some(tok_restore),
        created_at_epoch_secs: now + 4,
        ttl_secs: 900,
    })?;
    repo.transition_run_cas(RunStateCasUpdate {
        run_id: &created_restore.run_id,
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "approved_by_human",
        updated_artifact: Some(&serde_json::json!({
            "schema_version": 2,
            "document_id": "actor_doc",
            "version_id": ver0.version_id,
            "proposer_actor": agent.audit_label(),
            "approved_by": "canvas-user",
            "approval_binding": created_restore.artifact["approval_binding"],
        })),
        now_epoch_secs: now + 5,
        audit_event: None,
        terminal_receipt: None,
    })?;
    svc.execute_approved_restore_by_proposal(
        "actor_doc",
        prop_restore,
        1,
        &ApprovalActor::CliUser,
        now + 6,
    )?;
    let restore_rcpt = repo
        .get_terminal_receipt(prop_restore)?
        .ok_or("missing restore receipt")?;
    assert_eq!(restore_rcpt.reviewer_actor.as_deref(), Some("canvas-user"));
    Ok(())
}

#[test]
fn s0_5_audit_details_redacted_never_writes_token_nonce() -> TestResult {
    let repo = Arc::new(MemTestRepo::default());
    let entropy = SeqEntropy::new();
    let policy = DefaultApprovalPolicy;
    let verifier = ApprovalTokenGuard::from_entropy(&entropy)?;
    let catalog = CatalogRegistry::from_embedded()?;
    let ws = DocumentLifecycleService::new(
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        &policy,
        &entropy,
    );
    let canvas = CanvasEditService::new(ws.clone());
    let undo_redo = UndoRedoService::new(ws.clone());
    let now = 1_700_000_000u64;

    // Seed v0 with vpc_1 -> lambda_1 -> s3_1.
    let mut doc0 = simple_aws_doc("audit_nonce_doc")?;
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc0,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "seed",
        approval_token: None,
        verifier: &verifier,
        now_epoch_secs: now,
    })?;

    // 1. Destructive save_document (`save_replace.rs`) with explicit secret nonce.
    let fp0 = fingerprint_topology(&doc0)?;
    let tok_replace = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &replace_document_proposal_id("audit_nonce_doc", 0),
            action: ApprovalAction::ImportOverwrite,
            actor: ApprovalActor::WebUser,
            document_id: "audit_nonce_doc",
            expected_revision: 0,
            topology_fingerprint: &fp0,
            now_epoch_secs: now + 1,
            ttl_secs: 300,
            nonce: "SECRET_NONCE_SAVE_99".to_string(),
        },
        &verifier,
    )?;
    let mut doc1 = doc0.clone();
    doc1.document_revision = 1;
    doc1.pages[0].topology.edges.clear();
    doc1.pages[0].topology.nodes.retain(|n| n.id != "s3_1");
    ws.save_document(SaveDocumentRequest {
        expected_revision: Some(0),
        doc: &doc1,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "destructive replace",
        approval_token: Some(&tok_replace),
        verifier: &verifier,
        now_epoch_secs: now + 1,
    })?;

    // 2. Destructive apply_topology_command (`commands/atomic_ops.rs`) deleting `vpc_1` with child.
    doc0.meta.id = "audit_nonce_doc".to_string();
    let saved1 = repo
        .get_document("audit_nonce_doc")?
        .ok_or("missing doc1")?;
    let fp1 = fingerprint_topology(&saved1)?;
    let tok_cmd = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "req_del_vpc",
            action: ApprovalAction::DeleteContainerWithChildren,
            actor: ApprovalActor::WebUser,
            document_id: "audit_nonce_doc",
            expected_revision: 1,
            topology_fingerprint: &fp1,
            now_epoch_secs: now + 2,
            ttl_secs: 300,
            nonce: "SECRET_NONCE_CMD_88".to_string(),
        },
        &verifier,
    )?;
    canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "audit_nonce_doc",
        expected_revision: 1,
        patch: &TopologyPatch {
            patch_kind: "topology".to_string(),
            patch_version: 1,
            document_revision: Some(1),
            target_page_id: "p1".to_string(),
            base_topology_fingerprint: fp1,
            base_full_fingerprint: None,
            summary: "Delete vpc".to_string(),
            source: PatchSource {
                actor: PatchActor::Canvas,
                provider: None,
                request_id: "req_del_vpc".to_string(),
            },
            operations: vec![TopologyOperation::DeleteContainer {
                id: "vpc_1".to_string(),
                cascade: true,
            }],
        },
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&tok_cmd),
        verifier: &verifier,
        now_epoch_secs: now + 2,
    })?;

    // 3. Undo & Redo (`undo_redo.rs`) with explicit secret nonces.
    let saved2 = repo
        .get_document("audit_nonce_doc")?
        .ok_or("missing doc2")?;
    let fp2 = fingerprint_topology(&saved2)?;
    let history = undo_redo.get_history_state("audit_nonce_doc")?;
    let undo_target = history
        .undo_target_version_id
        .ok_or("missing undo target")?;
    let tok_undo = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &undo_target,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: "audit_nonce_doc",
            expected_revision: 2,
            topology_fingerprint: &fp2,
            now_epoch_secs: now + 3,
            ttl_secs: 300,
            nonce: "SECRET_NONCE_UNDO_77".to_string(),
        },
        &verifier,
    )?;
    let undo_res = undo_redo.undo_document(
        "audit_nonce_doc",
        2,
        &ApprovalActor::WebUser,
        Some(&tok_undo),
        &verifier,
        now + 3,
    )?;
    let fp3 = fingerprint_topology(&undo_res.document)?;
    let redo_target = undo_res
        .history
        .redo_target_version_id
        .ok_or("missing redo target")?;
    let tok_redo = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &redo_target,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: "audit_nonce_doc",
            expected_revision: 3,
            topology_fingerprint: &fp3,
            now_epoch_secs: now + 4,
            ttl_secs: 300,
            nonce: "SECRET_NONCE_REDO_66".to_string(),
        },
        &verifier,
    )?;
    undo_redo.redo_document(
        "audit_nonce_doc",
        3,
        &ApprovalActor::WebUser,
        Some(&tok_redo),
        &verifier,
        now + 4,
    )?;

    // Check RAW stored audit events directly (before `AppServices::list_audit_events` sanitization).
    let raw_events = repo.raw_audits()?;
    assert!(raw_events.len() >= 4);
    for evt in &raw_events {
        let serialized = evt.details_redacted.to_string();
        assert!(
            evt.details_redacted.get("token_nonce").is_none(),
            "event {} leaked token_nonce",
            evt.action
        );
        assert!(
            evt.details_redacted.get("nonce").is_none(),
            "event {} leaked nonce",
            evt.action
        );
        for secret in [
            "SECRET_NONCE_SAVE_99",
            "SECRET_NONCE_CMD_88",
            "SECRET_NONCE_UNDO_77",
            "SECRET_NONCE_REDO_66",
        ] {
            assert!(
                !serialized.contains(secret),
                "event {} leaked raw secret",
                evt.action
            );
        }
    }
    assert!(raw_events.iter().any(|e| {
        e.action == "undo_document"
            && e.details_redacted
                .get("token_id")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.starts_with("tok_"))
    }));
    Ok(())
}

#[derive(Debug)]
struct StubPricingPort {
    quote_rds_live: Option<f64>,
}

impl CloudPricingPort for StubPricingPort {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_price(&self) -> bool {
        true
    }

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            if request.service_code == "AmazonRDS" {
                if let Some(monthly) = self.quote_rds_live {
                    return Ok(Some(PriceQuote {
                        service_code: request.service_code,
                        region: request.region,
                        hourly_usd: monthly / 730.0,
                        monthly_usd_est: monthly,
                        source: "aws-pricing-live-test".to_string(),
                        effective_date: "2026-12-01".to_string(),
                        unit: p2a_ports::PriceUnit::PerHour,
                        unit_price_usd: monthly / 730.0,
                        ..Default::default()
                    }));
                }
            }
            Ok(None)
        })
    }
}

#[test]
fn s0_5_online_pricing_multipage_dedup_and_nested_container_rollup_parity() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "mp_online_parity", title: "Multi-Page Nested Parity" }
pages:
  - id: "p1"
    name: "Compute"
    topology:
      containers:
        - { id: "vpc_1", kind: "vpc", label: "VPC-1" }
        - { id: "az_1", kind: "az", label: "AZ-1", parent: "vpc_1" }
        - { id: "sub_1", kind: "private_subnet", label: "Sub-1", parent: "az_1" }
      nodes:
        - id: "ec2_1"
          label: "EC2"
          parent: "sub_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2" }
          pricing: { sku: "t4g.medium", quantity: 2 }
        - id: "br_1"
          label: "Bedrock"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "br", kind: "service", slug: "amazon-bedrock" }
        - id: "shared_s3_p1"
          label: "Shared Lake P1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          aws_ref: { arn: "arn:aws:s3:::shared-lake", source: "manual" }
  - id: "p2"
    name: "Data"
    topology:
      containers:
        - { id: "vpc_2", kind: "vpc", label: "VPC-2" }
        - { id: "sub_2", kind: "private_subnet", label: "Sub-2", parent: "vpc_2" }
      nodes:
        - id: "rds_2"
          label: "RDS"
          parent: "sub_2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
        - id: "shared_s3_p2"
          label: "Shared Lake P2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
          aws_ref: { arn: "arn:aws:s3:::shared-lake", source: "manual" }
        - id: "sf_2"
          label: "StepFunctions"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sfn", kind: "service", slug: "aws-step-functions" }
"#,
    )?;

    // 1. All-fallback online vs offline MUST match 100% across both pages, shared ARN dedup, and nested containers.
    let fallback_port = StubPricingPort {
        quote_rds_live: None,
    };
    let fallback_outcome = block_on_ready(estimate_online_cost(
        &doc,
        Some("us-east-1"),
        &fallback_port,
        &NeverCancelled,
    ))??;
    assert_eq!(
        fallback_outcome.report.line_items,
        fallback_outcome.offline_baseline.line_items
    );
    assert_eq!(
        fallback_outcome.report.totals_by_container,
        fallback_outcome.offline_baseline.totals_by_container
    );
    assert_eq!(fallback_outcome.report.line_items.len(), 5);
    assert_eq!(fallback_outcome.discrepancy.delta_monthly_usd_est, 0.0);
    assert_eq!(fallback_outcome.discrepancy.delta_pct, 0.0);
    assert!(fallback_outcome
        .report
        .totals_by_container
        .contains_key("sub_1"));
    assert!(fallback_outcome
        .report
        .totals_by_container
        .contains_key("az_1"));
    assert!(fallback_outcome
        .report
        .totals_by_container
        .contains_key("vpc_1"));
    assert!(fallback_outcome
        .report
        .totals_by_container
        .contains_key("sub_2"));
    assert!(fallback_outcome
        .report
        .totals_by_container
        .contains_key("vpc_2"));

    // 2. Live quote on page 2 nested container updates both `sub_2` and ancestor `vpc_2`, dedups shared ARN.
    let live_port = StubPricingPort {
        quote_rds_live: Some(250.0),
    };
    let live_outcome = block_on_ready(estimate_online_cost(
        &doc,
        Some("us-east-1"),
        &live_port,
        &NeverCancelled,
    ))??;
    assert_eq!(live_outcome.live_quoted_nodes, vec!["rds_2".to_string()]);
    assert_eq!(live_outcome.report.line_items.len(), 5);
    assert_eq!(
        live_outcome
            .report
            .totals_by_container
            .get("sub_2")
            .copied(),
        Some(250.0)
    );
    assert_eq!(
        live_outcome
            .report
            .totals_by_container
            .get("vpc_2")
            .copied(),
        Some(250.0)
    );
    let expected_cmp =
        compare_pricing_reports(&live_outcome.offline_baseline, &live_outcome.report);
    assert_eq!(live_outcome.discrepancy, expected_cmp);
    assert!(live_outcome.discrepancy.delta_monthly_usd_est > 0.0);
    Ok(())
}

#[test]
fn s0_7_backend_assigns_document_revision_from_cas_and_rejects_stale_cas() -> TestResult {
    let repo = Arc::new(MemTestRepo::default());
    let entropy = SeqEntropy::new();
    let policy = DefaultApprovalPolicy;
    let verifier = ApprovalTokenGuard::from_entropy(&entropy)?;
    let catalog = CatalogRegistry::from_embedded()?;
    let ws = DocumentLifecycleService::new(
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        repo.as_ref(),
        &policy,
        &entropy,
    );
    let now = 1_700_000_000u64;

    // 1. Initial create with non-zero input revision -> backend assigns revision 0.
    let mut initial = simple_aws_doc("rev_assign_doc")?;
    initial.document_revision = 99;
    let (sum0, ver0) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &initial,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "create",
        approval_token: None,
        verifier: &verifier,
        now_epoch_secs: now,
    })?;
    assert_eq!(sum0.document_revision, 0);
    assert_eq!(ver0.document_revision, 0);

    // 2. Update with `expected_revision = Some(0)` while client doc still has `document_revision = 0` -> backend assigns 1.
    let mut update1 = simple_aws_doc("rev_assign_doc")?;
    update1.document_revision = 0;
    update1.meta.title = "Title Rev 1".to_string();
    let (sum1, ver1) = ws.save_document(SaveDocumentRequest {
        expected_revision: Some(0),
        doc: &update1,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "update 1",
        approval_token: None,
        verifier: &verifier,
        now_epoch_secs: now + 1,
    })?;
    assert_eq!(sum1.document_revision, 1);
    assert_eq!(ver1.document_revision, 1);
    let stored1 = repo
        .get_document("rev_assign_doc")?
        .ok_or("missing stored rev 1")?;
    assert_eq!(stored1.document_revision, 1);

    // 3. Update with `expected_revision = Some(1)` while client doc has `document_revision = 0` -> backend assigns 2.
    let mut update2 = simple_aws_doc("rev_assign_doc")?;
    update2.document_revision = 0;
    update2.meta.title = "Title Rev 2".to_string();
    let (sum2, _) = ws.save_document(SaveDocumentRequest {
        expected_revision: Some(1),
        doc: &update2,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "update 2",
        approval_token: None,
        verifier: &verifier,
        now_epoch_secs: now + 2,
    })?;
    assert_eq!(sum2.document_revision, 2);

    // 4. Stale CAS `Some(0)` against live revision 2 STILL returns EditGateConflict.
    let stale_err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: Some(0),
            doc: &update2,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "stale",
            approval_token: None,
            verifier: &verifier,
            now_epoch_secs: now + 3,
        })
        .err()
        .ok_or("expected EditGateConflict on stale CAS")?;
    assert!(matches!(
        stale_err,
        ApplicationError::EditGateConflict {
            expected_revision: 0,
            actual_revision: 2,
            ..
        }
    ));
    Ok(())
}
