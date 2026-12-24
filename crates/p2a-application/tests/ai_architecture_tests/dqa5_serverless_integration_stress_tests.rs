//! DQA-5 Integration & Long-Spec Stress Regression Suite (`p2a-application`).
//!
//! Covers `documents/plans/update/web_local.md` §3.5.1–§3.5.3:
//! 1. Full `preview -> HMAC approval -> CAS commit -> reload -> export (SVG/PNG/Draw.io/Mermaid) -> version restore`
//!    round-trip on `fixtures/schema/serverless_incident_remediation.p2a.yaml`, including `Edge.description`
//!    fidelity, XML/SVG escaping, Draw.io `<object p2a_description>` round-trip, MCP proposal inspection
//!    parity, and non-execution/non-reading of fixture paths in descriptions.
//! 2. Long-spec stress matrix up to admission limits (`1 MiB` / `200,000` chars, `32 KiB` section limit,
//!    `512` sections limit, `4` AI pages x `45` nodes/page), verifying bounded provider calls, context
//!    byte caps, peak retained report bounds, token budget exhaustion, and mid-run cancellation.

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{MAX_HYGIENE_APPLIED, MAX_HYGIENE_DIAGNOSTICS};
use p2a_ai::long_spec::MAX_ESTIMATED_NODES_PER_PAGE;
use p2a_ai::{
    analyze_spec, AiError, LongSpecMode, SemanticHealConfig, SemanticHealStatus,
    MAX_BLUEPRINT_PAGES, MAX_BLUEPRINT_REQUIREMENTS, MAX_INPUT_BYTES, MAX_INPUT_CHARS,
    MAX_SECTIONS, MAX_SECTION_BYTES,
};
use p2a_application::{
    AiArchitectureService, AiLongSpecRunConfig, AiLongSpecRunCoordinator, ApplicationError,
    ApplyTopologyCommandRequest, ApprovalTokenService, ArchitectureGovernanceService,
    AuditSequenceCounter, CanvasEditService, CatalogService, CommitProposalRequest,
    DefaultApprovalPolicy, DocumentLifecycleService, ExportArchitectureRequest, ExportFormat,
    GenerateTopologyRequest, IacService, IacTargetFormat, IssueActionTokenRequest,
    ProposalPreviewService, PureAppServices, RestoreVersionRequest, SimulationService,
    VersionHistoryService,
};
use p2a_catalog::CatalogRegistry;
use p2a_drift::SourceOfTruthPolicy;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
use p2a_export::{DrawioImportOptions, EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED};
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, ApprovalAction, ApprovalActor, AtomicCancelFlag, AuditEventRecord,
    AuditLogPort, BoxFuture, CancellationCheck, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort,
    HistoryCursorPort, NetworkState, NeverCancelled, PortError, ProposalLifecyclePort,
    ProposalQueryFilter, ProposalQueryPort, ProposalRecord, RunCasSpec, RunStateCasUpdate,
    RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary, TokenUsage, VersionSnapshotPort,
};
use p2a_schema::layout::{EdgeLayoutOverride, NodeLayoutOverride, Point2D};
use p2a_schema::patch::{EdgeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{
    fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, AWS_CATALOG_ID,
};
use p2a_security_core::ApprovalTokenGuard;
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;
use serde_json::{json, Value};

const SERVERLESS_SPEC_MD: &str =
    include_str!("../../../../fixtures/long_spec/serverless_incident_remediation.md");
const SERVERLESS_CANONICAL_YAML: &str =
    include_str!("../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

type TestResult = Result<(), Box<dyn Error>>;

fn poll_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Poll::Pending on synchronous stub"),
    }
}

struct InMemoryWorkspace {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    runs: Mutex<BTreeMap<String, RuntimeRunRecord>>,
    proposals: Mutex<BTreeMap<String, ProposalRecord>>,
}

