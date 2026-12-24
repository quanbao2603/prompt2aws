//! Cryptographic approval enforcement tests for `p2a-application` (`P0-2`).
//!
//! Verifies HMAC verification, replay protection, destructive delete guards, and
//! `restore_version` target revision reporting inside `AiArchitectureService` and
//! `DocumentLifecycleService` / `VersionHistoryService` / `CanvasEditService` using pure in-memory ports (zero SQLite/Tokio/OS deps).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::SemanticHealConfig;
use p2a_application::{
    AiArchitectureService, ApplyTopologyCommandRequest, ApprovalTokenService, CanvasEditService,
    CommitProposalRequest, DefaultApprovalPolicy, DeleteDocumentApprovedRequest,
    DocumentLifecycleService, IssueActionTokenRequest, PatchTopologyRequest,
    RequestDeleteDocumentApprovalRequest, RestoreVersionRequest, SaveDocumentRequest,
    VersionHistoryService,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutOptions;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalTokenVerifierPort,
    AuditEventRecord, AuditLogPort, BoxFuture, CancellationCheck, DocumentReadPort,
    DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary,
    DocumentWritePort, EntropySourcePort, HistoryCursorPort, NetworkState, NeverCancelled,
    PolicyPort, PortError, ProposedAction, TokenUsage, VersionSnapshotPort,
};

struct DeterministicTestEntropy(std::sync::atomic::AtomicU8);

impl DeterministicTestEntropy {
    fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(1))
    }
}

impl EntropySourcePort for DeterministicTestEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        let v = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        dest.fill(v);
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml, AiSelection,
    ArchitectureDocument, PatchActor, PatchSource, TopologyOperation, TopologyPatch,
};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct InMemoryWorkspaceRepo {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
}

impl InMemoryWorkspaceRepo {
    fn new() -> Self {
        Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
        }
    }

    fn audit_events(&self) -> Vec<AuditEventRecord> {
        self.audits.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn save_document_inner(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let mut guard = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        match (expected_revision, guard.get(&doc.meta.id)) {
            (None, Some(_)) => {
                return Err(PortError::conflict("document already exists"));
            }
            (Some(exp), Some(existing)) if existing.document_revision != exp => {
                return Err(PortError::conflict(format!(
                    "expected revision {exp}, got {}",
                    existing.document_revision
                )));
            }
            (Some(_), None) => {
                return Err(PortError::not_found("document not found"));
            }
            _ => {}
        }
        let topo_fp = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full_fp = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        guard.insert(doc.meta.id.clone(), doc.clone());
        Ok(DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            updated_at_epoch_secs,
        })
    }
}

impl DocumentReadPort for InMemoryWorkspaceRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        let guard = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(guard.get(id).cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for InMemoryWorkspaceRepo {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        if run_cas.is_some() {
            return Err(PortError::not_supported(
                "run_cas not configured on InMemoryWorkspaceRepo",
            ));
        }
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .or_else(|| audit_event.map(|e| e.created_at_epoch_secs))
            .unwrap_or(0);
        let summary = self.save_document_inner(expected_rev, doc, ts)?;
        if let Some(ver) = version_snapshot {
            let mut guard = self
                .versions
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?;
            let vid = ver
                .version_id
                .clone()
                .unwrap_or_else(|| format!("ver_{}", guard.len() + 1));
            let meta = DocumentVersionSummary {
                version_id: vid,
                document_id: doc.meta.id.clone(),
                document_revision: doc.document_revision,
                parent_version_id: ver.parent_version_id.clone(),
                actor: ver.actor.clone(),
                summary: ver.summary.clone(),
                topology_fingerprint: summary.topology_fingerprint.clone(),
                full_fingerprint: summary.full_fingerprint.clone(),
                created_at_epoch_secs: ver.created_at_epoch_secs,
            };
            guard.push(DocumentVersionSnapshot {
                meta,
                document: doc.clone(),
            });
        }
        if let Some(ev) = audit_event {
            self.record_event(ev)?;
        }
        Ok(summary)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        let mut guard = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let Some(existing) = guard.get(id) else {
            return Err(PortError::not_found(format!("document '{id}' not found")));
        };
        if existing.document_revision != expected_revision {
            return Err(PortError::conflict(format!(
                "expected revision {expected_revision}, got {}",
                existing.document_revision
            )));
        }
        guard.remove(id);
        Ok(())
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        if run_cas.is_some() {
            return Err(PortError::not_supported(
                "run_cas not configured on InMemoryWorkspaceRepo",
            ));
        }
        self.delete_document(expected_revision, id)?;
        self.record_event(audit_event)
    }
}

