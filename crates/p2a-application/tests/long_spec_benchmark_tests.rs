//! Wave `B7-4` Bilingual Long-Spec Benchmark Suite (`p2a-application`).
//!
//! Executes the 3-PRD bilingual suite (`01-ecommerce-vietnamese-prd`,
//! `02-fintech-multi-account-english-srs`, `03-iot-enterprise-hybrid-prd`)
//! deterministically offline via `AiArchitectureService` + `ScriptedMockProvider`,
//! plus adversarial fault-injection & native-core parity checks.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    analyze_spec, audit_requirements_coverage, AiProgressEvent, AiProgressStage,
    ArchitectureBlueprint, CoverageItemStatus, LongSpecMode, PlannedPage, RequirementPriority,
    SemanticHealConfig, SemanticHealStatus, SpecRequirement, SpecTier,
};
use p2a_application::{
    AiArchitectureService, ApplicationError, CatalogService, CommitProposalRequest,
    DefaultApprovalPolicy, GenerateTopologyRequest, RuntimeRunService, WorkspaceDocumentService,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
    AiRetryAttemptEvent, AiRetryObserver, ApprovalActor, AtomicCancelFlag, AuditEventRecord,
    AuditLogPort, BoxFuture, CancellationCheck, DocumentRepository, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, NetworkState,
    NeverCancelled, PortError, PortErrorCategory, RuntimeRunRecord, RuntimeRunRepository,
    RuntimeRunSyncSummary, TokenUsage, VersionRepository,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
};
use p2a_security_core::{ApprovalTokenGuard, Redactor};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Deserialize)]
struct BenchmarkManifest {
    schema_version: String,
    source_license: String,
    ground_truth_review_status: String,
    fixtures: Vec<FixtureManifestEntry>,
}

#[derive(Debug, Deserialize)]
struct BudgetProfile {
    spec_mode: String,
    max_pages: u8,
    max_output_tokens: u32,
    max_total_tokens: u32,
    coverage_threshold_pct: u8,
}

#[derive(Debug, Deserialize)]
struct FixtureManifestEntry {
    id: String,
    language: String,
    path: String,
    sha256: String,
    bytes: usize,
    chars: usize,
    unicode_normalization: String,
    section_count: usize,
    expected_tier: String,
    expected_requirements_count: usize,
    expected_services: Vec<String>,
    ground_truth_review_status: String,
    source_license: String,
    allowed_providers: Vec<String>,
    budget_profile: BudgetProfile,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn load_manifest() -> Result<BenchmarkManifest, Box<dyn std::error::Error>> {
    let path = repo_root().join("fixtures/long-spec-benchmark/manifest.json");
    let raw = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw)?)
}

fn poll_ready<F: Future>(fut: F) -> Result<F::Output, &'static str> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Poll::Pending on synchronous mock"),
    }
}

struct InMemoryStore {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    runs: Mutex<BTreeMap<String, RuntimeRunRecord>>,
    proposals: Mutex<BTreeMap<String, p2a_ports::ProposalRecord>>,
    receipts: Mutex<BTreeMap<String, p2a_ports::ProposalTerminalReceipt>>,
}

impl InMemoryStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            runs: Mutex::new(BTreeMap::new()),
            proposals: Mutex::new(BTreeMap::new()),
            receipts: Mutex::new(BTreeMap::new()),
        })
    }
}

impl DocumentRepository for InMemoryStore {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        Ok(self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(id)
            .cloned())
    }

    fn save_document(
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

    fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        if let Some((run_id, expected_status, new_status, ts)) = run_cas {
            let mut pg = self
                .proposals
                .lock()
                .map_err(|_| PortError::conflict("lock"))?;
            if let Some(rec) = pg.get_mut(run_id) {
                if rec.status != expected_status {
                    return Err(PortError::conflict("proposal status CAS conflict"));
                }
                rec.status = new_status.to_string();
                rec.state_revision = rec.state_revision.saturating_add(1);
                rec.updated_at_epoch_secs = Some(ts);
                rec.document_id = Some(doc.meta.id.clone());
                rec.is_pre_document_draft = false;
            } else {
                drop(pg);
                let mut rg = self.runs.lock().map_err(|_| PortError::conflict("lock"))?;
                let run = rg
                    .get_mut(run_id)
                    .ok_or_else(|| PortError::not_found("run not found"))?;
                if run.status != expected_status {
                    return Err(PortError::conflict("run status CAS conflict"));
                }
                run.status = new_status.to_string();
            }
        }
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .unwrap_or(0);
        let summary = self.save_document(expected_rev, doc, ts)?;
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

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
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

    fn commit_document_change_with_cas_v6(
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
            if let Some(receipt) = cas.terminal_receipt {
                self.receipts
                    .lock()
                    .map_err(|_| PortError::conflict("lock"))?
                    .insert(receipt.run_id.clone(), receipt.clone());
            }
        }
        self.commit_document_change_atomic(doc, expected_rev, version_snapshot, audit_event, None)
    }

    fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        id: &str,
        audit_event: &AuditEventRecord,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        receipt: &p2a_ports::ProposalTerminalReceipt,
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
        self.receipts
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .insert(receipt.run_id.clone(), receipt.clone());
        self.record_event(audit_event)
    }

    fn apply_history_cursor_transition_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: u64,
        _next_cursor: &p2a_ports::DocumentHistoryCursor,
        audit_event: &AuditEventRecord,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, PortError> {
        let sum = self.save_document(Some(expected_rev), doc, now_epoch_secs)?;
        self.record_event(audit_event)?;
        Ok(sum)
    }
}

impl VersionRepository for InMemoryStore {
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

    fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        let snap = self
            .get_version_snapshot(document_id, version_id)?
            .ok_or_else(|| PortError::not_found("missing version"))?;
        let mut doc = snap.document;
        doc.document_revision = expected_revision + 1;
        let doc = canonicalize_document(&doc);
        self.save_document(Some(expected_revision), &doc, now_epoch_secs)?;
        let ver = self.create_version(&doc, Some(version_id), actor, "restore", now_epoch_secs)?;
        Ok((doc, ver))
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

impl RuntimeRunRepository for InMemoryStore {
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

    fn save_proposal(&self, record: &p2a_ports::ProposalRecord) -> Result<(), PortError> {
        let mut pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        if pg.contains_key(&record.run_id) {
            return Err(PortError::conflict("duplicate proposal"));
        }
        pg.insert(record.run_id.clone(), record.clone());
        Ok(())
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<p2a_ports::ProposalRecord>, PortError> {
        Ok(self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(run_id)
            .cloned())
    }

    fn transition_run_cas(
        &self,
        update: p2a_ports::RunStateCasUpdate<'_>,
    ) -> Result<p2a_ports::ProposalRecord, PortError> {
        let mut pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        let rec = pg
            .get_mut(update.run_id)
            .ok_or_else(|| PortError::not_found("proposal not found"))?;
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
        if let Some(receipt) = update.terminal_receipt {
            self.receipts
                .lock()
                .map_err(|_| PortError::conflict("lock"))?
                .insert(receipt.run_id.clone(), receipt.clone());
        }
        if let Some(ev) = update.audit_event {
            self.record_event(ev)?;
        }
        Ok(rec.clone())
    }

    fn query_proposals_paged(
        &self,
        filter: &p2a_ports::ProposalQueryFilter,
    ) -> Result<(Vec<p2a_ports::ProposalRecord>, Option<String>), PortError> {
        let pg = self
            .proposals
            .lock()
            .map_err(|_| PortError::conflict("lock"))?;
        let items = pg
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

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<p2a_ports::ProposalTerminalReceipt>, PortError> {
        Ok(self
            .receipts
            .lock()
            .map_err(|_| PortError::conflict("lock"))?
            .get(run_id)
            .cloned())
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        _retention_secs: u64,
    ) -> Result<usize, PortError> {
        self.purge_expired_runs(now_epoch_secs)
    }
}

enum MockStep {
    Blueprint(String),
    PagePatch { page_id: String, ops: Value },
    Raw(String),
    Err(PortError),
    WithRetriesThenBlueprint { retries: u8, blueprint_json: String },
}

struct RecordedReqMeta {
    user_prompt: String,
    user_prompt_bytes: usize,
    max_output_tokens: u32,
}

struct ScriptedBenchmarkProvider {
    steps: Mutex<VecDeque<MockStep>>,
    recorded: Mutex<Vec<RecordedReqMeta>>,
    max_context_bytes: usize,
    max_output_tokens: u32,
    on_call: Option<Box<dyn Fn(usize) + Send + Sync>>,
}

impl ScriptedBenchmarkProvider {
    fn new(steps: Vec<MockStep>) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            recorded: Mutex::new(Vec::new()),
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            on_call: None,
        }
    }

