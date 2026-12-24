//! Application-layer tests for `DQA-2` Hygiene Normalizer (`p2a-application`):
//! - Surfaces `NormalizationReport` on `AiProposalPreview` & `McpProposalPreviewBundle` before approval
//! - Exact normalized candidate drives validation, diff, layout, HMAC approval, and commit (zero re-normalization at commit)
//! - Manual UI/CLI patches (`apply_topology_command`), MCP `create_typed_mcp_proposal`,
//!   IaC import (`import_iac_preview_with_layout`), and Cloud Discovery NEVER run hygiene.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{HygieneRule, LongSpecMode, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    map_discovered_graph_to_document, AiArchitectureService, AiLongSpecRunConfig,
    AiLongSpecRunCoordinator, ApplyTopologyCommandRequest, ApprovalTokenService,
    AuditSequenceCounter, CanvasEditService, CatalogService, CommitHumanApprovedProposalRequest,
    CommitProposalRequest, CreateTypedMcpProposalRequest, DefaultApprovalPolicy,
    DocumentLifecycleService, GenerateTopologyRequest, IacService, IssueActionTokenRequest,
    PatchTopologyRequest, ProposalDispatchService, ProposalPreviewService, ProposalServiceConfig,
    ProposalSubtype, SaveDocumentRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, ApprovalActor, AuditEventRecord, AuditLogPort,
    BoxFuture, CancellationCheck, CloudTargetKind, DiscoveredGraph, DiscoveredRelation,
    DiscoveredResource, DocumentReadPort, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort, EntropySourcePort,
    HistoryCursorPort, NetworkState, NeverCancelled, PortError, PortErrorCategory,
    ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort, ProposalRecord,
    RunStateCasUpdate, RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary, TokenUsage,
    VersionSnapshotPort,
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
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitecturePage, CatalogRef, Container, ContainerKind, DocumentMeta, Edge, EdgeDirection,
    FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::patch::{PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, AiSelection,
    ArchitectureDocument, CatalogEntryKind, AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn poll_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Poll::Pending"),
    }
}

struct InMemoryStore {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    runs: Mutex<BTreeMap<String, RuntimeRunRecord>>,
    proposals: Mutex<BTreeMap<String, ProposalRecord>>,
}

impl InMemoryStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            runs: Mutex::new(BTreeMap::new()),
            proposals: Mutex::new(BTreeMap::new()),
        })
    }

    fn save_document_inner(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let mut g = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
        match (expected_revision, g.get(&doc.meta.id)) {
            (None, Some(_)) => return Err(PortError::conflict("already exists")),
            (Some(exp), Some(cur)) if cur.document_revision != exp => {
                return Err(PortError::conflict("revision mismatch"));
            }
            (Some(_), None) => return Err(PortError::not_found("missing doc")),
            _ => {}
        }
        let topo_fp = fingerprint_topology(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        let full_fp = fingerprint_full(doc).map_err(|e| PortError::conflict(e.to_string()))?;
        g.insert(doc.meta.id.clone(), doc.clone());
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

impl DocumentReadPort for InMemoryStore {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(id)
            .cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for InMemoryStore {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        if let Some(cas) = run_cas {
            let mut pg = self
                .proposals
                .lock()
                .map_err(|_| PortError::conflict("lock"))?;
            let rec = pg
                .get_mut(cas.run_id)
                .ok_or_else(|| PortError::not_found("proposal not found"))?;
            if rec.status != cas.expected_status
                || rec.state_revision != cas.expected_state_revision
            {
                return Err(PortError::conflict("proposal CAS conflict"));
            }
            rec.status = cas.new_status.to_string();
            rec.state_revision = rec.state_revision.saturating_add(1);
            rec.updated_at_epoch_secs = Some(cas.now_epoch_secs);
            rec.document_id = Some(doc.meta.id.clone());
            rec.is_pre_document_draft = false;
        }
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .unwrap_or(0);
        let summary = self.save_document_inner(expected_rev, doc, ts)?;
        if let Some(ver) = version_snapshot {
            let mut vg = self
                .versions
                .lock()
                .map_err(|_| PortError::conflict("lock"))?;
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
                    topology_fingerprint: summary.topology_fingerprint.clone(),
                    full_fingerprint: summary.full_fingerprint.clone(),
                    created_at_epoch_secs: ver.created_at_epoch_secs,
                },
                document: doc.clone(),
            });
        }
        if let Some(ev) = audit_event {
            self.record_event(ev)?;
        }
        Ok(summary)
    }

    fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
        let mut g = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
        let Some(existing) = g.get(id) else {
            return Err(PortError::not_found("missing doc"));
        };
        if existing.document_revision != expected_revision {
            return Err(PortError::conflict("revision mismatch"));
        }
        g.remove(id);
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
        if let Some(cas) = run_cas {
            let mut pg = self
                .proposals
                .lock()
                .map_err(|_| PortError::conflict("lock"))?;
            let rec = pg
                .get_mut(cas.run_id)
                .ok_or_else(|| PortError::not_found("proposal not found"))?;
            if rec.status != cas.expected_status
                || rec.state_revision != cas.expected_state_revision
            {
                return Err(PortError::conflict("proposal CAS conflict"));
            }
            rec.status = cas.new_status.to_string();
            rec.state_revision = rec.state_revision.saturating_add(1);
            rec.updated_at_epoch_secs = Some(cas.now_epoch_secs);
        }
        self.delete_document(expected_revision, id)?;
        self.record_event(audit_event)
    }
}