impl HistoryCursorPort for InMemoryWorkspaceRepo {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<p2a_ports::DocumentHistoryCursor>, PortError> {
        let list = self.list_versions(document_id)?;
        Ok(list.first().map(|v| p2a_ports::DocumentHistoryCursor {
            document_id: document_id.to_string(),
            current_version_id: Some(v.version_id.clone()),
            redo_stack: Vec::new(),
        }))
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        _next_cursor: &p2a_ports::DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let sum = self.save_document_inner(Some(expected_rev), doc, now_epoch_secs)?;
        self.record_event(audit_event)?;
        Ok(sum)
    }
}

impl VersionSnapshotPort for InMemoryWorkspaceRepo {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let mut guard = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let vid = format!("ver_{}", guard.len() + 1);
        let topo_fp = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full_fp = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let meta = DocumentVersionSummary {
            version_id: vid,
            document_id: doc.meta.id.clone(),
            document_revision: doc.document_revision,
            parent_version_id: parent_version_id.map(str::to_string),
            actor: actor.to_string(),
            summary: summary.to_string(),
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            created_at_epoch_secs,
        };
        guard.push(DocumentVersionSnapshot {
            meta: meta.clone(),
            document: doc.clone(),
        });
        Ok(meta)
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        let guard = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(guard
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
        let guard = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(guard
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for InMemoryWorkspaceRepo {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let mut guard = self
            .audits
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        guard.push(event.clone());
        Ok(())
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        let guard = self
            .audits
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(guard
            .iter()
            .filter(|e| document_id.is_none_or(|id| e.document_id.as_deref() == Some(id)))
            .take(limit)
            .cloned()
            .collect())
    }
}

struct RecordingPolicy {
    inner: DefaultApprovalPolicy,
    seen: Mutex<Vec<ProposedAction>>,
}

impl RecordingPolicy {
    fn new() -> Self {
        Self {
            inner: DefaultApprovalPolicy,
            seen: Mutex::new(Vec::new()),
        }
    }

    fn actions(&self) -> Vec<ProposedAction> {
        self.seen.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl PolicyPort for RecordingPolicy {
    fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        if let Ok(mut guard) = self.seen.lock() {
            guard.push(action.clone());
        }
        self.inner.evaluate_approval(actor, action)
    }
}

fn sample_aws_doc() -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let doc = parse_yaml(
        r#"
schema_version: 1
document_revision: 0
meta:
  id: "doc_sec_test"
  title: "Security Approval Test Arch"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "region_1", kind: "region", label: "us-east-1", parent: "aws_cloud" }
        - { id: "vpc_1", kind: "vpc", label: "Prod VPC", parent: "region_1" }
        - { id: "empty_box", kind: "group", label: "Empty Group", parent: "region_1" }
      nodes:
        - id: "api_gw"
          kind: "service"
          label: "API Gateway"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:networking-content-delivery:amazon-api-gateway"
            kind: "service"
            category: "networking-content-delivery"
            slug: "amazon-api-gateway"
        - id: "lambda_fn"
          kind: "service"
          label: "Order Lambda"
          parent: "vpc_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
        - id: "orphan_sqs"
          kind: "service"
          label: "Detached Queue"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:application-integration:amazon-simple-queue-service"
            kind: "service"
            category: "application-integration"
            slug: "amazon-simple-queue-service"
      edges:
        - { id: "e_api_lambda", from: "api_gw", to: "lambda_fn", relation: "traffic", label: "invoke" }
"#,
    )?;
    Ok(canonicalize_document(&doc))
}

#[test]
fn commit_proposal_rejects_unsigned_forged_and_replayed_tokens_cryptographically() -> TestResult {
    fn poll_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => Ok(out),
            Poll::Pending => Err("inline mock future must complete immediately".into()),
        }
    }

    struct InlineProvider(String);
    impl AiProviderPort for InlineProvider {
        fn provider_id(&self) -> &str {
            "inline-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "inline-mock".to_string(),
                model_id: "mock-v1".to_string(),
                supports_structured_json: true,
                supports_streaming: false,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 65536,
                max_output_tokens: 2048,
                network_state: NetworkState::LocalOnly,
                data_residency: "in-memory".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            let content = self.0.clone();
            Box::pin(async move {
                Ok(AiCompletionResponse {
                    provider_id: "inline-mock".to_string(),
                    model_id: "mock-v1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let doc = sample_aws_doc()?;
    let base_fp = fingerprint_topology(&doc)?;

    let valid_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Add SQS event queue",
        "source": { "actor": "ai", "provider": "inline-mock", "request_id": "req-crypto-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "sqs_events",
                "kind": "service",
                "label": "Order Events Queue",
                "parent": "region_1",
                "catalog_ref": {
                    "catalog_id": "aws-icons",
                    "entry_id": "service:application-integration:amazon-simple-queue-service",
                    "kind": "service",
                    "category": "application-integration",
                    "slug": "amazon-simple-queue-service"
                }
            }
        }]
    })
    .to_string();

    let preview = poll_ready(svc.patch_topology(
        &InlineProvider(valid_patch),
        &doc,
        &PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Add SQS event queue".to_string(),
            selection: AiSelection::default(),
            request_id: "req-crypto-1".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: SemanticHealConfig::default(),
            layout_options: LayoutOptions::default(),
            history_context: Vec::new(),
        },
        &NeverCancelled,
    ))??;
    assert_eq!(
        preview.status,
        p2a_ai::SemanticHealStatus::ReadyForApproval,
        "unexpected preview status: validation={:?}, conflicts={:?}, traces={:?}",
        preview.validation,
        preview.conflicts,
        preview.traces
    );

    let real_guard = ApprovalTokenGuard::from_key_bytes([0x11u8; 32]);
    let attacker_guard = ApprovalTokenGuard::from_key_bytes([0x22u8; 32]);

    // 1. Unsigned token MUST be rejected.
    let unsigned_tok =
        AiArchitectureService::issue_approval_token(&preview, ApprovalActor::WebUser)?;
    let unsigned_err = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp.clone(),
            actor: ApprovalActor::WebUser,
            approval_token: Some(unsigned_tok.clone()),
            now_epoch_secs: 1_700_000_100,
        },
        &real_guard,
    );
    assert_eq!(
        unsigned_err.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // 2. Token signed by a different (attacker) key MUST be rejected.
    let mut forged_tok = unsigned_tok;
    attacker_guard.sign_token(&mut forged_tok)?;
    let forged_err = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp.clone(),
            actor: ApprovalActor::WebUser,
            approval_token: Some(forged_tok),
            now_epoch_secs: 1_700_000_100,
        },
        &real_guard,
    );
    assert_eq!(
        forged_err.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // 3. Valid signed token succeeds ONCE and replay MUST be rejected.
    let valid_tok = AiArchitectureService::issue_signed_approval_token(
        &preview,
        ApprovalActor::WebUser,
        &real_guard,
    )?;
    let first = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp.clone(),
            actor: ApprovalActor::WebUser,
            approval_token: Some(valid_tok.clone()),
            now_epoch_secs: 1_700_000_100,
        },
        &real_guard,
    )?;
    assert_eq!(first.document.document_revision, 1);

    let replay = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp,
            actor: ApprovalActor::WebUser,
            approval_token: Some(valid_tok),
            now_epoch_secs: 1_700_000_101,
        },
        &real_guard,
    );
    assert_eq!(
        replay.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    Ok(())
}