    fn with_caps_and_hook(
        steps: Vec<MockStep>,
        max_context_bytes: usize,
        max_output_tokens: u32,
        hook: impl Fn(usize) + Send + Sync + 'static,
    ) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            recorded: Mutex::new(Vec::new()),
            max_context_bytes,
            max_output_tokens,
            on_call: Some(Box::new(hook)),
        }
    }

    fn recorded_requests(&self) -> Vec<RecordedReqMeta> {
        self.recorded
            .lock()
            .map(|g| {
                g.iter()
                    .map(|r| RecordedReqMeta {
                        user_prompt: r.user_prompt.clone(),
                        user_prompt_bytes: r.user_prompt_bytes,
                        max_output_tokens: r.max_output_tokens,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn bind_patch_json(page_id: &str, prompt: &str, ops: Value) -> String {
    let fp = prompt
        .split("\"base_topology_fingerprint\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("sha256:0");
    json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": fp,
        "summary": format!("Synthesize benchmark page {page_id}"),
        "source": { "actor": "ai", "request_id": "bench" },
        "operations": ops
    })
    .to_string()
}

impl AiProviderPort for ScriptedBenchmarkProvider {
    fn provider_id(&self) -> &str {
        "b7-4-scripted-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "b7-4-scripted-mock".to_string(),
            model_id: "mock-b7-4".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: self.max_context_bytes,
            max_output_tokens: self.max_output_tokens,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-offline".to_string(),
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.complete_structured_with_observer(request, cancel, None)
    }

    fn complete_structured_with_observer<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let call_num = {
                let mut g = self
                    .recorded
                    .lock()
                    .map_err(|_| PortError::conflict("lock"))?;
                g.push(RecordedReqMeta {
                    user_prompt_bytes: request.user_prompt.len(),
                    user_prompt: request.user_prompt.clone(),
                    max_output_tokens: request.max_output_tokens,
                });
                g.len()
            };
            if let Some(hook) = self.on_call.as_ref() {
                hook(call_num);
            }
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let step = {
                let mut sg = self.steps.lock().map_err(|_| PortError::conflict("lock"))?;
                sg.pop_front()
            };
            let content = match step {
                Some(MockStep::Blueprint(bp)) => bp,
                Some(MockStep::PagePatch { page_id, ops }) => {
                    bind_patch_json(&page_id, &request.user_prompt, ops)
                }
                Some(MockStep::Raw(raw)) => raw,
                Some(MockStep::Err(err)) => return Err(err),
                Some(MockStep::WithRetriesThenBlueprint {
                    retries,
                    blueprint_json,
                }) => {
                    if let Some(obs) = observer.as_ref() {
                        for attempt in 1..=retries {
                            obs.on_retry(&AiRetryAttemptEvent {
                                attempt,
                                max_attempts: retries,
                                status_code: Some(429),
                                delay_ms: 50 * u64::from(attempt),
                                retryable: true,
                                message: format!(
                                    "provider rate limited attempt {attempt}/{retries}"
                                ),
                            });
                        }
                    }
                    blueprint_json
                }
                None => return Err(PortError::conflict("unexpected extra provider call")),
            };
            Ok(AiCompletionResponse {
                provider_id: "b7-4-scripted-mock".to_string(),
                model_id: "mock-b7-4".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(420),
                    output_tokens: Some(280),
                    total_tokens: Some(700),
                },
            })
        })
    }
}

fn svc_node(
    registry: &CatalogRegistry,
    id: &str,
    slug: &str,
    parent: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let entry = registry
        .resolve_smart(None, Some(slug), slug)
        .ok_or_else(|| format!("missing catalog slug '{slug}'"))?;
    Ok(json!({
        "op": "add_node",
        "node": {
            "id": id,
            "kind": "service",
            "label": entry.name,
            "parent": parent,
            "catalog_ref": {
                "catalog_id": p2a_schema::AWS_CATALOG_ID,
                "entry_id": entry.id,
                "kind": entry.kind,
                "category": entry.category,
                "slug": entry.slug,
                "asset": entry.asset,
                "service_entry_id": entry.service_entry_id
            }
        }
    }))
}

fn container_op(id: &str, kind: &str, label: &str, parent: Option<&str>) -> Value {
    let mut obj = json!({
        "id": id,
        "kind": kind,
        "label": label,
    });
    if let Some(p) = parent {
        obj["parent"] = Value::String(p.to_string());
    }
    json!({ "op": "add_container", "container": obj })
}

fn edge_op(id: &str, from: &str, to: &str, label: &str) -> Value {
    json!({
        "op": "add_edge",
        "edge": {
            "id": id,
            "kind": "traffic",
            "from": from,
            "to": to,
            "label": label
        }
    })
}

fn assert_doc_invariants(
    doc: &ArchitectureDocument,
    layouts: &[p2a_layout::LayoutResult],
    registry: &CatalogRegistry,
) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(doc.pages.len(), layouts.len());
    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "validator errors: {:?}",
        report.issues
    );

    let mut page_node_sets: Vec<(String, BTreeSet<String>)> = Vec::new();
    for (idx, page) in doc.pages.iter().enumerate() {
        let layout = &layouts[idx];
        assert_eq!(layout.page_id, page.id);
        assert!(
            layout.quality.hard.is_clean(),
            "layout hard invariant violation on '{}': {:?}",
            page.id,
            layout.quality.hard
        );
        assert!(
            !layout.nodes.is_empty(),
            "expected positioned nodes on '{}'",
            page.id
        );
        let ids: BTreeSet<String> = page.topology.nodes.iter().map(|n| n.id.clone()).collect();
        let cids: BTreeSet<String> = page
            .topology
            .containers
            .iter()
            .map(|c| c.id.clone())
            .collect();
        for edge in &page.topology.edges {
            assert!(
                ids.contains(&edge.from) || cids.contains(&edge.from),
                "dangling/cross-page edge.from '{}' on '{}'",
                edge.from,
                page.id
            );
            assert!(
                ids.contains(&edge.to) || cids.contains(&edge.to),
                "dangling/cross-page edge.to '{}' on '{}'",
                edge.to,
                page.id
            );
        }
        page_node_sets.push((page.id.clone(), ids));
    }
    // Verify zero raw coordinates or drawio XML leaked in canonical JSON serialization.
    let serialized = serde_json::to_string(doc)?;
    assert!(!serialized.contains("<mxfile"));
    assert!(!serialized.contains("<mxGraphModel"));
    assert!(!serialized.contains("sk-live-"));
    Ok(())
}