impl HistoryCursorPort for InMemoryStore {
    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<p2a_ports::DocumentHistoryCursor>, PortError> {
        let list = self.list_versions(document_id)?;
        Ok(list.last().map(|v| p2a_ports::DocumentHistoryCursor {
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

impl VersionSnapshotPort for InMemoryStore {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let mut vg = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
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
        let vg = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(vg
            .iter()
            .filter(|v| v.meta.document_id == document_id)
            .map(|v| v.meta.clone())
            .collect())
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        let vg = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        Ok(vg
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for InMemoryStore {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        self.audits
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .push(event.clone());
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

impl RuntimeRunStore for InMemoryStore {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        self.runs
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .insert(run.run_id.clone(), run.clone());
        Ok(())
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        Ok(self
            .runs
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(run_id)
            .cloned())
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        let rg = self.runs.lock().map_err(|_| PortError::conflict("lock"))?;
        Ok(rg
            .values()
            .filter(|r| r.document_id == document_id && kind.is_none_or(|k| r.kind == k))
            .take(limit)
            .cloned()
            .collect())
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        let mut rg = self.runs.lock().map_err(|_| PortError::conflict("lock"))?;
        let before = rg.len();
        rg.retain(|_, r| !r.expires_at_epoch_secs.is_some_and(|e| now_epoch_secs >= e));
        Ok(before.saturating_sub(rg.len()))
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        let capped = limit.clamp(1, 2000);
        let rg = self.runs.lock().map_err(|_| PortError::conflict("lock"))?;
        let mut out: Vec<RuntimeRunSyncSummary> = rg
            .values()
            .filter(|r| r.kind == kind)
            .map(|r| RuntimeRunSyncSummary {
                run_id: r.run_id.clone(),
                document_id: r.document_id.clone(),
                kind: r.kind.clone(),
                status: r.status.clone(),
                created_at_epoch_secs: r.created_at_epoch_secs,
                expires_at_epoch_secs: r.expires_at_epoch_secs,
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at_epoch_secs));
        out.truncate(capped);
        Ok(out)
    }
}

impl ProposalLifecyclePort for InMemoryStore {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        self.proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .insert(record.run_id.clone(), record.clone());
        Ok(())
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        Ok(self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(run_id)
            .cloned())
    }

    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        let mut pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        let rec = pg
            .get_mut(update.run_id)
            .ok_or_else(|| PortError::not_found("missing proposal"))?;
        if rec.status != update.expected_status
            || rec.state_revision != update.expected_state_revision
        {
            return Err(PortError::conflict("cas conflict"));
        }
        rec.status = update.new_status.to_string();
        rec.state_revision += 1;
        rec.updated_at_epoch_secs = Some(update.now_epoch_secs);
        if let Some(art) = update.updated_artifact {
            rec.artifact = art.clone();
        }
        Ok(rec.clone())
    }

    fn get_terminal_receipt(
        &self,
        _run_id: &str,
    ) -> Result<Option<p2a_ports::ProposalTerminalReceipt>, PortError> {
        Ok(None)
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        _retention_secs: u64,
    ) -> Result<usize, PortError> {
        self.purge_expired_runs(now_epoch_secs)
    }
}

impl ProposalQueryPort for InMemoryStore {
    fn query_proposals_paged(
        &self,
        _filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        Ok((Vec::new(), None))
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        _cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<p2a_ports::ProposalSyncSummary>, Option<String>), PortError> {
        let pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        let items = pg
            .values()
            .filter(|r| kinds.is_empty() || kinds.iter().any(|k| *k == r.kind))
            .take(limit)
            .map(|r| p2a_ports::ProposalSyncSummary {
                run_id: r.run_id.clone(),
                target_document_id: r.target_document_id.clone(),
                is_pre_document_draft: r.is_pre_document_draft,
                kind: r.kind.clone(),
                status: r.status.clone(),
                state_revision: r.state_revision,
                created_at_epoch_secs: r.created_at_epoch_secs,
                expires_at_epoch_secs: r.expires_at_epoch_secs,
            })
            .collect();
        Ok((items, None))
    }
}

struct StubAiProvider {
    replies: Mutex<VecDeque<String>>,
}

impl StubAiProvider {
    fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
        }
    }
}

impl AiProviderPort for StubAiProvider {
    fn provider_id(&self) -> &str {
        "stub-app"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "stub-app".to_string(),
            model_id: "stub-model".to_string(),
            supports_structured_json: true,
            supports_streaming: false,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let content = self
                .replies
                .lock()
                .map_err(|_| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "poisoned",
                        false,
                    )
                })?
                .pop_front()
                .ok_or_else(|| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "empty",
                        false,
                    )
                })?;
            Ok(AiCompletionResponse {
                provider_id: "stub-app".to_string(),
                model_id: request.model.unwrap_or_else(|| "stub-model".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(20),
                    output_tokens: Some(40),
                    total_tokens: Some(60),
                },
            })
        })
    }
}