#[test]
fn restore_version_enforces_crypto_token_and_reports_actual_target_version_revision() -> TestResult
{
    let repo = InMemoryWorkspaceRepo::new();
    let policy = RecordingPolicy::new();
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let history = VersionHistoryService::new(ws.clone());
    let real_guard = ApprovalTokenGuard::from_key_bytes([0x33u8; 32]);
    let attacker_guard = ApprovalTokenGuard::from_key_bytes([0x44u8; 32]);

    // Save rev 0 -> ver_1, rev 1 -> ver_2, rev 2 -> ver_3.
    let catalog = CatalogRegistry::from_embedded()?;
    let mut doc = sample_aws_doc()?;
    let (_s0, ver0) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "init rev 0",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 1_000,
    })?;
    doc.document_revision = 1;
    doc.meta.title = "Rev 1 Title".to_string();
    let (_s1, _ver1) = ws.save_document(SaveDocumentRequest {
        expected_revision: Some(0),
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "edit rev 1",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 1_100,
    })?;
    doc.document_revision = 2;
    doc.meta.title = "Rev 2 Title".to_string();
    let (s2, _ver2) = ws.save_document(SaveDocumentRequest {
        expected_revision: Some(1),
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "edit rev 2",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 1_200,
    })?;

    // Forged token signed by attacker MUST fail restore.
    let forged_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &ver0.version_id,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: &doc.meta.id,
            expected_revision: 2,
            topology_fingerprint: &s2.topology_fingerprint,
            now_epoch_secs: 1_300,
            ttl_secs: 600,
            nonce: "nonce_forged".to_string(),
        },
        &attacker_guard,
    )?;
    let forged_res = history.restore_version(RestoreVersionRequest {
        document_id: &doc.meta.id,
        version_id: &ver0.version_id,
        expected_revision: 2,
        actor: &ApprovalActor::WebUser,
        approval_token: &forged_tok,
        verifier: &real_guard,
        now_epoch_secs: 1_310,
    });
    assert_eq!(
        forged_res.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // Valid cryptographically signed token restores ver0 (actual revision 0, NOT current revision 2!).
    let valid_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &ver0.version_id,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: &doc.meta.id,
            expected_revision: 2,
            topology_fingerprint: &s2.topology_fingerprint,
            now_epoch_secs: 1_300,
            ttl_secs: 600,
            nonce: "nonce_restore_ok".to_string(),
        },
        &real_guard,
    )?;
    let restored = history.restore_version(RestoreVersionRequest {
        document_id: &doc.meta.id,
        version_id: &ver0.version_id,
        expected_revision: 2,
        actor: &ApprovalActor::WebUser,
        approval_token: &valid_tok,
        verifier: &real_guard,
        now_epoch_secs: 1_320,
    })?;
    assert_eq!(restored.target_version_revision, 0);
    assert_eq!(restored.document.document_revision, 3);
    assert_eq!(restored.document.meta.title, "Security Approval Test Arch");

    // Verify PolicyPort received the actual target version's revision (0), NOT expected_revision (2).
    let restore_actions: Vec<u64> = policy
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            ProposedAction::RestoreVersion { target_version, .. } => Some(target_version),
            _ => None,
        })
        .collect();
    assert!(!restore_actions.is_empty());
    assert!(restore_actions.iter().all(|&rev| rev == 0));

    // Verify audit event recorded target_version_revision == 0.
    let audit_ok = repo
        .audit_events()
        .into_iter()
        .find(|e| e.action == "restore_version" && e.status == "succeeded")
        .ok_or("expected succeeded restore_version audit event")?;
    assert_eq!(audit_ok.details_redacted["target_version_revision"], 0);

    // Replay of the exact same restore token MUST fail (even if revision is forced back).
    let replay_res = history.restore_version(RestoreVersionRequest {
        document_id: &doc.meta.id,
        version_id: &ver0.version_id,
        expected_revision: 3,
        actor: &ApprovalActor::WebUser,
        approval_token: &valid_tok,
        verifier: &real_guard,
        now_epoch_secs: 1_330,
    });
    assert_eq!(
        replay_res.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );
    Ok(())
}