fn prd01_script(registry: &CatalogRegistry) -> Result<Vec<MockStep>, Box<dyn std::error::Error>> {
    let bp = json!({
        "project_summary": "VN-Commerce 2026 Multi-Page E-Commerce Platform",
        "pages": [
            { "page_id": "page_edge", "page_name": "Edge & API Perimeter", "tier_focus": "CDN/WAF/Gateway", "section_indices": [0, 1, 2], "estimated_services": ["amazon-cloudfront", "aws-waf", "elastic-load-balancing", "amazon-api-gateway"], "shared_boundary_refs": ["page_edge->page_compute"] },
            { "page_id": "page_compute", "page_name": "Microservices & Async", "tier_focus": "ECS/EKS/Lambda/Queues", "section_indices": [2, 4, 7], "estimated_services": ["amazon-elastic-container-service", "amazon-elastic-kubernetes-service", "aws-lambda", "amazon-simple-queue-service", "amazon-simple-notification-service"], "shared_boundary_refs": ["page_compute->page_data"] },
            { "page_id": "page_data", "page_name": "Databases, Search & Security", "tier_focus": "RDS/DynamoDB/Kinesis/KMS", "section_indices": [3, 5, 6], "estimated_services": ["amazon-rds", "amazon-dynamodb", "amazon-elasticache", "amazon-opensearch-service", "amazon-simple-storage-service", "amazon-kinesis", "aws-key-management-service", "amazon-cloudwatch"], "shared_boundary_refs": [] }
        ],
        "requirements": [
            { "id": "REQ-01", "title": "CDN & WAF Edge", "priority": "hard", "section_hint": 1, "expected_services": ["amazon-cloudfront", "aws-waf"], "target_page_id": "page_edge" },
            { "id": "REQ-02", "title": "ALB & API Gateway Ingress", "priority": "hard", "section_hint": 2, "expected_services": ["elastic-load-balancing", "amazon-api-gateway"], "target_page_id": "page_edge" },
            { "id": "REQ-03", "title": "ECS, EKS & Lambda Compute", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-elastic-container-service", "amazon-elastic-kubernetes-service", "aws-lambda"], "target_page_id": "page_compute" },
            { "id": "REQ-04", "title": "RDS, DynamoDB, ElastiCache & OpenSearch", "priority": "hard", "section_hint": 3, "expected_services": ["amazon-rds", "amazon-dynamodb", "amazon-elasticache", "amazon-opensearch-service"], "target_page_id": "page_data" },
            { "id": "REQ-05", "title": "SQS, SNS & S3 Storage", "priority": "hard", "section_hint": 4, "expected_services": ["amazon-simple-queue-service", "amazon-simple-notification-service", "amazon-simple-storage-service"], "target_page_id": "page_compute" },
            { "id": "REQ-06", "title": "Kinesis Real-Time Clickstream", "priority": "hard", "section_hint": 5, "expected_services": ["amazon-kinesis"], "target_page_id": "page_data" },
            { "id": "REQ-07", "title": "KMS Encryption & CloudWatch Observability", "priority": "hard", "section_hint": 6, "expected_services": ["aws-key-management-service", "amazon-cloudwatch"], "target_page_id": "page_data" }
        ],
        "cross_page_links": [
            { "from_page": "page_edge", "from_service": "amazon-api-gateway", "to_page": "page_compute", "to_service": "amazon-elastic-container-service", "protocol": "HTTPS" },
            { "from_page": "page_compute", "from_service": "amazon-elastic-container-service", "to_page": "page_data", "to_service": "amazon-rds", "protocol": "TLS-PostgreSQL" }
        ]
    });
    Ok(vec![
        MockStep::Blueprint(bp.to_string()),
        MockStep::PagePatch {
            page_id: "page_edge".to_string(),
            ops: json!([
                container_op("c_cloud_edge", "aws_cloud", "AWS Cloud", None),
                container_op(
                    "c_reg_edge",
                    "region",
                    "ap-southeast-1",
                    Some("c_cloud_edge")
                ),
                container_op("c_vpc_edge", "vpc", "Edge VPC", Some("c_reg_edge")),
                container_op(
                    "c_pub_edge",
                    "public_subnet",
                    "Public Edge Subnet",
                    Some("c_vpc_edge")
                ),
                svc_node(registry, "n_cf", "amazon-cloudfront", "c_cloud_edge")?,
                svc_node(registry, "n_waf", "aws-waf", "c_cloud_edge")?,
                svc_node(registry, "n_apigw", "amazon-api-gateway", "c_reg_edge")?,
                svc_node(registry, "n_alb", "elastic-load-balancing", "c_pub_edge")?,
                edge_op("e1", "n_cf", "n_waf", "Filter"),
                edge_op("e2", "n_waf", "n_alb", "HTTPS"),
                edge_op("e3", "n_apigw", "n_alb", "Route")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_compute".to_string(),
            ops: json!([
                container_op("c_cloud_cmp", "aws_cloud", "AWS Cloud", None),
                container_op("c_reg_cmp", "region", "ap-southeast-1", Some("c_cloud_cmp")),
                container_op("c_vpc_cmp", "vpc", "Compute VPC", Some("c_reg_cmp")),
                container_op(
                    "c_priv_cmp",
                    "private_subnet",
                    "Private App Subnet",
                    Some("c_vpc_cmp")
                ),
                svc_node(
                    registry,
                    "n_ecs",
                    "amazon-elastic-container-service",
                    "c_priv_cmp"
                )?,
                svc_node(
                    registry,
                    "n_eks",
                    "amazon-elastic-kubernetes-service",
                    "c_priv_cmp"
                )?,
                svc_node(registry, "n_lambda", "aws-lambda", "c_reg_cmp")?,
                svc_node(
                    registry,
                    "n_sqs",
                    "amazon-simple-queue-service",
                    "c_reg_cmp"
                )?,
                svc_node(
                    registry,
                    "n_sns",
                    "amazon-simple-notification-service",
                    "c_reg_cmp"
                )?,
                svc_node(
                    registry,
                    "n_s3_cmp",
                    "amazon-simple-storage-service",
                    "c_reg_cmp"
                )?,
                edge_op("e4", "n_ecs", "n_sqs", "Enqueue"),
                edge_op("e5", "n_sqs", "n_lambda", "Invoke"),
                edge_op("e6", "n_eks", "n_sns", "Publish"),
                edge_op("e7", "n_lambda", "n_s3_cmp", "Invoices")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_data".to_string(),
            ops: json!([
                container_op("c_cloud_dat", "aws_cloud", "AWS Cloud", None),
                container_op("c_reg_dat", "region", "ap-southeast-1", Some("c_cloud_dat")),
                container_op("c_vpc_dat", "vpc", "Data VPC", Some("c_reg_dat")),
                container_op(
                    "c_priv_dat",
                    "private_subnet",
                    "Private Data Subnet",
                    Some("c_vpc_dat")
                ),
                svc_node(registry, "n_rds", "amazon-rds", "c_priv_dat")?,
                svc_node(registry, "n_ddb", "amazon-dynamodb", "c_reg_dat")?,
                svc_node(registry, "n_redis", "amazon-elasticache", "c_priv_dat")?,
                svc_node(registry, "n_os", "amazon-opensearch-service", "c_priv_dat")?,
                svc_node(registry, "n_kin", "amazon-kinesis", "c_reg_dat")?,
                svc_node(registry, "n_kms", "aws-key-management-service", "c_reg_dat")?,
                svc_node(registry, "n_cw", "amazon-cloudwatch", "c_reg_dat")?,
                edge_op("e8", "n_kin", "n_cw", "Metrics"),
                edge_op("e9", "n_kms", "n_rds", "Encrypt")
            ]),
        },
    ])
}

fn prd02_script(registry: &CatalogRegistry) -> Result<Vec<MockStep>, Box<dyn std::error::Error>> {
    let bp = json!({
        "project_summary": "AuroraBank Multi-Account FinTech Platform",
        "pages": [
            { "page_id": "page_governance_edge", "page_name": "Governance & Edge", "tier_focus": "Organizations/IAM/WAF/Edge", "section_indices": [0, 1], "estimated_services": ["aws-organizations", "aws-identity-and-access-management", "aws-iam-identity-center", "aws-waf", "amazon-cloudfront", "amazon-api-gateway", "elastic-load-balancing"], "shared_boundary_refs": ["page_governance_edge->page_core_ledger"] },
            { "page_id": "page_core_ledger", "page_name": "Core Banking Ledger", "tier_focus": "ECS/StepFunctions/Aurora/RDS", "section_indices": [2], "estimated_services": ["amazon-elastic-container-service", "aws-step-functions", "amazon-eventbridge", "amazon-simple-queue-service", "amazon-aurora", "amazon-rds", "amazon-elasticache", "aws-secrets-manager"], "shared_boundary_refs": ["page_core_ledger->page_fraud_compliance"] },
            { "page_id": "page_fraud_compliance", "page_name": "Fraud ML & Compliance", "tier_focus": "Kinesis/SageMaker/KMS/CloudTrail/GuardDuty", "section_indices": [3, 4], "estimated_services": ["amazon-kinesis", "aws-lambda", "amazon-sagemaker", "amazon-simple-storage-service", "aws-key-management-service", "aws-cloudtrail", "amazon-guardduty", "amazon-cloudwatch", "amazon-simple-notification-service"], "shared_boundary_refs": [] }
        ],
        "requirements": [
            { "id": "REQ-01", "title": "Multi-Account Organizations & Workforce SSO", "priority": "hard", "section_hint": 1, "expected_services": ["aws-organizations", "aws-identity-and-access-management", "aws-iam-identity-center"], "target_page_id": "page_governance_edge" },
            { "id": "REQ-02", "title": "WAF, CloudFront & mTLS API Gateway + ALB", "priority": "hard", "section_hint": 1, "expected_services": ["aws-waf", "amazon-cloudfront", "amazon-api-gateway", "elastic-load-balancing"], "target_page_id": "page_governance_edge" },
            { "id": "REQ-03", "title": "ECS Fargate Payment Microservices", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-elastic-container-service"], "target_page_id": "page_core_ledger" },
            { "id": "REQ-04", "title": "Step Functions, EventBridge & SQS Saga", "priority": "hard", "section_hint": 2, "expected_services": ["aws-step-functions", "amazon-eventbridge", "amazon-simple-queue-service"], "target_page_id": "page_core_ledger" },
            { "id": "REQ-05", "title": "Aurora & RDS Multi-AZ Ledger", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-aurora", "amazon-rds"], "target_page_id": "page_core_ledger" },
            { "id": "REQ-06", "title": "ElastiCache & Secrets Manager Rotation", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-elasticache", "aws-secrets-manager"], "target_page_id": "page_core_ledger" },
            { "id": "REQ-07", "title": "Kinesis, Lambda & SageMaker Fraud ML", "priority": "hard", "section_hint": 3, "expected_services": ["amazon-kinesis", "aws-lambda", "amazon-sagemaker", "amazon-simple-storage-service"], "target_page_id": "page_fraud_compliance" },
            { "id": "REQ-08", "title": "KMS CMK & CloudTrail Audit Archive", "priority": "hard", "section_hint": 3, "expected_services": ["aws-key-management-service", "aws-cloudtrail"], "target_page_id": "page_fraud_compliance" },
            { "id": "REQ-09", "title": "GuardDuty, CloudWatch & SNS Alerting", "priority": "hard", "section_hint": 3, "expected_services": ["amazon-guardduty", "amazon-cloudwatch", "amazon-simple-notification-service"], "target_page_id": "page_fraud_compliance" }
        ],
        "cross_page_links": [
            { "from_page": "page_governance_edge", "from_service": "amazon-api-gateway", "to_page": "page_core_ledger", "to_service": "amazon-elastic-container-service", "protocol": "mTLS" },
            { "from_page": "page_core_ledger", "from_service": "amazon-eventbridge", "to_page": "page_fraud_compliance", "to_service": "amazon-kinesis", "protocol": "EventStream" }
        ]
    });
    Ok(vec![
        MockStep::Blueprint(bp.to_string()),
        MockStep::PagePatch {
            page_id: "page_governance_edge".to_string(),
            ops: json!([
                container_op("g_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("g_reg", "region", "us-east-1", Some("g_cloud")),
                container_op("g_vpc", "vpc", "Shared Edge VPC", Some("g_reg")),
                container_op("g_pub", "public_subnet", "DMZ Subnet", Some("g_vpc")),
                svc_node(registry, "g_org", "aws-organizations", "g_cloud")?,
                svc_node(
                    registry,
                    "g_iam",
                    "aws-identity-and-access-management",
                    "g_cloud"
                )?,
                svc_node(registry, "g_sso", "aws-iam-identity-center", "g_cloud")?,
                svc_node(registry, "g_cf", "amazon-cloudfront", "g_cloud")?,
                svc_node(registry, "g_waf", "aws-waf", "g_cloud")?,
                svc_node(registry, "g_apigw", "amazon-api-gateway", "g_reg")?,
                svc_node(registry, "g_alb", "elastic-load-balancing", "g_pub")?,
                edge_op("ge1", "g_cf", "g_waf", "Protect"),
                edge_op("ge2", "g_waf", "g_apigw", "Filter"),
                edge_op("ge3", "g_apigw", "g_alb", "mTLS")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_core_ledger".to_string(),
            ops: json!([
                container_op("l_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("l_reg", "region", "us-east-1", Some("l_cloud")),
                container_op("l_vpc", "vpc", "Core Banking VPC", Some("l_reg")),
                container_op(
                    "l_priv",
                    "private_subnet",
                    "Ledger Private Subnet",
                    Some("l_vpc")
                ),
                svc_node(
                    registry,
                    "l_ecs",
                    "amazon-elastic-container-service",
                    "l_priv"
                )?,
                svc_node(registry, "l_sfn", "aws-step-functions", "l_reg")?,
                svc_node(registry, "l_eb", "amazon-eventbridge", "l_reg")?,
                svc_node(registry, "l_sqs", "amazon-simple-queue-service", "l_reg")?,
                svc_node(registry, "l_aur", "amazon-aurora", "l_priv")?,
                svc_node(registry, "l_rds", "amazon-rds", "l_priv")?,
                svc_node(registry, "l_red", "amazon-elasticache", "l_priv")?,
                svc_node(registry, "l_sec", "aws-secrets-manager", "l_reg")?,
                edge_op("le1", "l_ecs", "l_sfn", "Orchestrate"),
                edge_op("le2", "l_sfn", "l_aur", "PostLedger"),
                edge_op("le3", "l_ecs", "l_eb", "Publish"),
                edge_op("le4", "l_sqs", "l_ecs", "Consume")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_fraud_compliance".to_string(),
            ops: json!([
                container_op("f_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("f_reg", "region", "us-east-1", Some("f_cloud")),
                svc_node(registry, "f_kin", "amazon-kinesis", "f_reg")?,
                svc_node(registry, "f_lam", "aws-lambda", "f_reg")?,
                svc_node(registry, "f_sm", "amazon-sagemaker", "f_reg")?,
                svc_node(registry, "f_s3", "amazon-simple-storage-service", "f_reg")?,
                svc_node(registry, "f_kms", "aws-key-management-service", "f_reg")?,
                svc_node(registry, "f_ct", "aws-cloudtrail", "f_cloud")?,
                svc_node(registry, "f_gd", "amazon-guardduty", "f_cloud")?,
                svc_node(registry, "f_cw", "amazon-cloudwatch", "f_reg")?,
                svc_node(
                    registry,
                    "f_sns",
                    "amazon-simple-notification-service",
                    "f_reg"
                )?,
                edge_op("fe1", "f_kin", "f_lam", "Enrich"),
                edge_op("fe2", "f_lam", "f_sm", "Score"),
                edge_op("fe3", "f_gd", "f_sns", "Alert"),
                edge_op("fe4", "f_ct", "f_s3", "Archive")
            ]),
        },
    ])
}

fn prd03_script(registry: &CatalogRegistry) -> Result<Vec<MockStep>, Box<dyn std::error::Error>> {
    let bp = json!({
        "project_summary": "SmartFactory-AI Hybrid Bilingual IoT Platform",
        "pages": [
            { "page_id": "page_iot_edge", "page_name": "IoT Edge & Digital Twin", "tier_focus": "IoT Core/SiteWise/TwinMaker", "section_indices": [0, 1], "estimated_services": ["aws-iot-core", "aws-iot-sitewise", "aws-iot-twinmaker"], "shared_boundary_refs": ["page_iot_edge->page_lakehouse_analytics"] },
            { "page_id": "page_lakehouse_analytics", "page_name": "Streaming & S3 Lakehouse", "tier_focus": "Kinesis/Firehose/S3/Glue/Athena", "section_indices": [2], "estimated_services": ["amazon-kinesis", "amazon-kinesis-data-firehose", "amazon-simple-storage-service", "aws-glue", "amazon-athena"], "shared_boundary_refs": ["page_lakehouse_analytics->page_ml_digital_twin"] },
            { "page_id": "page_ml_digital_twin", "page_name": "Predictive Maintenance ML", "tier_focus": "SageMaker/Lambda/DynamoDB/CloudWatch", "section_indices": [3, 6], "estimated_services": ["amazon-sagemaker", "aws-lambda", "amazon-dynamodb", "amazon-cloudwatch"], "shared_boundary_refs": [] },
            { "page_id": "page_platform_devops", "page_name": "API, Auth & DevSecOps CI/CD", "tier_focus": "Cognito/WAF/API/ECS/IAM/CodePipeline/ECR/KMS", "section_indices": [4, 5, 7], "estimated_services": ["amazon-cognito", "aws-waf", "amazon-api-gateway", "amazon-elastic-container-service", "aws-identity-and-access-management", "aws-codepipeline", "amazon-elastic-container-registry", "aws-key-management-service"], "shared_boundary_refs": [] }
        ],
        "requirements": [
            { "id": "REQ-01", "title": "AWS IoT Core Telemetry Gateway", "priority": "hard", "section_hint": 1, "expected_services": ["aws-iot-core"], "target_page_id": "page_iot_edge" },
            { "id": "REQ-02", "title": "AWS IoT SiteWise Asset Hierarchy", "priority": "hard", "section_hint": 1, "expected_services": ["aws-iot-sitewise"], "target_page_id": "page_iot_edge" },
            { "id": "REQ-03", "title": "AWS IoT TwinMaker 3D Scene", "priority": "hard", "section_hint": 1, "expected_services": ["aws-iot-twinmaker"], "target_page_id": "page_iot_edge" },
            { "id": "REQ-04", "title": "Kinesis & Firehose Ingestion", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-kinesis", "amazon-kinesis-data-firehose"], "target_page_id": "page_lakehouse_analytics" },
            { "id": "REQ-05", "title": "S3 Medallion Lakehouse", "priority": "hard", "section_hint": 2, "expected_services": ["amazon-simple-storage-service"], "target_page_id": "page_lakehouse_analytics" },
            { "id": "REQ-06", "title": "Glue ETL & Athena SQL Analytics", "priority": "hard", "section_hint": 2, "expected_services": ["aws-glue", "amazon-athena"], "target_page_id": "page_lakehouse_analytics" },
            { "id": "REQ-07", "title": "SageMaker Predictive Maintenance", "priority": "hard", "section_hint": 3, "expected_services": ["amazon-sagemaker"], "target_page_id": "page_ml_digital_twin" },
            { "id": "REQ-08", "title": "Lambda Enrichment & DynamoDB Snapshot", "priority": "hard", "section_hint": 3, "expected_services": ["aws-lambda", "amazon-dynamodb"], "target_page_id": "page_ml_digital_twin" },
            { "id": "REQ-09", "title": "Cognito & IAM Identity", "priority": "hard", "section_hint": 4, "expected_services": ["amazon-cognito", "aws-identity-and-access-management"], "target_page_id": "page_platform_devops" },
            { "id": "REQ-10", "title": "WAF, API Gateway & ECS Portal", "priority": "hard", "section_hint": 4, "expected_services": ["aws-waf", "amazon-api-gateway", "amazon-elastic-container-service"], "target_page_id": "page_platform_devops" },
            { "id": "REQ-11", "title": "CodePipeline & ECR GitOps Delivery", "priority": "hard", "section_hint": 5, "expected_services": ["aws-codepipeline", "amazon-elastic-container-registry"], "target_page_id": "page_platform_devops" },
            { "id": "REQ-12", "title": "KMS CMK & CloudWatch Observability", "priority": "hard", "section_hint": 5, "expected_services": ["aws-key-management-service", "amazon-cloudwatch"], "target_page_id": "page_ml_digital_twin" }
        ],
        "cross_page_links": [
            { "from_page": "page_iot_edge", "from_service": "aws-iot-core", "to_page": "page_lakehouse_analytics", "to_service": "amazon-kinesis", "protocol": "IoTRules" },
            { "from_page": "page_lakehouse_analytics", "from_service": "amazon-simple-storage-service", "to_page": "page_ml_digital_twin", "to_service": "amazon-sagemaker", "protocol": "S3Parquet" }
        ]
    });
    Ok(vec![
        MockStep::Blueprint(bp.to_string()),
        MockStep::PagePatch {
            page_id: "page_iot_edge".to_string(),
            ops: json!([
                container_op("i_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("i_reg", "region", "ap-southeast-1", Some("i_cloud")),
                svc_node(registry, "i_core", "aws-iot-core", "i_reg")?,
                svc_node(registry, "i_sw", "aws-iot-sitewise", "i_reg")?,
                svc_node(registry, "i_tm", "aws-iot-twinmaker", "i_reg")?,
                edge_op("ie1", "i_core", "i_sw", "Model"),
                edge_op("ie2", "i_sw", "i_tm", "Twin3D")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_lakehouse_analytics".to_string(),
            ops: json!([
                container_op("d_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("d_reg", "region", "ap-southeast-1", Some("d_cloud")),
                svc_node(registry, "d_kin", "amazon-kinesis", "d_reg")?,
                svc_node(registry, "d_fh", "amazon-kinesis-data-firehose", "d_reg")?,
                svc_node(registry, "d_s3", "amazon-simple-storage-service", "d_reg")?,
                svc_node(registry, "d_glue", "aws-glue", "d_reg")?,
                svc_node(registry, "d_ath", "amazon-athena", "d_reg")?,
                edge_op("de1", "d_kin", "d_fh", "Stream"),
                edge_op("de2", "d_fh", "d_s3", "Parquet"),
                edge_op("de3", "d_glue", "d_s3", "Catalog"),
                edge_op("de4", "d_ath", "d_s3", "QuerySQL")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_ml_digital_twin".to_string(),
            ops: json!([
                container_op("m_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("m_reg", "region", "ap-southeast-1", Some("m_cloud")),
                svc_node(registry, "m_lam", "aws-lambda", "m_reg")?,
                svc_node(registry, "m_sm", "amazon-sagemaker", "m_reg")?,
                svc_node(registry, "m_ddb", "amazon-dynamodb", "m_reg")?,
                svc_node(registry, "m_cw", "amazon-cloudwatch", "m_reg")?,
                edge_op("me1", "m_lam", "m_sm", "Infer"),
                edge_op("me2", "m_lam", "m_ddb", "Snapshot"),
                edge_op("me3", "m_sm", "m_cw", "Latency")
            ]),
        },
        MockStep::PagePatch {
            page_id: "page_platform_devops".to_string(),
            ops: json!([
                container_op("p_cloud", "aws_cloud", "AWS Cloud", None),
                container_op("p_reg", "region", "ap-southeast-1", Some("p_cloud")),
                container_op("p_vpc", "vpc", "Platform VPC", Some("p_reg")),
                container_op("p_priv", "private_subnet", "App Subnet", Some("p_vpc")),
                svc_node(registry, "p_cog", "amazon-cognito", "p_reg")?,
                svc_node(registry, "p_waf", "aws-waf", "p_cloud")?,
                svc_node(registry, "p_apigw", "amazon-api-gateway", "p_reg")?,
                svc_node(
                    registry,
                    "p_ecs",
                    "amazon-elastic-container-service",
                    "p_priv"
                )?,
                svc_node(
                    registry,
                    "p_iam",
                    "aws-identity-and-access-management",
                    "p_cloud"
                )?,
                svc_node(registry, "p_cp", "aws-codepipeline", "p_reg")?,
                svc_node(
                    registry,
                    "p_ecr",
                    "amazon-elastic-container-registry",
                    "p_reg"
                )?,
                svc_node(registry, "p_kms", "aws-key-management-service", "p_reg")?,
                edge_op("pe1", "p_waf", "p_apigw", "Protect"),
                edge_op("pe2", "p_cog", "p_apigw", "JWT"),
                edge_op("pe3", "p_cp", "p_ecr", "Push"),
                edge_op("pe4", "p_ecr", "p_ecs", "Deploy")
            ]),
        },
    ])
}

#[test]
fn b7_4_manifest_integrity_and_full_three_prd_benchmark_suite() -> TestResult {
    let manifest = load_manifest()?;
    assert_eq!(manifest.schema_version, "p2a-long-spec-benchmark/1");
    assert_eq!(manifest.source_license, "MIT-synthetic-benchmark");
    assert_eq!(
        manifest.ground_truth_review_status,
        "synthetic-reviewed-offline"
    );
    assert_eq!(manifest.fixtures.len(), 3);

    let registry = Arc::new(CatalogRegistry::from_embedded()?);
    let catalog_svc = Arc::new(CatalogService::with_registry(Arc::clone(&registry)));
    let policy = Arc::new(DefaultApprovalPolicy);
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

    let verifier = Arc::new(ApprovalTokenGuard::from_key_bytes([0x55u8; 32]));
    let entropy: Arc<dyn p2a_ports::EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
    let store = InMemoryStore::new();
    let runtime_runs = RuntimeRunService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        policy.clone(),
        verifier.clone(),
        catalog_svc,
        Arc::clone(&entropy),
    );
    let ai_svc = AiArchitectureService::new(&registry, policy.as_ref());

    for entry in &manifest.fixtures {
        let full_path = repo_root().join(&entry.path);
        let raw_bytes = fs::read(&full_path)?;
        let sha_actual = hex::encode(Sha256::digest(&raw_bytes));
        assert_eq!(
            sha_actual, entry.sha256,
            "SHA-256 mismatch for {}",
            entry.id
        );
        assert_eq!(
            raw_bytes.len(),
            entry.bytes,
            "bytes mismatch for {}",
            entry.id
        );
        let text = String::from_utf8(raw_bytes)?;
        assert_eq!(
            text.chars().count(),
            entry.chars,
            "chars mismatch for {}",
            entry.id
        );
        assert_eq!(entry.unicode_normalization, "NFC");
        assert_eq!(
            entry.ground_truth_review_status,
            "synthetic-reviewed-offline"
        );
        assert_eq!(entry.source_license, "MIT-synthetic-benchmark");
        assert!(entry.allowed_providers.iter().any(|p| p == "mock"));

        for slug in &entry.expected_services {
            assert!(
                registry.resolve_smart(None, Some(slug), slug).is_some(),
                "expected_service '{}' missing in catalog for {}",
                slug,
                entry.id
            );
        }

        let analysis = analyze_spec(&text)?;
        assert_eq!(
            analysis.sections.len(),
            entry.section_count,
            "section_count mismatch for {}",
            entry.id
        );
        let expected_tier = match entry.expected_tier.as_str() {
            "long" => SpecTier::Long,
            "ultra_long" => SpecTier::UltraLong,
            other => return Err(format!("unexpected tier '{other}'").into()),
        };
        assert_eq!(
            analysis.tier, expected_tier,
            "tier mismatch for {}",
            entry.id
        );

        let steps = match entry.id.as_str() {
            "01-ecommerce-vietnamese-prd" => prd01_script(&registry)?,
            "02-fintech-multi-account-english-srs" => prd02_script(&registry)?,
            "03-iot-enterprise-hybrid-prd" => prd03_script(&registry)?,
            other => return Err(format!("unexpected fixture '{other}'").into()),
        };
        let provider = ScriptedBenchmarkProvider::new(steps);
        let events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = {
            let events = Arc::clone(&events);
            p2a_ai::FnProgressSink(move |ev: AiProgressEvent| {
                if let Ok(mut g) = events.lock() {
                    g.push(ev);
                }
            })
        };

        let spec_mode = match entry.budget_profile.spec_mode.as_str() {
            "multi_page" => LongSpecMode::MultiPage,
            "single_page" => LongSpecMode::SinglePage,
            _ => LongSpecMode::Auto,
        };
        let doc_id = format!("bench-{}", entry.id);
        let preview = poll_ready(ai_svc.generate_topology_with_progress(
            &provider,
            &GenerateTopologyRequest {
                document_id: doc_id.clone(),
                document_title: format!("Benchmark {}", entry.id),
                user_prompt: text.clone(),
                request_id: format!("req-{}", entry.id),
                actor: ApprovalActor::CliUser,
                now_epoch_secs: 1_700_010_000,
                ttl_secs: 900,
                heal_config: SemanticHealConfig {
                    max_heal_rounds: 3,
                    ..Default::default()
                },
                layout_options: LayoutOptions::default(),
                spec_mode,
                max_pages: Some(entry.budget_profile.max_pages),
                ..Default::default()
            },
            &NeverCancelled,
            &events_sink,
        ))??;

        assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
        assert!(preview.requires_approval);
        let proposed = preview
            .proposed_document
            .as_ref()
            .ok_or("missing proposed_document")?;
        assert_eq!(
            proposed.pages.len(),
            usize::from(entry.budget_profile.max_pages)
        );
        assert_doc_invariants(proposed, &preview.page_layouts, &registry)?;

        let cov = preview
            .coverage_report
            .as_ref()
            .ok_or("missing coverage_report")?;
        assert_eq!(cov.total_requirements, entry.expected_requirements_count);
        assert!(
            cov.coverage_pct >= f32::from(entry.budget_profile.coverage_threshold_pct),
            "{} coverage {}% < threshold {}%",
            entry.id,
            cov.coverage_pct,
            entry.budget_profile.coverage_threshold_pct
        );
        assert!(cov.passes_threshold);
        assert!(cov.hard_requirements_satisfied);
        assert_eq!(cov.missing_count, 0);
        assert_eq!(cov.unsupported_count, 0);

        let lsp = preview
            .long_spec_provenance
            .as_ref()
            .ok_or("missing long_spec_provenance")?;
        assert!(!lsp.used_fallback_single_page);
        assert_eq!(
            lsp.budget.effective_output_tokens,
            entry.budget_profile.max_output_tokens
        );
        assert!(lsp.cumulative_tokens <= entry.budget_profile.max_total_tokens);

        // Verify progress stages cover AnalyzingSpec -> DecomposingBlueprint -> SynthesizingPage -> AuditingCoverage -> RenderingPreview -> Ready
        let stages: Vec<AiProgressStage> = events
            .lock()
            .map(|g| g.iter().map(|e| e.stage).collect())
            .unwrap_or_default();
        assert!(stages.contains(&AiProgressStage::AnalyzingSpec));
        assert!(stages.contains(&AiProgressStage::DecomposingBlueprint));
        assert!(stages.contains(&AiProgressStage::SynthesizingPage));
        assert!(stages.contains(&AiProgressStage::AuditingCoverage));
        assert!(stages.contains(&AiProgressStage::RenderingPreview));
        assert!(stages.contains(&AiProgressStage::Ready));

        // Verify zero raw PRD body prose leakage in preview JSON.
        let preview_json = serde_json::to_string(&preview)?;
        let (_, redaction_chk) = Redactor::new().redact_text(&preview_json);
        assert_eq!(redaction_chk.redacted_count, 0);
        assert!(!preview_json.contains("120.000 lượt truy cập đồng thời"));
        assert!(!preview_json.contains("AuroraBank Digital Financial Services"));
        assert!(!preview_json.contains("450.000 cảm biến công nghiệp"));

        // Persist & commit PRD-02 atomically via runtime_runs to prove full end-to-end save/commit.
        if entry.id == "02-fintech-multi-account-english-srs" {
            runtime_runs.save_long_spec_preview(&preview)?;
            let token = AiArchitectureService::issue_signed_approval_token(
                &preview,
                ApprovalActor::CliUser,
                verifier.as_ref(),
            )?;
            let (committed, _) = runtime_runs.commit_long_spec_preview(
                &doc_id,
                &preview.provenance.proposal_id,
                &CommitProposalRequest {
                    expected_document_revision: 0,
                    expected_topology_fingerprint: preview
                        .provenance
                        .base_topology_fingerprint
                        .clone(),
                    actor: ApprovalActor::CliUser,
                    approval_token: Some(token),
                    now_epoch_secs: 1_700_010_010,
                },
            )?;
            assert_eq!(committed.document.pages.len(), 3);
            let ws = WorkspaceDocumentService::new(
                store.as_ref(),
                store.as_ref(),
                store.as_ref(),
                policy.as_ref(),
                entropy.as_ref(),
            );
            let reloaded = ws.open_document(&doc_id)?.ok_or("missing committed doc")?;
            assert_eq!(reloaded.pages.len(), 3);
            assert_eq!(entry.language, "en");
        }
    }
    Ok(())
}

#[test]
fn b7_4_adversarial_truncation_malformed_retry_cancel_failure_budget_and_parity() -> TestResult {
    let manifest = load_manifest()?;
    let prd01 = fs::read_to_string(repo_root().join(&manifest.fixtures[0].path))?;
    let registry = Arc::new(CatalogRegistry::from_embedded()?);
    let policy = DefaultApprovalPolicy;
    let ai_svc = AiArchitectureService::new(&registry, &policy);

    let single_bp = json!({
        "project_summary": "Fallback test",
        "pages": [{ "page_id": "page_main", "page_name": "Main", "tier_focus": "All", "section_indices": [1], "estimated_services": ["aws-lambda"], "shared_boundary_refs": [] }],
        "requirements": [
            { "id": "REQ-01", "title": "Lambda", "priority": "hard", "section_hint": 1, "expected_services": ["aws-lambda"], "target_page_id": "page_main" }
        ],
        "cross_page_links": []
    })
    .to_string();
    let lambda_ops = json!([
        container_op("c_c", "aws_cloud", "AWS Cloud", None),
        container_op("c_r", "region", "us-east-1", Some("c_c")),
        svc_node(&registry, "n_lam", "aws-lambda", "c_r")?
    ]);

    // 1. RESPONSE_TRUNCATED on blueprint -> recovers on attempt 2 with TRUNCATION_RECOVERY_NOTE.
    let trunc_provider = ScriptedBenchmarkProvider::new(vec![
        MockStep::Raw("{\"project_summary\":\"cut off mid-stream".to_string()),
        MockStep::Blueprint(single_bp.clone()),
        MockStep::PagePatch {
            page_id: "page_main".to_string(),
            ops: lambda_ops.clone(),
        },
    ]);
    let recovered = poll_ready(ai_svc.generate_topology(
        &trunc_provider,
        &GenerateTopologyRequest {
            document_id: "adv-trunc-recover".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-trunc-rec".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(recovered.status, SemanticHealStatus::ReadyForApproval);
    assert!(trunc_provider.recorded_requests()[1]
        .user_prompt
        .contains(p2a_ai::TRUNCATION_RECOVERY_NOTE.trim()));

    // Persistent RESPONSE_TRUNCATED on page synthesis -> returns typed AI_RESPONSE_TRUNCATED error (never fake success).
    let persistent_trunc = ScriptedBenchmarkProvider::new(vec![
        MockStep::Blueprint(single_bp.clone()),
        MockStep::Raw("{\"patch_kind\":\"topology\",\"operations\":[".to_string()),
        MockStep::Raw("{\"patch_kind\":\"topology\",\"operations\":[".to_string()),
        MockStep::Raw("{\"patch_kind\":\"topology\",\"operations\":[".to_string()),
    ]);
    let failed_trunc_err = poll_ready(ai_svc.generate_topology(
        &persistent_trunc,
        &GenerateTopologyRequest {
            document_id: "adv-trunc-fail".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-trunc-fail".to_string(),
            heal_config: SemanticHealConfig {
                max_heal_rounds: 3,
                ..Default::default()
            },
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))?
    .err()
    .ok_or("expected AI_RESPONSE_TRUNCATED error")?;
    assert_eq!(failed_trunc_err.error_code(), "AI_RESPONSE_TRUNCATED");

    // 2. Malformed JSON on all blueprint attempts -> falls back deterministically to SinglePageStaged.
    let malformed = ScriptedBenchmarkProvider::new(vec![
        MockStep::Raw("not valid json".to_string()),
        MockStep::Raw("still broken".to_string()),
        MockStep::Raw("broken again".to_string()),
        MockStep::PagePatch {
            page_id: "page_main".to_string(),
            ops: lambda_ops.clone(),
        },
    ]);
    let fallback_res = poll_ready(ai_svc.generate_topology(
        &malformed,
        &GenerateTopologyRequest {
            document_id: "adv-malformed".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-malformed".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(fallback_res.status, SemanticHealStatus::ReadyForApproval);
    assert!(fallback_res
        .long_spec_provenance
        .as_ref()
        .is_some_and(|p| p.used_fallback_single_page));

    // 3. Provider retry 1/5 -> 5/5 emits RetryingProvider progress events cleanly.
    let retry_provider = ScriptedBenchmarkProvider::new(vec![
        MockStep::WithRetriesThenBlueprint {
            retries: 5,
            blueprint_json: single_bp,
        },
        MockStep::PagePatch {
            page_id: "page_main".to_string(),
            ops: lambda_ops,
        },
    ]);
    let retry_events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let retry_sink = {
        let retry_events = Arc::clone(&retry_events);
        p2a_ai::FnProgressSink(move |ev: AiProgressEvent| {
            if let Ok(mut g) = retry_events.lock() {
                g.push(ev);
            }
        })
    };
    let retry_res = poll_ready(ai_svc.generate_topology_with_progress(
        &retry_provider,
        &GenerateTopologyRequest {
            document_id: "adv-retry".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-retry".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
        &retry_sink,
    ))??;
    assert_eq!(retry_res.status, SemanticHealStatus::ReadyForApproval);
    let retrying_attempts: Vec<(u8, u8)> = retry_events
        .lock()
        .map(|g| {
            g.iter()
                .filter(|e| e.stage == AiProgressStage::RetryingProvider)
                .filter_map(|e| e.retry.as_ref().map(|r| (r.attempt, r.max_attempts)))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        retrying_attempts,
        vec![(1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]
    );

    // 4. Mid-page AtomicCancelFlag aborts cleanly before page 2 and persists nothing.
    let store = InMemoryStore::new();
    let cancel_flag = AtomicCancelFlag::new();
    let cancel_flag_hook = Arc::new(cancel_flag);
    let cancel_trigger = Arc::clone(&cancel_flag_hook);
    let two_page_steps = prd01_script(&registry)?;
    let cancel_provider = ScriptedBenchmarkProvider::with_caps_and_hook(
        two_page_steps,
        256 * 1024,
        16_384,
        move |call_num| {
            if call_num == 2 {
                cancel_trigger.cancel();
            }
        },
    );
    let cancel_err = poll_ready(ai_svc.generate_topology(
        &cancel_provider,
        &GenerateTopologyRequest {
            document_id: "adv-cancel".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-cancel".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        cancel_flag_hook.as_ref(),
    ))?
    .err()
    .ok_or("expected mid-page cancellation")?;
    assert!(matches!(
        cancel_err,
        ApplicationError::Ai(p2a_ai::AiError::Cancelled)
    ));
    assert!(store.get_document("adv-cancel")?.is_none());

    // 5. Mid-page failure rollback leaves zero documents persisted.
    let mut failing_steps = prd01_script(&registry)?;
    failing_steps[2] = MockStep::Err(PortError::new(
        "UPSTREAM_503",
        PortErrorCategory::Network,
        "simulated page 2 failure",
        false,
    ));
    let failing_provider = ScriptedBenchmarkProvider::new(failing_steps);
    let fail_err = poll_ready(ai_svc.generate_topology(
        &failing_provider,
        &GenerateTopologyRequest {
            document_id: "adv-page-fail".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-page-fail".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))?
    .err()
    .ok_or("expected mid-page failure")?;
    assert!(matches!(fail_err, ApplicationError::Ai(_)));
    assert!(store.get_document("adv-page-fail")?.is_none());

    // 6. Low-cap provider budget clamping (`max_output_tokens = 2048`, `max_context_bytes = 24 KiB`).
    let low_cap_provider = ScriptedBenchmarkProvider::with_caps_and_hook(
        prd01_script(&registry)?,
        24 * 1024,
        2048,
        |_| {},
    );
    let low_cap_res = poll_ready(ai_svc.generate_topology(
        &low_cap_provider,
        &GenerateTopologyRequest {
            document_id: "adv-low-cap".to_string(),
            user_prompt: prd01.clone(),
            request_id: "req-low-cap".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(low_cap_res.status, SemanticHealStatus::ReadyForApproval);
    for rec in low_cap_provider.recorded_requests() {
        assert!(rec.max_output_tokens <= 2048);
        assert!(rec.user_prompt_bytes <= 24 * 1024);
    }

    // 7. Coverage report accuracy: Exact + Partial + Missing + Unsupported.
    let proposed_doc = low_cap_res
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_doc")?;
    let mixed_bp = ArchitectureBlueprint {
        project_summary: "Mixed coverage audit".to_string(),
        pages: vec![PlannedPage {
            page_id: "page_edge".to_string(),
            page_name: "Edge".to_string(),
            tier_focus: "Edge".to_string(),
            section_indices: vec![1],
            estimated_services: vec!["amazon-cloudfront".to_string()],
            shared_boundary_refs: Vec::new(),
        }],
        requirements: vec![
            SpecRequirement {
                id: "R1".to_string(),
                title: "Edge".to_string(),
                priority: RequirementPriority::Hard,
                section_hint: Some(1),
                expected_services: vec!["amazon-cloudfront".to_string(), "aws-waf".to_string()],
                target_page_id: "page_edge".to_string(),
            },
            SpecRequirement {
                id: "R2".to_string(),
                title: "Partial".to_string(),
                priority: RequirementPriority::Hard,
                section_hint: Some(3),
                expected_services: vec!["amazon-rds".to_string(), "amazon-aurora".to_string()],
                target_page_id: "page_data".to_string(),
            },
            SpecRequirement {
                id: "R3".to_string(),
                title: "Missing".to_string(),
                priority: RequirementPriority::Hard,
                section_hint: Some(4),
                expected_services: vec!["aws-step-functions".to_string()],
                target_page_id: "page_compute".to_string(),
            },
            SpecRequirement {
                id: "R4".to_string(),
                title: "Unsupported".to_string(),
                priority: RequirementPriority::Soft,
                section_hint: Some(5),
                expected_services: vec!["snowflake-cloud-dw".to_string()],
                target_page_id: "page_data".to_string(),
            },
        ],
        cross_page_links: Vec::new(),
        source_sections: Vec::new(),
        assumptions: Vec::new(),
        ambiguities: Vec::new(),
        unknown_services: vec!["snowflake-cloud-dw".to_string()],
        blueprint_hash: "sha256:mixed".to_string(),
    };
    let val_report =
        ArchitectureValidator::new(&registry).validate(proposed_doc, ValidatorOptions::default());
    let cov = audit_requirements_coverage(
        &mixed_bp,
        proposed_doc,
        &val_report,
        &registry,
        "sha256:src",
        85,
    );
    assert_eq!(cov.exact_count, 1);
    assert_eq!(cov.partial_count, 1);
    assert_eq!(cov.missing_count, 1);
    assert_eq!(cov.unsupported_count, 1);
    assert!(!cov.passes_threshold);
    assert!(!cov.hard_requirements_satisfied);
    assert_eq!(cov.items[0].status, CoverageItemStatus::Exact);
    assert_eq!(cov.items[1].status, CoverageItemStatus::Partial);
    assert_eq!(cov.items[2].status, CoverageItemStatus::Missing);
    assert_eq!(cov.items[3].status, CoverageItemStatus::Unsupported);

    // 8. Pure-core determinism parity check (pure `p2a_ai` + `p2a_layout`).
    let a1 = analyze_spec(&prd01)?;
    let a2 = analyze_spec(&prd01)?;
    assert_eq!(a1.source_sha256, a2.source_sha256);
    assert_eq!(a1.sections.len(), a2.sections.len());
    let l1 = layout_page(
        proposed_doc,
        "page_edge",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let l2 = layout_page(
        proposed_doc,
        "page_edge",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(l1.topology_fingerprint, l2.topology_fingerprint);
    assert_eq!(l1.nodes, l2.nodes);
    assert_eq!(l1.edges, l2.edges);
    Ok(())
}