fn starter_doc(doc_id: &str, page_id: &str) -> ArchitectureDocument {
    canonicalize_document(&ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: doc_id.to_string(),
            title: "Starter".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: page_id.to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    })
}

#[test]
fn ai_preview_surfaces_normalization_report_and_commits_exact_normalized_digest() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&reg, &policy);
    let verifier = ApprovalTokenGuard::from_key_bytes([0x11u8; 32]);

    let starter = starter_doc("doc_app_hygiene", "page_main");
    let base_fp = fingerprint_topology(&starter)?;
    let long_edge_label =
        "1. Invoke Amazon Bedrock Converse API to generate incident remediation recommendation";

    let patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Generate serverless remediation in us-east-1",
        "source": { "actor": "ai", "request_id": "req-app-1" },
        "operations": [
            { "op": "add_node", "node": { "id": "fn_orch", "kind": "service", "label": "AWS Lambda", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "bedrock", "kind": "service", "label": "Amazon Bedrock", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:artificial-intelligence:amazon-sagemaker", "kind": "service", "slug": "amazon-sagemaker" } } },
            { "op": "add_edge", "edge": { "id": "e1", "from": "fn_orch", "to": "bedrock", "label": long_edge_label, "direction": "one_way" } }
        ]
    })
    .to_string();

    let provider = StubAiProvider::new(vec![patch_json]);
    let preview = poll_ready(svc.generate_topology(
        &provider,
        &GenerateTopologyRequest {
            document_id: "doc_app_hygiene".to_string(),
            document_title: "Starter".to_string(),
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            user_prompt: "Serverless remediation in us-east-1".to_string(),
            request_id: "req-app-1".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 900,
            ..Default::default()
        },
        &NeverCancelled,
    ))??;

    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    let report = preview
        .normalization_report
        .as_ref()
        .ok_or("expected normalization_report on AiProposalPreview")?;
    assert!(report
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::BoundaryCreation));
    assert!(report
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::SafeAdopt));
    assert!(report
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::ShortEdgeLabel));

    let preview_doc = preview
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    // Preview layout & diff already reflect the normalized candidate.
    assert!(preview.layout_preview.is_some());
    let edge = preview_doc.pages[0]
        .topology
        .edges
        .iter()
        .find(|e| e.id == "e1")
        .ok_or("missing e1")?;
    assert!(edge
        .label
        .as_deref()
        .is_some_and(|l| l.chars().count() <= 42));
    assert_eq!(edge.description.as_deref(), Some(long_edge_label));

    // Sign HMAC approval token & commit -> zero re-normalization at commit; digest parity holds!
    let token = AiArchitectureService::issue_signed_approval_token(
        &preview,
        ApprovalActor::WebUser,
        &verifier,
    )?;
    let committed = svc.commit_proposal(
        &starter,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: starter.document_revision,
            expected_topology_fingerprint: fingerprint_topology(&starter)?,
            actor: ApprovalActor::WebUser,
            approval_token: Some(token),
            now_epoch_secs: 1_700_000_010,
        },
        &verifier,
    )?;

    let mut expected_committed = preview_doc.clone();
    expected_committed.document_revision = 1;
    let expected_fp = fingerprint_topology(&canonicalize_document(&expected_committed))?;
    assert_eq!(committed.audit_event.topology_fingerprint, expected_fp);
    assert_eq!(fingerprint_topology(&committed.document)?, expected_fp);

    // PatchEdit on non-empty doc: adopts into existing region, never auto-creates boundaries, surfaces report.
    let edit_base = committed.document;
    let edit_fp = fingerprint_topology(&edit_base)?;
    let edit_patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": edit_fp,
        "summary": "Add S3 bucket",
        "source": { "actor": "ai", "request_id": "req-app-edit-1" },
        "operations": [
            { "op": "add_node", "node": { "id": "s3_audit", "kind": "service", "label": "Amazon S3", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:storage:amazon-simple-storage-service", "kind": "service", "slug": "amazon-simple-storage-service" } } }
        ]
    })
    .to_string();
    let edit_provider = StubAiProvider::new(vec![edit_patch_json]);
    let edit_preview = poll_ready(svc.patch_topology(
        &edit_provider,
        &edit_base,
        &PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Add S3 audit bucket".to_string(),
            selection: AiSelection::default(),
            request_id: "req-app-edit-1".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_020,
            ttl_secs: 900,
            heal_config: SemanticHealConfig::default(),
            layout_options: Default::default(),
            history_context: Vec::new(),
        },
        &NeverCancelled,
    ))??;
    assert_eq!(edit_preview.status, SemanticHealStatus::ReadyForApproval);
    let edit_rep = edit_preview
        .normalization_report
        .as_ref()
        .ok_or("expected normalization_report on PatchTopology preview")?;
    assert!(!edit_rep
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::BoundaryCreation));
    assert!(edit_rep
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::SafeAdopt && c.entity_id == "s3_audit"));
    Ok(())
}