#[test]
fn apply_topology_command_guards_destructive_deletes_with_crypto_approval() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let repo = InMemoryWorkspaceRepo::new();
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let canvas = CanvasEditService::new(ws.clone());
    let real_guard = ApprovalTokenGuard::from_key_bytes([0x55u8; 32]);
    let attacker_guard = ApprovalTokenGuard::from_key_bytes([0x66u8; 32]);

    let doc = sample_aws_doc()?;
    let (s0, _) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        summary: "init",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 2_000,
    })?;

    // 1. Non-destructive delete of empty container & disconnected node succeeds WITHOUT token.
    let safe_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: s0.topology_fingerprint.clone(),
        base_full_fingerprint: None,
        summary: "Delete empty group and detached queue".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-safe-del-1".to_string(),
        },
        operations: vec![
            TopologyOperation::DeleteContainer {
                id: "empty_box".to_string(),
                cascade: false,
            },
            TopologyOperation::DeleteNode {
                id: "orphan_sqs".to_string(),
                cascade: false,
            },
        ],
    };
    let safe_res = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 0,
        patch: &safe_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 2_010,
    })?;
    assert_eq!(safe_res.document.document_revision, 1);

    // 2. Destructive DeleteNode (api_gw has connected edge e_api_lambda) MUST fail without token & with forged token.
    let del_node_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(1),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: safe_res.summary.topology_fingerprint.clone(),
        base_full_fingerprint: None,
        summary: "Delete API Gateway with connected edge".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-del-node-1".to_string(),
        },
        operations: vec![TopologyOperation::DeleteNode {
            id: "api_gw".to_string(),
            cascade: true,
        }],
    };
    let missing_tok = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 1,
        patch: &del_node_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 2_020,
    });
    assert_eq!(
        missing_tok.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    let forged_node_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "req-del-node-1",
            action: ApprovalAction::DeleteNodeWithEdges,
            actor: ApprovalActor::CanvasUser,
            document_id: &doc.meta.id,
            expected_revision: 1,
            topology_fingerprint: &safe_res.summary.topology_fingerprint,
            now_epoch_secs: 2_020,
            ttl_secs: 600,
            nonce: "nonce_forged_node".to_string(),
        },
        &attacker_guard,
    )?;
    let forged_node_res = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 1,
        patch: &del_node_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: Some(&forged_node_tok),
        verifier: &real_guard,
        now_epoch_secs: 2_021,
    });
    assert_eq!(
        forged_node_res.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    let valid_node_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "req-del-node-1",
            action: ApprovalAction::DeleteNodeWithEdges,
            actor: ApprovalActor::CanvasUser,
            document_id: &doc.meta.id,
            expected_revision: 1,
            topology_fingerprint: &safe_res.summary.topology_fingerprint,
            now_epoch_secs: 2_020,
            ttl_secs: 600,
            nonce: "nonce_valid_node".to_string(),
        },
        &real_guard,
    )?;
    let del_node_ok = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 1,
        patch: &del_node_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: Some(&valid_node_tok),
        verifier: &real_guard,
        now_epoch_secs: 2_022,
    })?;
    assert_eq!(del_node_ok.document.document_revision, 2);
    assert!(del_node_ok.document.pages[0].topology.edges.is_empty());

    // 3. Destructive DeleteContainer (vpc_1 contains child node lambda_fn) MUST fail without token or wrong action.
    let del_container_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(2),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: del_node_ok.summary.topology_fingerprint.clone(),
        base_full_fingerprint: None,
        summary: "Delete VPC container with children".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-del-vpc-1".to_string(),
        },
        operations: vec![TopologyOperation::DeleteContainer {
            id: "vpc_1".to_string(),
            cascade: true,
        }],
    };
    let no_ctr_tok = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 2,
        patch: &del_container_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 2_030,
    });
    assert_eq!(
        no_ctr_tok.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    let wrong_action_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "req-del-vpc-1",
            action: ApprovalAction::DeleteNodeWithEdges,
            actor: ApprovalActor::CanvasUser,
            document_id: &doc.meta.id,
            expected_revision: 2,
            topology_fingerprint: &del_node_ok.summary.topology_fingerprint,
            now_epoch_secs: 2_030,
            ttl_secs: 600,
            nonce: "nonce_wrong_act".to_string(),
        },
        &real_guard,
    )?;
    let wrong_act_res = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 2,
        patch: &del_container_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: Some(&wrong_action_tok),
        verifier: &real_guard,
        now_epoch_secs: 2_031,
    });
    assert_eq!(
        wrong_act_res.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    let valid_ctr_tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "req-del-vpc-1",
            action: ApprovalAction::DeleteContainerWithChildren,
            actor: ApprovalActor::CanvasUser,
            document_id: &doc.meta.id,
            expected_revision: 2,
            topology_fingerprint: &del_node_ok.summary.topology_fingerprint,
            now_epoch_secs: 2_030,
            ttl_secs: 600,
            nonce: "nonce_valid_ctr".to_string(),
        },
        &real_guard,
    )?;
    let del_ctr_ok = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 2,
        patch: &del_container_patch,
        catalog: &registry,
        actor: &ApprovalActor::CanvasUser,
        approval_token: Some(&valid_ctr_tok),
        verifier: &real_guard,
        now_epoch_secs: 2_032,
    })?;
    assert_eq!(del_ctr_ok.document.document_revision, 3);
    assert!(!del_ctr_ok.document.pages[0]
        .topology
        .containers
        .iter()
        .any(|c| c.id == "vpc_1"));

    Ok(())
}