impl InMemoryWorkspace {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            runs: Mutex::new(BTreeMap::new()),
            proposals: Mutex::new(BTreeMap::new()),
        })
    }

    fn save_doc_inner(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        updated_at_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let mut g = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        match (expected_revision, g.get(&doc.meta.id)) {
            (None, Some(_)) => return Err(PortError::conflict("document already exists")),
            (Some(exp), Some(cur)) if cur.document_revision != exp => {
                return Err(PortError::conflict("revision mismatch"));
            }
            (Some(_), None) => return Err(PortError::not_found("document not found")),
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

impl DocumentReadPort for InMemoryWorkspace {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
            .get(id)
            .cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for InMemoryWorkspace {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        if let Some(cas) = run_cas {
            let mut pg = self
                .proposals
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?;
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
        let summary = self.save_doc_inner(expected_rev, doc, ts)?;
        if let Some(ver) = version_snapshot {
            let mut vg = self
                .versions
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?;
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
        let mut g = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let Some(existing) = g.get(id) else {
            return Err(PortError::not_found("document not found"));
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
        run_cas: Option<RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        if let Some(cas) = run_cas {
            let mut pg = self
                .proposals
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?;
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

impl HistoryCursorPort for InMemoryWorkspace {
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
        let sum = self.save_doc_inner(Some(expected_rev), doc, now_epoch_secs)?;
        self.record_event(audit_event)?;
        Ok(sum)
    }
}

impl VersionSnapshotPort for InMemoryWorkspace {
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
            .map_err(|_| PortError::conflict("lock poisoned"))?;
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
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(vg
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
        let vg = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(vg
            .iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
    }
}

impl AuditLogPort for InMemoryWorkspace {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        self.audits
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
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

impl RuntimeRunStore for InMemoryWorkspace {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        self.runs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
            .insert(run.run_id.clone(), run.clone());
        Ok(())
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        Ok(self
            .runs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
            .get(run_id)
            .cloned())
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        let rg = self
            .runs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(rg
            .values()
            .filter(|r| r.document_id == document_id && kind.is_none_or(|k| r.kind == k))
            .take(limit)
            .cloned()
            .collect())
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        let mut rg = self
            .runs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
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
        let rg = self
            .runs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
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

impl ProposalLifecyclePort for InMemoryWorkspace {
    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        self.proposals
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
            .insert(record.run_id.clone(), record.clone());
        Ok(())
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        Ok(self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?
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
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let rec = pg
            .get_mut(update.run_id)
            .ok_or_else(|| PortError::not_found("missing proposal"))?;
        if rec.status != update.expected_status
            || rec.state_revision != update.expected_state_revision
        {
            return Err(PortError::conflict("proposal CAS conflict"));
        }
        rec.status = update.new_status.to_string();
        rec.state_revision = rec.state_revision.saturating_add(1);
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

impl ProposalQueryPort for InMemoryWorkspace {
    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        let pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let items: Vec<ProposalRecord> = pg
            .values()
            .filter(|r| {
                filter
                    .document_id
                    .as_deref()
                    .is_none_or(|d| r.target_document_id == d)
            })
            .filter(|r| {
                filter
                    .kinds
                    .as_ref()
                    .is_none_or(|ks| ks.iter().any(|k| k == &r.kind))
            })
            .take(filter.limit)
            .cloned()
            .collect();
        Ok((items, None))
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
            .map_err(|_| PortError::conflict("lock poisoned"))?;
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

enum StressStep {
    Blueprint(String),
    PageOps { page_id: String, ops: Value },
}

struct RecordedPromptStats {
    user_prompt_bytes: usize,
    system_prompt_bytes: usize,
    max_output_tokens: u32,
}

struct StressProvider {
    steps: Mutex<VecDeque<StressStep>>,
    recorded: Mutex<Vec<RecordedPromptStats>>,
    max_context_bytes: usize,
    max_output_tokens: u32,
    on_call: Option<Box<dyn Fn(usize) + Send + Sync>>,
}

impl StressProvider {
    fn new(
        steps: Vec<StressStep>,
        max_context_bytes: usize,
        max_output_tokens: u32,
        on_call: Option<Box<dyn Fn(usize) + Send + Sync>>,
    ) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            recorded: Mutex::new(Vec::new()),
            max_context_bytes,
            max_output_tokens,
            on_call,
        }
    }

    fn stats(&self) -> Vec<RecordedPromptStats> {
        self.recorded
            .lock()
            .map(|g| {
                g.iter()
                    .map(|r| RecordedPromptStats {
                        user_prompt_bytes: r.user_prompt_bytes,
                        system_prompt_bytes: r.system_prompt_bytes,
                        max_output_tokens: r.max_output_tokens,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl AiProviderPort for StressProvider {
    fn provider_id(&self) -> &str {
        "dqa5-stress-stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "dqa5-stress-stub".to_string(),
            model_id: "stress-model-1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: self.max_context_bytes,
            max_output_tokens: self.max_output_tokens,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if hooks.require_streaming {
                return Err(PortError::not_supported("streaming unsupported"));
            }
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let call_idx = {
                let mut g = self
                    .recorded
                    .lock()
                    .map_err(|_| PortError::conflict("lock poisoned"))?;
                g.push(RecordedPromptStats {
                    user_prompt_bytes: request.user_prompt.len(),
                    system_prompt_bytes: request.system_prompt.len(),
                    max_output_tokens: request.max_output_tokens,
                });
                g.len()
            };
            if let Some(cb) = self.on_call.as_ref() {
                cb(call_idx);
            }
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }

            let step = self
                .steps
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?
                .pop_front()
                .ok_or_else(|| PortError::conflict("unexpected extra provider call"))?;

            let content = match step {
                StressStep::Blueprint(bp) => bp,
                StressStep::PageOps { page_id, ops } => {
                    let fp = request
                        .user_prompt
                        .split("\"base_topology_fingerprint\":\"")
                        .nth(1)
                        .and_then(|s| s.split('"').next())
                        .unwrap_or("sha256:0");
                    json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": page_id,
                        "base_topology_fingerprint": fp,
                        "summary": format!("Synthesize {page_id}"),
                        "source": { "actor": "ai", "request_id": request.request_id },
                        "operations": ops
                    })
                    .to_string()
                }
            };

            Ok(AiCompletionResponse {
                provider_id: "dqa5-stress-stub".to_string(),
                model_id: "stress-model-1".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(450),
                    output_tokens: Some(350),
                    total_tokens: Some(800),
                },
            })
        })
    }
}

fn serverless_ops_from_fixture() -> Result<Value, Box<dyn Error>> {
    let canonical = parse_yaml(SERVERLESS_CANONICAL_YAML)?;
    let page = &canonical.pages[0];
    let mut ops = Vec::new();
    for c in &page.topology.containers {
        ops.push(json!({ "op": "add_container", "container": c }));
    }
    for n in &page.topology.nodes {
        ops.push(json!({ "op": "add_node", "node": n }));
    }
    for e in &page.topology.edges {
        ops.push(json!({ "op": "add_edge", "edge": e }));
    }
    Ok(Value::Array(ops))
}

struct DeterministicTestEntropy(std::sync::atomic::AtomicU8);

impl DeterministicTestEntropy {
    fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(1))
    }
}

impl p2a_ports::EntropySourcePort for DeterministicTestEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), p2a_ports::PortError> {
        let v = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        dest.fill(v);
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], p2a_ports::PortError> {
        let mut buf = [0u8; 16];
        self.fill_bytes(&mut buf)?;
        Ok(buf)
    }
}

#[test]
fn serverless_full_lifecycle_preview_hmac_cas_export_roundtrip_and_version_restore() -> TestResult {
    let registry = Arc::new(CatalogRegistry::from_embedded()?);
    let catalog_svc = Arc::new(CatalogService::with_registry(Arc::clone(&registry)));
    let policy = Arc::new(DefaultApprovalPolicy);
    let verifier = Arc::new(ApprovalTokenGuard::from_key_bytes([0x99u8; 32]));
    let entropy: Arc<dyn p2a_ports::EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
    let store = InMemoryWorkspace::new();
    let audit_seq = Arc::new(AuditSequenceCounter::new());
    let runtime_runs = AiLongSpecRunCoordinator::from_config(AiLongSpecRunConfig {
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
    let ai_svc = AiArchitectureService::new(&registry, policy.as_ref());
    let pure_services = PureAppServices::from_embedded()?;

    // 1. Preview Serverless Incident Remediation via AiArchitectureService (`LongSpecMode::SinglePage`)
    let bp_json = json!({
        "project_summary": "AWS Serverless Incident Remediation in us-east-1",
        "pages": [{
            "page_id": "page_main",
            "page_name": "Serverless Incident Remediation",
            "tier_focus": "Regional Serverless",
            "section_indices": [0, 1, 2, 3],
            "estimated_services": [
                "aws-lambda",
                "amazon-cloudwatch",
                "amazon-eventbridge",
                "aws-systems-manager"
            ],
            "shared_boundary_refs": []
        }],
        "requirements": [{
            "id": "REQ-01",
            "title": "Serverless remediation pipeline",
            "priority": "hard",
            "section_hint": 2,
            "expected_services": ["aws-lambda", "amazon-cloudwatch", "amazon-eventbridge", "aws-systems-manager"],
            "target_page_id": "page_main"
        }],
        "cross_page_links": []
    })
    .to_string();

    let provider = StressProvider::new(
        vec![
            StressStep::Blueprint(bp_json),
            StressStep::PageOps {
                page_id: "page_main".to_string(),
                ops: serverless_ops_from_fixture()?,
            },
        ],
        128 * 1024,
        16_384,
        None,
    );

    let preview = poll_ready(ai_svc.generate_topology(
        &provider,
        &GenerateTopologyRequest {
            document_id: "serverless_incident_remediation".to_string(),
            document_title: "AWS Serverless Incident Remediation".to_string(),
            page_id: "page_main".to_string(),
            user_prompt: SERVERLESS_SPEC_MD.to_string(),
            request_id: "req-dqa5-e2e".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_100_000,
            ttl_secs: 900,
            spec_mode: LongSpecMode::MultiPage,
            max_pages: Some(1),
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    assert!(preview.requires_approval);
    let proposed_doc = preview
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    assert_eq!(proposed_doc.pages[0].topology.edges.len(), 11);

    // 2. Persist preview -> inspect via MCP inbox & preview bundle (must expose Edge.description, never raw HMAC secret)
    runtime_runs.save_long_spec_preview(&preview)?;
    let inbox = previews.list_mcp_proposals_inbox_workspace(
        Some("serverless_incident_remediation"),
        1_700_100_005,
        20,
    )?;
    assert_eq!(inbox.len(), 1);
    let inbox_json = serde_json::to_string(&inbox[0])?;
    assert!(!inbox_json.contains("approval_binding"));
    assert!(!inbox_json.contains(&preview.provenance.nonce));

    let mcp_bundle = previews.preview_mcp_proposal_workspace(
        Some("serverless_incident_remediation"),
        &preview.provenance.proposal_id,
        1_700_100_005,
    )?;
    let mcp_doc = mcp_bundle
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document in MCP preview bundle")?;
    let expected_descs: BTreeMap<String, Option<String>> = proposed_doc.pages[0]
        .topology
        .edges
        .iter()
        .map(|e| (e.id.clone(), e.description.clone()))
        .collect();
    assert_eq!(
        mcp_doc.pages[0]
            .topology
            .edges
            .iter()
            .map(|e| (e.id.clone(), e.description.clone()))
            .collect::<BTreeMap<_, _>>(),
        expected_descs
    );

    // 3. HMAC Approval -> CAS Commit -> Verify Replay & Stale Revision Denied
    let token = AiArchitectureService::issue_signed_approval_token(
        &preview,
        ApprovalActor::WebUser,
        verifier.as_ref(),
    )?;
    // Stale/non-zero expected_document_revision on a pre-document draft MUST be rejected cleanly,
    // and stale revision on an existing committed doc returns EditGateConflict.
    let stale_err = runtime_runs
        .commit_long_spec_preview(
            "serverless_incident_remediation",
            &preview.provenance.proposal_id,
            &CommitProposalRequest {
                expected_document_revision: 99,
                expected_topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                actor: ApprovalActor::WebUser,
                approval_token: Some(token.clone()),
                now_epoch_secs: 1_700_100_010,
            },
        )
        .err()
        .ok_or("expected stale revision to fail")?;
    assert!(matches!(stale_err, ApplicationError::Port(_)));
    assert_eq!(stale_err.error_code(), "PORT_NOT_FOUND");

    let (committed_res, ver1) = runtime_runs.commit_long_spec_preview(
        "serverless_incident_remediation",
        &preview.provenance.proposal_id,
        &CommitProposalRequest {
            expected_document_revision: 0,
            expected_topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            actor: ApprovalActor::WebUser,
            approval_token: Some(token.clone()),
            now_epoch_secs: 1_700_100_010,
        },
    )?;
    assert_eq!(committed_res.document.document_revision, 1);

    // Verify EditGateConflict is returned when applying a patch with stale revision against committed rev 1.
    let stale_cmd_err = CanvasEditService::new(DocumentLifecycleService::new(
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        policy.as_ref(),
        entropy.as_ref(),
    ))
    .apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "serverless_incident_remediation",
        expected_revision: 0,
        patch: &TopologyPatch {
            patch_kind: "topology".to_string(),
            patch_version: 1,
            document_revision: Some(0),
            target_page_id: "page_main".to_string(),
            base_topology_fingerprint: fingerprint_topology(&committed_res.document)?,
            base_full_fingerprint: None,
            summary: "Stale rev 0".to_string(),
            source: PatchSource {
                actor: PatchActor::Canvas,
                provider: None,
                request_id: "req-stale".to_string(),
            },
            operations: Vec::new(),
        },
        catalog: &registry,
        actor: &ApprovalActor::WebUser,
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: 1_700_100_012,
    })
    .err()
    .ok_or("expected EditGateConflict on stale revision 0 vs live rev 1")?;
    assert!(matches!(
        stale_cmd_err,
        ApplicationError::EditGateConflict {
            expected_revision: 0,
            actual_revision: 1,
            ..
        }
    ));

    // Replay of consumed proposal / token MUST fail.
    let replay_err = runtime_runs
        .commit_long_spec_preview(
            "serverless_incident_remediation",
            &preview.provenance.proposal_id,
            &CommitProposalRequest {
                expected_document_revision: 1,
                expected_topology_fingerprint: fingerprint_topology(&committed_res.document)?,
                actor: ApprovalActor::WebUser,
                approval_token: Some(token),
                now_epoch_secs: 1_700_100_015,
            },
        )
        .err()
        .ok_or("expected replay of committed proposal to fail")?;
    assert_eq!(replay_err.error_code(), "PROPOSAL_ALREADY_DECIDED");

    // 4. Reload from workspace -> inject pinned layout overrides + XML-like untrusted Edge.description -> commit rev 2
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
    let history = VersionHistoryService::new(ws.clone());
    let reloaded_v1 = ws
        .open_document("serverless_incident_remediation")?
        .ok_or("missing committed doc on reload")?;
    assert_eq!(reloaded_v1.document_revision, 1);
    assert_eq!(
        reloaded_v1.pages[0]
            .topology
            .edges
            .iter()
            .map(|e| (e.id.clone(), e.description.clone()))
            .collect::<BTreeMap<_, _>>(),
        expected_descs
    );

    // Apply layout pin + XML-like description update to verify escaping & restore.
    let mut pinned_doc = reloaded_v1.clone();
    pinned_doc.pages[0].layout_overrides.nodes.insert(
        "orchestrator_lambda".to_string(),
        NodeLayoutOverride {
            x: Some(420.0),
            y: Some(200.0),
            pinned: true,
            ..Default::default()
        },
    );
    pinned_doc.pages[0].layout_overrides.edges.insert(
        "e_orch_gh_pr".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 560.0, y: 240.0 }],
            ..Default::default()
        },
    );
    let mut store_docs = store.docs.lock().map_err(|_| "lock poisoned")?;
    store_docs.insert(pinned_doc.meta.id.clone(), pinned_doc.clone());
    drop(store_docs);
    let ver1_pinned = store.create_version(
        &pinned_doc,
        Some(&ver1.version_id),
        "web-user",
        "pinned v1 snapshot",
        1_700_100_020,
    )?;

    let fp_v1 = fingerprint_topology(&pinned_doc)?;
    let xml_edge_desc =
        "<script>alert('xss')</script> & Read src/handler.py, src/config.py, tests/test_handler.py";
    let update_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(1),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp_v1,
        base_full_fingerprint: None,
        summary: "Update e_orch_gh_read description with XML-like chars".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-xml-desc".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e_orch_gh_read".to_string(),
            changes: EdgeChanges {
                description: Some(Some(xml_edge_desc.to_string())),
                ..Default::default()
            },
        }],
    };
    let res_v2 = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "serverless_incident_remediation",
        expected_revision: 1,
        patch: &update_patch,
        catalog: &registry,
        actor: &ApprovalActor::WebUser,
        approval_token: None,
        verifier: verifier.as_ref(),
        now_epoch_secs: 1_700_100_030,
    })?;
    assert_eq!(res_v2.document.document_revision, 2);

    // 5. Export via `PureAppServices::export_architecture` across SVG / Draw.io / Mermaid / PNG
    // 5a. SVG: escaped <title>/<desc>, ZERO <foreignObject>, ZERO unescaped <script>, ZERO missing visible labels
    let svg_res = pure_services.export_architecture(
        &res_v2.document,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert!(svg_res.layout.quality.hard.is_clean());
    assert_eq!(svg_res.layout.quality.missing_visible_edge_labels, 0);
    let svg_str = svg_res.output.as_str()?;
    assert!(!svg_str.contains("<foreignObject"));
    assert!(!svg_str.contains("<script>"));
    assert!(svg_str.contains("&lt;script&gt;alert(&apos;xss&apos;)&lt;/script&gt;"));
    assert!(svg_str.contains("<title>Read Repo</title>"));
    assert!(svg_str.contains("<desc>"));
    assert!(svg_str.contains("WithDecryption=true"));

    // 5b. Draw.io: `<object ... p2a_description="...">` + lossless import round-trip of Edge.description
    let drawio_res = pure_services.export_architecture(
        &res_v2.document,
        &ExportArchitectureRequest {
            format: ExportFormat::Drawio,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    let drawio_xml = drawio_res.output.as_str()?;
    assert!(drawio_xml.contains("<object "));
    assert!(drawio_xml.contains("p2a_description="));
    assert!(!drawio_xml.contains("<script>"));

    let imported = pure_services.import_drawio_preview(
        drawio_xml.as_bytes(),
        &DrawioImportOptions::default(),
        ValidatorOptions::default(),
    )?;
    assert!(imported.import.requires_approval);
    let imported_edges: BTreeMap<Option<String>, Option<String>> = imported.import.document.pages
        [0]
    .topology
    .edges
    .iter()
    .map(|e| (e.label.clone(), e.description.clone()))
    .collect();
    for orig_edge in &res_v2.document.pages[0].topology.edges {
        assert_eq!(
            imported_edges.get(&orig_edge.label),
            Some(&orig_edge.description),
            "Draw.io round-trip lost Edge.description for '{:?}'",
            orig_edge.label
        );
    }

    // 5c. Mermaid: Lossy + EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED
    let mermaid_res = pure_services.export_architecture(
        &res_v2.document,
        &ExportArchitectureRequest {
            format: ExportFormat::Mermaid,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(mermaid_res.output.fidelity, ExportFidelity::Lossy);
    assert!(mermaid_res
        .output
        .has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));

    // 5d. PNG: feature-gated (Lossy + EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED when enabled)
    let png_attempt = pure_services.export_architecture(
        &res_v2.document,
        &ExportArchitectureRequest {
            format: ExportFormat::Png,
            png_scale: 1.0,
            ..Default::default()
        },
        &NeverCancelled,
    );
    #[cfg(feature = "png")]
    {
        let png_res = png_attempt?;
        assert_eq!(png_res.output.fidelity, ExportFidelity::Lossy);
        assert!(png_res
            .output
            .has_warning(EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED));
        assert!(png_res.output.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    #[cfg(not(feature = "png"))]
    {
        assert!(matches!(
            png_attempt,
            Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
        ));
    }

    // 6. Version Restore: restore ver1_pinned -> original Edge.description and pinned overrides come back!
    let fp_v2 = fingerprint_topology(&res_v2.document)?;
    let restore_token = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &ver1_pinned.version_id,
            action: ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: "serverless_incident_remediation",
            expected_revision: 2,
            topology_fingerprint: &fp_v2,
            now_epoch_secs: 1_700_100_040,
            ttl_secs: 300,
            nonce: "restore-dqa5-nonce".to_string(),
        },
        verifier.as_ref(),
    )?;
    let restored = history.restore_version(RestoreVersionRequest {
        document_id: "serverless_incident_remediation",
        version_id: &ver1_pinned.version_id,
        expected_revision: 2,
        actor: &ApprovalActor::WebUser,
        approval_token: &restore_token,
        verifier: verifier.as_ref(),
        now_epoch_secs: 1_700_100_040,
    })?;
    assert_eq!(restored.document.document_revision, 3);
    assert_eq!(
        restored.document.pages[0]
            .topology
            .edges
            .iter()
            .map(|e| (e.id.clone(), e.description.clone()))
            .collect::<BTreeMap<_, _>>(),
        expected_descs
    );
    assert!(restored.document.pages[0]
        .layout_overrides
        .nodes
        .get("orchestrator_lambda")
        .is_some_and(|n| n.pinned && n.x == Some(420.0)));
    assert!(restored.document.pages[0]
        .layout_overrides
        .edges
        .contains_key("e_orch_gh_pr"));

    // 7. Fixture paths inside `edge.description` (`src/handler.py`, `src/config.py`, `tests/test_handler.py`)
    //    must NEVER be read/executed from disk or turned into resources by IaC, Simulation, or Drift!
    let catalog_arc = Arc::new(CatalogService::with_registry(registry));
    let iac_svc = IacService::new(catalog_arc.clone(), None);
    let tf_bundle = iac_svc.generate_iac_bundle(
        &res_v2.document,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )?;
    let tf_text: String = tf_bundle
        .files
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!tf_text.contains("handler.py"));
    assert!(!tf_text.contains("alert('xss')"));

    let sim_svc = SimulationService::new(catalog_arc);
    let sim_res = sim_svc.simulate_architecture(
        &res_v2.document,
        &SimulationConfig::default(),
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    assert!(sim_res.run.errors.is_empty());

    let gov = ArchitectureGovernanceService::new();
    let drift_res = gov.compare_diagram_against_iac(
        &res_v2.document,
        "terraform",
        "main.tf",
        "",
        SourceOfTruthPolicy::ManualApprovalMerge,
        "epoch:1",
    )?;
    assert!(!drift_res.drift.items.is_empty());
    let drift_json = serde_json::to_string(&drift_res)?;
    assert!(!drift_json.contains("handler.py"));
    assert!(!drift_json.contains("alert('xss')"));

    // Canonical YAML fixture parses cleanly and validates with zero errors as well.
    let parsed_fixture = parse_yaml(SERVERLESS_CANONICAL_YAML)?;
    let render_res =
        pure_services.render_architecture(&parsed_fixture, &Default::default(), &NeverCancelled)?;
    assert!(!render_res.validation.has_errors());
    assert!(render_res.layouts[0].quality.hard.is_clean());
    Ok(())
}

#[test]
fn long_spec_admission_limits_boundary_matrix() -> TestResult {
    // 1. Exact MAX_INPUT_CHARS (200_000) across 10 sections (< 32 KiB/section) passes; 200_001 rejects.
    let mut exact_chars = String::new();
    let per_sec = MAX_INPUT_CHARS / 10;
    for i in 0..10 {
        let hdr = format!("# S{i}\n");
        let pad = per_sec - hdr.len() - 1;
        exact_chars.push_str(&hdr);
        exact_chars.push_str(&"a".repeat(pad));
        exact_chars.push('\n');
    }
    assert_eq!(exact_chars.chars().count(), MAX_INPUT_CHARS);
    assert!(analyze_spec(&exact_chars).is_ok());

    let over_chars = format!("{exact_chars}a");
    let err_chars = analyze_spec(&over_chars)
        .err()
        .ok_or("expected >200k chars rejection")?;
    assert_eq!(err_chars.code(), "AI_INPUT_TOO_LARGE");

    // 2. Exceeding MAX_INPUT_BYTES (> 1 MiB) -> AI_INPUT_TOO_LARGE
    let over_bytes = format!("# Big\n{}", "a".repeat(MAX_INPUT_BYTES));
    let err_bytes = analyze_spec(&over_bytes)
        .err()
        .ok_or("expected >1 MiB rejection")?;
    assert_eq!(err_bytes.code(), "AI_INPUT_TOO_LARGE");

    // Exact MAX_SECTION_BYTES (32 KiB) vs 32 KiB + 1
    let header = "# Sec\n";
    let ok_sec = format!("{header}{}", "x".repeat(MAX_SECTION_BYTES - header.len()));
    assert_eq!(ok_sec.len(), MAX_SECTION_BYTES);
    assert!(analyze_spec(&ok_sec).is_ok());

    let over_sec = format!(
        "{header}{}",
        "x".repeat(MAX_SECTION_BYTES - header.len() + 1)
    );
    assert_eq!(over_sec.len(), MAX_SECTION_BYTES + 1);
    let err_sec = analyze_spec(&over_sec)
        .err()
        .ok_or("expected >32 KiB section rejection")?;
    assert_eq!(err_sec.code(), "AI_INPUT_TOO_LARGE");

    // Exact MAX_SECTIONS (512) vs 513 sections
    let mut sec_512 = String::new();
    for i in 0..MAX_SECTIONS {
        sec_512.push_str(&format!("# S{i}\nLambda\n"));
    }
    let analysis_512 = analyze_spec(&sec_512)?;
    assert_eq!(analysis_512.sections.len(), MAX_SECTIONS);

    let sec_513 = format!("{sec_512}# S512\nLambda\n");
    let err_513 = analyze_spec(&sec_513)
        .err()
        .ok_or("expected >512 sections rejection")?;
    assert_eq!(err_513.code(), "AI_INPUT_TOO_LARGE");

    Ok(())
}

#[test]
fn long_spec_four_pages_forty_five_nodes_bounded_calls_context_reports_and_cancel() -> TestResult {
    let registry = Arc::new(CatalogRegistry::from_embedded()?);
    let policy = DefaultApprovalPolicy;
    let ai_svc = AiArchitectureService::new(&registry, &policy);
    let store = InMemoryWorkspace::new();

    // Build ~140 KiB multi-section synthetic spec (`UltraLong` tier, 16 sections < 32 KiB each)
    let mut ultra_spec = String::new();
    for i in 0..16 {
        ultra_spec.push_str(&format!(
            "# Tier Section {i}\n{}\n\n",
            "Serverless AWS Lambda, CloudWatch Logs, EventBridge, and SSM Parameter in us-east-1 without VPC. "
                .repeat(95)
        ));
    }
    assert!(ultra_spec.len() > 100_000);
    assert!(ultra_spec.len() < MAX_INPUT_BYTES);

    // 4 pages x 45 nodes/page + 40 requirements (exact blueprint ceilings!)
    let pages_bp: Vec<Value> = (1..=MAX_BLUEPRINT_PAGES)
        .map(|p| {
            let est: Vec<String> = (0..MAX_ESTIMATED_NODES_PER_PAGE)
                .map(|_| "aws-lambda".to_string())
                .collect();
            json!({
                "page_id": format!("page_{p}"),
                "page_name": format!("Page {p}"),
                "tier_focus": "Serverless Scale",
                "section_indices": [(p - 1) * 4, (p - 1) * 4 + 1, (p - 1) * 4 + 2, (p - 1) * 4 + 3],
                "estimated_services": est,
                "shared_boundary_refs": []
            })
        })
        .collect();
    let reqs_bp: Vec<Value> = (1..=MAX_BLUEPRINT_REQUIREMENTS)
        .map(|r| {
            let page_idx = ((r - 1) % MAX_BLUEPRINT_PAGES) + 1;
            json!({
                "id": format!("REQ-{r:02}"),
                "title": format!("Lambda Pool {r}"),
                "priority": "hard",
                "section_hint": (r - 1) % 16,
                "expected_services": ["aws-lambda"],
                "target_page_id": format!("page_{page_idx}")
            })
        })
        .collect();
    let bp_json = json!({
        "project_summary": "4-page 45-node/page serverless stress test",
        "pages": pages_bp,
        "requirements": reqs_bp,
        "cross_page_links": []
    })
    .to_string();

    let build_page_steps = || -> Vec<StressStep> {
        let mut steps = vec![StressStep::Blueprint(bp_json.clone())];
        for p in 1..=MAX_BLUEPRINT_PAGES {
            let mut ops = vec![
                json!({ "op": "add_container", "container": { "id": format!("aws_cloud_{p}"), "kind": "aws_cloud", "label": "AWS Cloud" } }),
                json!({ "op": "add_container", "container": { "id": format!("region_{p}"), "kind": "region", "label": "us-east-1", "subtitle": "us-east-1", "parent": format!("aws_cloud_{p}") } }),
            ];
            for n in 0..MAX_ESTIMATED_NODES_PER_PAGE {
                let nid = format!("p{p}_fn_{n:02}");
                let parent = if n % 2 == 0 {
                    Value::Null // half root -> exercises SafeAdopt + NormalizationReport bounds!
                } else {
                    Value::String(format!("region_{p}"))
                };
                ops.push(json!({
                    "op": "add_node",
                    "node": {
                        "id": nid,
                        "kind": "service",
                        "label": format!("Lambda {n}"),
                        "parent": parent,
                        "catalog_ref": {
                            "catalog_id": AWS_CATALOG_ID,
                            "entry_id": "service:compute:aws-lambda",
                            "kind": "service",
                            "slug": "aws-lambda"
                        }
                    }
                }));
            }
            // Add a chain of edges with descriptions to exercise edge description + layout stress.
            for n in 0..(MAX_ESTIMATED_NODES_PER_PAGE - 1) {
                ops.push(json!({
                    "op": "add_edge",
                    "edge": {
                        "id": format!("p{p}_e_{n:02}"),
                        "from": format!("p{p}_fn_{n:02}"),
                        "to": format!("p{p}_fn_{:02}", n + 1),
                        "label": "Invoke next",
                        "description": "Bounded correlation_id telemetry",
                        "direction": "one_way"
                    }
                }));
            }
            steps.push(StressStep::PageOps {
                page_id: format!("page_{p}"),
                ops: Value::Array(ops),
            });
        }
        steps
    };

    // 1. Stress Run with tight 48 KiB provider context cap: verify bounded calls (5), bounded context,
    //    bounded NormalizationReport, and 4 x 45 nodes laid out cleanly!
    let context_cap = 48 * 1024;
    let stress_provider = StressProvider::new(build_page_steps(), context_cap, 16_384, None);
    let preview = poll_ready(ai_svc.generate_topology(
        &stress_provider,
        &GenerateTopologyRequest {
            document_id: "doc_stress_4x45".to_string(),
            document_title: "Stress 4x45".to_string(),
            user_prompt: ultra_spec.clone(),
            request_id: "req-stress-4x45".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_200_000,
            ttl_secs: 900,
            spec_mode: LongSpecMode::MultiPage,
            max_pages: Some(4),
            max_requirements: Some(40),
            ..Default::default()
        },
        &NeverCancelled,
    ))??;

    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    let stats = stress_provider.stats();
    assert_eq!(stats.len(), 5, "1 blueprint + 4 page calls expected");
    for call in &stats {
        assert!(
            call.user_prompt_bytes <= context_cap,
            "user_prompt_bytes {} exceeded context cap {}",
            call.user_prompt_bytes,
            context_cap
        );
        assert!(call.max_output_tokens <= 16_384);
    }

    let doc = preview
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    assert_eq!(doc.pages.len(), 4);
    assert_eq!(preview.page_layouts.len(), 4);
    for (idx, page) in doc.pages.iter().enumerate() {
        assert_eq!(page.topology.nodes.len(), MAX_ESTIMATED_NODES_PER_PAGE);
        assert_eq!(
            preview.page_layouts[idx].nodes.len(),
            MAX_ESTIMATED_NODES_PER_PAGE
        );
        assert!(preview.page_layouts[idx].quality.hard.is_clean());
    }

    let norm_rep = preview
        .normalization_report
        .as_ref()
        .ok_or("missing normalization_report")?;
    assert!(norm_rep.applied.len() <= MAX_HYGIENE_APPLIED);
    assert!(norm_rep.diagnostics.len() <= MAX_HYGIENE_DIAGNOSTICS);

    // 2. Token budget exhaustion fails deterministically via AI_BUDGET_EXCEEDED without persisting.
    let tight_budget_provider = StressProvider::new(build_page_steps(), context_cap, 16_384, None);
    let mut tight_cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        ..Default::default()
    };
    tight_cfg.egress_policy.max_total_tokens = 1_500; // 2 calls = 1_600 tokens > 1_500
    let budget_err = poll_ready(ai_svc.generate_topology(
        &tight_budget_provider,
        &GenerateTopologyRequest {
            document_id: "doc_stress_budget".to_string(),
            user_prompt: ultra_spec.clone(),
            request_id: "req-stress-budget".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            heal_config: tight_cfg,
            ..Default::default()
        },
        &NeverCancelled,
    ))?
    .err()
    .ok_or("expected AI_BUDGET_EXCEEDED")?;
    assert_eq!(budget_err.error_code(), "AI_BUDGET_EXCEEDED");
    assert!(store.get_document("doc_stress_budget")?.is_none());

    // 3. Cooperative cancellation mid-run (cancels right after page 2 provider call) aborts cleanly.
    let cancel_flag = Arc::new(AtomicCancelFlag::new());
    let cancel_trigger = Arc::clone(&cancel_flag);
    let cancel_provider = StressProvider::new(
        build_page_steps(),
        context_cap,
        16_384,
        Some(Box::new(move |call_idx| {
            if call_idx == 3 {
                cancel_trigger.cancel();
            }
        })),
    );
    let cancel_err = poll_ready(ai_svc.generate_topology(
        &cancel_provider,
        &GenerateTopologyRequest {
            document_id: "doc_stress_cancel".to_string(),
            user_prompt: ultra_spec,
            request_id: "req-stress-cancel".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        cancel_flag.as_ref(),
    ))?
    .err()
    .ok_or("expected mid-run cancellation")?;
    assert!(matches!(
        cancel_err,
        ApplicationError::Ai(AiError::Cancelled)
    ));
    assert!(cancel_provider.stats().len() <= 3);
    assert!(store.get_document("doc_stress_cancel")?.is_none());

    Ok(())
}