#[test]
fn long_spec_preview_surfaces_normalization_report_and_mcp_bundle() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let store = InMemoryStore::new();
    let policy: Arc<dyn p2a_ports::PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let verifier: Arc<dyn p2a_ports::ApprovalTokenVerifierPort> =
        Arc::new(ApprovalTokenGuard::from_key_bytes([0x22u8; 32]));
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
    let catalog_svc = Arc::new(CatalogService::with_registry(Arc::new(reg.clone())));
    let audit_seq = Arc::new(AuditSequenceCounter::new());
    let long_spec = AiLongSpecRunCoordinator::from_config(AiLongSpecRunConfig {
        proposal_lifecycle: store.as_ref(),
        doc_reads: store.as_ref(),
        doc_writes: store.as_ref(),
        history_cursor: store.as_ref(),
        versions: store.as_ref(),
        audit: store.as_ref(),
        policy: policy.as_ref(),
        verifier: verifier.as_ref(),
        catalog: &catalog_svc,
        entropy: entropy.as_ref(),
        audit_seq: &audit_seq,
        workspace_lease: None,
    });
    let previews = ProposalPreviewService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::clone(&catalog_svc),
    );
    let ai_svc = AiArchitectureService::new(&reg, policy.as_ref());

    let bp_json = serde_json::json!({
        "project_summary": "Multi-page hygiene",
        "pages": [{
            "page_id": "page_main",
            "page_name": "Main",
            "tier_focus": "Serverless",
            "section_indices": [0],
            "estimated_services": ["aws-lambda"],
            "shared_boundary_refs": []
        }],
        "requirements": [{
            "id": "REQ-01",
            "title": "Lambda",
            "priority": "hard",
            "section_hint": 0,
            "expected_services": ["aws-lambda"],
            "target_page_id": "page_main"
        }]
    })
    .to_string();
    let mut scratch = starter_doc("doc_ls_app", "page_main");
    scratch.meta.title = "LS".to_string();
    scratch.meta.description = None;
    scratch.meta.tags = Vec::new();
    scratch.pages[0].profiles = Vec::new();
    let scratch_fp = fingerprint_topology(&scratch)?;
    let page_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": scratch_fp,
        "summary": "Add Lambda",
        "source": { "actor": "ai", "request_id": "ls-app" },
        "operations": [
            { "op": "add_node", "node": { "id": "fn_ls", "kind": "service", "label": "Lambda", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    let provider = StubAiProvider::new(vec![bp_json, page_patch]);
    let preview = poll_ready(ai_svc.generate_topology(
        &provider,
        &GenerateTopologyRequest {
            document_id: "doc_ls_app".to_string(),
            document_title: "LS".to_string(),
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            user_prompt: "# 1. Compute\nDeploy AWS Lambda in ap-southeast-1.".to_string(),
            request_id: "ls-app".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 900,
            spec_mode: LongSpecMode::MultiPage,
            heal_config: SemanticHealConfig {
                spec_mode: LongSpecMode::MultiPage,
                ..Default::default()
            },
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert!(preview.normalization_report.is_some());

    long_spec.save_long_spec_preview(&preview)?;
    let bundle = previews.preview_mcp_proposal_workspace(
        Some("doc_ls_app"),
        &preview.provenance.proposal_id,
        1_700_000_010,
    )?;
    assert!(bundle.normalization_report.is_some());
    Ok(())
}

#[test]
fn manual_ui_mcp_iac_and_discovery_never_run_ai_hygiene() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let store = InMemoryStore::new();
    let policy: Arc<dyn p2a_ports::PolicyPort> = Arc::new(DefaultApprovalPolicy);
    let verifier_guard = Arc::new(ApprovalTokenGuard::from_key_bytes([0x33u8; 32]));
    let verifier: Arc<dyn p2a_ports::ApprovalTokenVerifierPort> = verifier_guard.clone();
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
    let catalog_svc = Arc::new(CatalogService::with_registry(Arc::new(reg.clone())));
    let audit_seq = Arc::new(AuditSequenceCounter::new());
    let dispatch = ProposalDispatchService::from_config(ProposalServiceConfig {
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
        catalog: catalog_svc,
        entropy: Arc::clone(&entropy),
        audit_seq,
        drift_intents: None,
        workspace_lease: None,
    });

    let mut base = starter_doc("doc_manual", "page_main");
    base.pages[0].topology.containers.push(Container {
        id: "reg_1".to_string(),
        kind: ContainerKind::Region,
        label: "AWS Region".to_string(),
        subtitle: Some("us-east-1".to_string()),
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    base = canonicalize_document(&base);

    let ws = DocumentLifecycleService::new(
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        policy.as_ref(),
        entropy.as_ref(),
    );
    let canvas = CanvasEditService::new(ws.clone());
    let guard = ApprovalTokenGuard::from_key_bytes([0x44u8; 32]);
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &base,
        catalog: &reg,
        actor: &ApprovalActor::WebUser,
        summary: "seed",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 100,
    })?;
    let fp = fingerprint_topology(&base)?;

    // 1. Manual UI patch: root Regional Lambda + >42-char edge label MUST remain completely untouched!
    let long_manual_label =
        "Manual edge label exceeding forty two unicode scalars must remain completely untouched";
    let manual_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp.clone(),
        base_full_fingerprint: None,
        summary: "Manual add".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "ui-1".to_string(),
        },
        operations: vec![
            TopologyOperation::AddNode {
                node: Node {
                    id: "fn_manual".to_string(),
                    kind: NodeKind::Service,
                    label: "Lambda".to_string(),
                    subtitle: None,
                    parent: None,
                    catalog_ref: Some(CatalogRef {
                        catalog_id: AWS_CATALOG_ID.to_string(),
                        entry_id: "service:compute:aws-lambda".to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some("compute".to_string()),
                        slug: "aws-lambda".to_string(),
                        asset: None,
                        service_entry_id: None,
                        aliases: Vec::new(),
                        catalog_content_hash: None,
                    }),
                    icon_ref: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    pricing: None,
                    simulation: None,
                    aws_ref: None,
                    custom_data: BTreeMap::new(),
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_manual".to_string(),
                    from: "fn_manual".to_string(),
                    to: "reg_1".to_string(),
                    label: Some(long_manual_label.to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
        ],
    };
    let manual_res = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "doc_manual",
        expected_revision: 0,
        patch: &manual_patch,
        catalog: &reg,
        actor: &ApprovalActor::WebUser,
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: 110,
    })?;
    let fn_manual = manual_res.document.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "fn_manual")
        .ok_or("missing fn_manual")?;
    assert_eq!(fn_manual.parent, None);
    let e_manual = manual_res.document.pages[0]
        .topology
        .edges
        .iter()
        .find(|e| e.id == "e_manual")
        .ok_or("missing e_manual")?;
    assert_eq!(e_manual.label.as_deref(), Some(long_manual_label));
    assert_eq!(e_manual.description, None);

    // 2. MCP create_typed_mcp_proposal + commit_human_approved_proposal never runs AI hygiene.
    let mut mcp_candidate = manual_res.document.clone();
    mcp_candidate.pages[0].topology.nodes.push(Node {
        id: "s3_mcp".to_string(),
        kind: NodeKind::Service,
        label: "S3".to_string(),
        subtitle: None,
        parent: None,
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: "service:storage:amazon-simple-storage-service".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("storage".to_string()),
            slug: "amazon-simple-storage-service".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    });
    let live_fp = fingerprint_topology(&manual_res.document)?;
    let mut tok = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: "prop_mcp_1",
            action: p2a_ports::ApprovalAction::CommitAiProposal,
            actor: ApprovalActor::McpAgent {
                client: "cursor".to_string(),
            },
            document_id: "doc_manual",
            expected_revision: manual_res.document.document_revision,
            topology_fingerprint: &live_fp,
            now_epoch_secs: 120,
            ttl_secs: 900,
            nonce: "nonce-1".to_string(),
        },
        verifier.as_ref(),
    )?;
    let _ = &mut tok;
    let rec = dispatch.create_typed_mcp_proposal(CreateTypedMcpProposalRequest {
        proposal_id: "prop_mcp_1".to_string(),
        document_id: "doc_manual".to_string(),
        subtype: ProposalSubtype::TopologyPatch,
        is_pre_document_draft: false,
        base_document_revision: manual_res.document.document_revision,
        base_topology_fingerprint: live_fp.clone(),
        engine_version: "mcp-1".to_string(),
        proposer_actor: ApprovalActor::McpAgent {
            client: "cursor".to_string(),
        },
        proposed_document: mcp_candidate,
        diff: serde_json::json!({ "summary": "MCP patch" }),
        approval_binding: Some(tok),
        created_at_epoch_secs: 120,
        ttl_secs: 900,
    })?;
    let mut pg = store.proposals.lock().map_err(|_| "lock")?;
    if let Some(p) = pg.get_mut(&rec.run_id) {
        p.status = "approved_by_human".to_string();
    }
    drop(pg);
    let mcp_committed =
        dispatch.commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            proposal_id: "prop_mcp_1".to_string(),
            document_id: "doc_manual".to_string(),
            expected_document_revision: manual_res.document.document_revision,
            actor: ApprovalActor::McpAgent {
                client: "cursor".to_string(),
            },
            approval_token_id: None,
            now_epoch_secs: 125,
        })?;
    assert_eq!(
        mcp_committed.document.pages[0]
            .topology
            .nodes
            .iter()
            .find(|n| n.id == "s3_mcp")
            .and_then(|n| n.parent.as_deref()),
        None
    );

    // 3. IaC import & Cloud discovery never run AI hygiene.
    let iac = IacService::new(Arc::new(CatalogService::from_embedded()?), None);
    let iac_bundle = iac.import_iac_preview_with_layout(
        "terraform",
        "main.tf",
        r#"resource "aws_s3_bucket" "logs" { bucket = "my-logs" }"#,
        &NeverCancelled,
    )?;
    assert!(!iac_bundle.preview.document.pages[0]
        .topology
        .nodes
        .is_empty());

    let long_disc_label =
        "Discovered cloud relation label exceeding forty two scalars must remain unshortened";
    let (disc_doc, _) = map_discovered_graph_to_document(
        &DiscoveredGraph {
            scan_id: "scan-1".to_string(),
            target_kind: CloudTargetKind::AwsLive,
            region: "us-east-1".to_string(),
            account_alias: None,
            scanned_at_epoch_secs: 125,
            resources: vec![
                DiscoveredResource {
                    resource_id: "b1".to_string(),
                    arn: None,
                    resource_kind: "s3".to_string(),
                    catalog_entry_id: Some(
                        "service:storage:amazon-simple-storage-service".to_string(),
                    ),
                    name: "B1".to_string(),
                    region: "us-east-1".to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                },
                DiscoveredResource {
                    resource_id: "b2".to_string(),
                    arn: None,
                    resource_kind: "s3".to_string(),
                    catalog_entry_id: Some(
                        "service:storage:amazon-simple-storage-service".to_string(),
                    ),
                    name: "B2".to_string(),
                    region: "us-east-1".to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                },
            ],
            relations: vec![DiscoveredRelation {
                from_resource_id: "b1".to_string(),
                to_resource_id: "b2".to_string(),
                label: Some(long_disc_label.to_string()),
                protocol: Some("HTTPS".to_string()),
            }],
            partial_failures: Vec::new(),
            truncated_at_limit: false,
        },
        &reg,
        "disc-1",
    );
    assert!(!iac_bundle.preview.document.pages[0]
        .topology
        .containers
        .iter()
        .any(|c| c.id == "aws_region"));
    let disc_edge = disc_doc.pages[0]
        .topology
        .edges
        .first()
        .ok_or("missing discovered edge")?;
    assert_eq!(disc_edge.label.as_deref(), Some(long_disc_label));
    assert_eq!(disc_edge.description, None);
    Ok(())
}