#[test]
fn delete_document_approved_enforces_cas_policy_hmac_replay_and_cross_doc_rejection() -> TestResult
{
    let repo = InMemoryWorkspaceRepo::new();
    let policy = RecordingPolicy::new();
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let real_guard = ApprovalTokenGuard::from_key_bytes([0x77u8; 32]);
    let attacker_guard = ApprovalTokenGuard::from_key_bytes([0x88u8; 32]);

    let catalog = CatalogRegistry::from_embedded()?;
    let mut doc_a = sample_aws_doc()?;
    doc_a.meta.id = "doc_del_a".to_string();
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc_a,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "init a",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 3_000,
    })?;

    let mut doc_b = sample_aws_doc()?;
    doc_b.meta.id = "doc_del_b".to_string();
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc_b,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "init b",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 3_000,
    })?;

    // Missing token MUST be rejected.
    let missing = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 0,
        document_id: "doc_del_a",
        actor: &ApprovalActor::WebUser,
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 3_010,
    });
    assert_eq!(
        missing.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // Challenge for doc_del_a at rev 0.
    let challenge_a =
        ws.request_delete_document_approval(RequestDeleteDocumentApprovalRequest {
            document_id: "doc_del_a",
            expected_revision: 0,
            actor: ApprovalActor::WebUser,
            nonce: "nonce_del_a".to_string(),
            verifier: &real_guard,
            now_epoch_secs: 3_020,
        })?;

    // Cross-document token usage (doc_a token applied to doc_b) MUST be rejected.
    let cross_doc = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 0,
        document_id: "doc_del_b",
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&challenge_a.approval_token),
        verifier: &real_guard,
        now_epoch_secs: 3_025,
    });
    assert_eq!(
        cross_doc.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // Forged token signed by attacker key MUST be rejected.
    let forged_challenge =
        ws.request_delete_document_approval(RequestDeleteDocumentApprovalRequest {
            document_id: "doc_del_a",
            expected_revision: 0,
            actor: ApprovalActor::WebUser,
            nonce: "nonce_forged_del".to_string(),
            verifier: &attacker_guard,
            now_epoch_secs: 3_026,
        })?;
    let forged = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 0,
        document_id: "doc_del_a",
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&forged_challenge.approval_token),
        verifier: &real_guard,
        now_epoch_secs: 3_027,
    });
    assert_eq!(
        forged.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );

    // Stale revision returns EditGateConflict without consuming token.
    let stale = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 99,
        document_id: "doc_del_a",
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&challenge_a.approval_token),
        verifier: &real_guard,
        now_epoch_secs: 3_028,
    });
    assert_eq!(
        stale.err().map(|e| e.error_code()),
        Some("APP_EDIT_GATE_CONFLICT")
    );

    // Valid token succeeds once and records audit + ProposedAction::DeleteDocument.
    let deleted = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 0,
        document_id: "doc_del_a",
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&challenge_a.approval_token),
        verifier: &real_guard,
        now_epoch_secs: 3_030,
    })?;
    assert_eq!(deleted.id, "doc_del_a");
    assert_eq!(deleted.document_revision, 0);
    assert!(ws.open_document("doc_del_a")?.is_none());
    assert!(policy.actions().iter().any(|a| matches!(
        a,
        ProposedAction::DeleteDocument { document_id } if document_id == "doc_del_a"
    )));
    assert!(repo
        .audit_events()
        .iter()
        .any(|e| e.action == "delete_document"
            && e.status == "succeeded"
            && e.document_id.as_deref() == Some("doc_del_a")));

    // Re-saving doc_del_a and replaying the exact same token MUST be rejected!
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc_a,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "recreate",
        approval_token: None,
        verifier: &real_guard,
        now_epoch_secs: 3_040,
    })?;
    let replay = ws.delete_document_approved(DeleteDocumentApprovedRequest {
        expected_revision: 0,
        document_id: "doc_del_a",
        actor: &ApprovalActor::WebUser,
        approval_token: Some(&challenge_a.approval_token),
        verifier: &real_guard,
        now_epoch_secs: 3_045,
    });
    assert_eq!(
        replay.err().map(|e| e.error_code()),
        Some("APP_APPROVAL_REJECTED")
    );
    Ok(())
}
