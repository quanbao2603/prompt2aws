//! End-to-end pure core tests for `Wave B7-2` Multi-Page `AiArchitectureService`
//! preview, `runtime_runs` persistence (`long_spec_preview`), bounded chat digest (`B7-C07`),
//! and atomic multi-page commit (`p2a-application`).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{LongSpecMode, SemanticHealStatus};
use p2a_application::{
    summarize_prompt_for_chat, AiArchitectureService, ApplicationError, CatalogService,
    CommitHumanApprovedProposalRequest, CommitProposalRequest, CreateRestoreRequestProposal,
    DecideProposalCasRequest, DefaultApprovalPolicy, GenerateTopologyRequest, McpProposalDecision,
    McpProposalDecisionOutcome, RuntimeRunService, WorkspaceDocumentService,
    MAX_BOUNDED_CHAT_EXCERPT_BYTES,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
    ApprovalActor, AtomicCancelFlag, AuditEventRecord, AuditLogPort, BoxFuture, CancellationCheck,
    DocumentRepository, DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot,
    DocumentVersionSummary, EntropySourcePort, NetworkState, NeverCancelled, PortError,
    PortErrorCategory, ProposalRecord, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord,
    RuntimeRunRepository, RuntimeRunSyncSummary, TokenUsage, VersionRepository,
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
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
};
use p2a_security_core::ApprovalTokenGuard;
use serde_json::json;

type TestResult = Result<(), Box<dyn std::error::Error>>;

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
    proposals: Mutex<BTreeMap<String, ProposalRecord>>,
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
        run_cas: Option<RunCasSpec<'_>>,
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
        run_cas: Option<RunCasSpec<'_>>,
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

    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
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
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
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

fn copy_fp_patch(page_id: &str, prompt: &str, ops: serde_json::Value) -> String {
    let fp = prompt
        .split("\"base_topology_fingerprint\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("sha256:missing");
    json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": fp,
        "summary": format!("Synthesize {page_id}"),
        "source": { "actor": "ai", "request_id": "req-b7-2" },
        "operations": ops
    })
    .to_string()
}

struct ThreePageMockProvider {
    calls: Mutex<usize>,
    fail_on_call: Option<usize>,
}

impl ThreePageMockProvider {
    fn new(fail_on_call: Option<usize>) -> Self {
        Self {
            calls: Mutex::new(0),
            fail_on_call,
        }
    }
}

impl AiProviderPort for ThreePageMockProvider {
    fn provider_id(&self) -> &str {
        "b7-2-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "b7-2-mock".to_string(),
            model_id: "mock-b7-2".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        let bp = json!({
            "project_summary": "3-tier commerce platform",
            "pages": [
                { "page_id": "page_edge", "page_name": "Edge", "tier_focus": "CDN/WAF", "section_indices": [0], "estimated_services": ["cloudfront", "waf"], "shared_boundary_refs": ["edge->app"] },
                { "page_id": "page_app", "page_name": "App", "tier_focus": "Compute", "section_indices": [1], "estimated_services": ["alb", "ecs"], "shared_boundary_refs": ["app->data"] },
                { "page_id": "page_data", "page_name": "Data", "tier_focus": "Storage", "section_indices": [2], "estimated_services": ["rds", "s3"], "shared_boundary_refs": [] }
            ],
            "requirements": [
                { "id": "REQ-01", "title": "CDN & WAF", "priority": "hard", "section_hint": 0, "expected_services": ["cloudfront", "waf"], "target_page_id": "page_edge" },
                { "id": "REQ-02", "title": "Load Balanced ECS", "priority": "hard", "section_hint": 1, "expected_services": ["alb", "ecs"], "target_page_id": "page_app" },
                { "id": "REQ-03", "title": "Relational DB & S3", "priority": "hard", "section_hint": 2, "expected_services": ["rds", "s3"], "target_page_id": "page_data" }
            ],
            "cross_page_links": []
        })
        .to_string();

        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let idx = {
                let mut g = self.calls.lock().map_err(|_| PortError::conflict("lock"))?;
                *g += 1;
                *g
            };
            if self.fail_on_call == Some(idx) {
                return Err(PortError::new(
                    "NET_ERR",
                    PortErrorCategory::Network,
                    "simulated mid-page provider failure",
                    false,
                ));
            }
            let content = match idx {
                1 => bp,
                2 => copy_fp_patch(
                    "page_edge",
                    &request.user_prompt,
                    json!([
                        { "op": "add_container", "container": { "id": "aws_edge", "kind": "aws_cloud", "label": "AWS Cloud" } },
                        { "op": "add_node", "node": { "id": "cf_1", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_edge" } },
                        { "op": "add_node", "node": { "id": "waf_1", "kind": "service", "label": "AWS WAF", "parent": "aws_edge" } }
                    ]),
                ),
                3 => copy_fp_patch(
                    "page_app",
                    &request.user_prompt,
                    json!([
                        { "op": "add_container", "container": { "id": "aws_app", "kind": "aws_cloud", "label": "AWS Cloud" } },
                        { "op": "add_node", "node": { "id": "alb_1", "kind": "service", "label": "Application Load Balancer", "parent": "aws_app" } },
                        { "op": "add_node", "node": { "id": "ecs_1", "kind": "service", "label": "Amazon ECS", "parent": "aws_app" } }
                    ]),
                ),
                _ => copy_fp_patch(
                    "page_data",
                    &request.user_prompt,
                    json!([
                        { "op": "add_container", "container": { "id": "aws_data", "kind": "aws_cloud", "label": "AWS Cloud" } },
                        { "op": "add_node", "node": { "id": "s3_1", "kind": "service", "label": "Amazon S3", "parent": "aws_data" } }
                    ]),
                ),
            };
            Ok(AiCompletionResponse {
                provider_id: "b7-2-mock".to_string(),
                model_id: "mock-b7-2".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(80),
                    total_tokens: Some(200),
                },
            })
        })
    }
}

fn three_page_prd() -> String {
    format!(
        "# 1. Edge Layer\n{}\n\n# 2. App Tier\n{}\n\n# 3. Data Tier\n{}",
        "Use CloudFront and WAF at the edge. ".repeat(30),
        "Use ALB and ECS Fargate for stateless API services. ".repeat(30),
        "Use Amazon RDS PostgreSQL and S3 for persistence. ".repeat(30),
    )
}

#[test]
fn multi_page_preview_persists_runtime_run_and_commits_atomically() -> TestResult {
    let registry = Arc::new(CatalogRegistry::from_embedded()?);
    let catalog_svc = Arc::new(CatalogService::with_registry(Arc::clone(&registry)));
    let policy = Arc::new(DefaultApprovalPolicy);
    let verifier = Arc::new(ApprovalTokenGuard::from_key_bytes([0x11u8; 32]));
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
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
    let provider = ThreePageMockProvider::new(None);
    let prd = three_page_prd();

    let preview = poll_ready(ai_svc.generate_topology(
        &provider,
        &GenerateTopologyRequest {
            document_id: "b72-multi-doc".to_string(),
            document_title: "Multi Page Doc".to_string(),
            user_prompt: prd,
            request_id: "req-b72-multi".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 900,
            spec_mode: LongSpecMode::MultiPage,
            max_pages: Some(99), // Clamped cleanly to 1..=4
            ..Default::default()
        },
        &NeverCancelled,
    ))??;

    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    assert!(preview.requires_approval);
    assert_eq!(preview.page_layouts.len(), 3);
    assert!(preview.layout_preview.is_some());
    assert!(preview.blueprint.is_some());
    assert!(preview.coverage_report.is_some());
    assert!(preview.long_spec_provenance.is_some());
    let proposed = preview
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    assert_eq!(proposed.pages.len(), 3);

    // Persist in runtime_runs & reload; verify expiry enforcement.
    runtime_runs.save_long_spec_preview(&preview)?;
    let expired_err = runtime_runs
        .load_long_spec_preview(
            &preview.provenance.proposal_id,
            "b72-multi-doc",
            1_700_000_901,
        )
        .err()
        .ok_or("expected PROPOSAL_EXPIRED")?;
    assert_eq!(expired_err.error_code(), "PROPOSAL_EXPIRED");

    // Sign approval token & commit atomically via runtime_runs.
    let token = AiArchitectureService::issue_signed_approval_token(
        &preview,
        ApprovalActor::WebUser,
        verifier.as_ref(),
    )?;
    let (committed, _ver) = runtime_runs.commit_long_spec_preview(
        "b72-multi-doc",
        &preview.provenance.proposal_id,
        &CommitProposalRequest {
            expected_document_revision: 0,
            expected_topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            actor: ApprovalActor::WebUser,
            approval_token: Some(token),
            now_epoch_secs: 1_700_000_010,
        },
    )?;
    assert_eq!(committed.document.document_revision, 1);
    assert_eq!(committed.document.pages.len(), 3);

    let ws = WorkspaceDocumentService::new(
        store.as_ref(),
        store.as_ref(),
        store.as_ref(),
        policy.as_ref(),
        entropy.as_ref(),
    );
    let reloaded = ws.open_document("b72-multi-doc")?.ok_or("missing doc")?;
    assert_eq!(reloaded.pages.len(), 3);
    assert_eq!(reloaded.document_revision, 1);
    Ok(())
}

#[test]
fn mid_page_failure_short_fast_path_and_bounded_chat_digest() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let ai_svc = AiArchitectureService::new(&registry, &policy);
    let store = InMemoryStore::new();

    // 1. Mid-page provider failure (call 3 = page 2/3) leaves zero documents persisted.
    let failing = ThreePageMockProvider::new(Some(3));
    let err = poll_ready(ai_svc.generate_topology(
        &failing,
        &GenerateTopologyRequest {
            document_id: "b72-fail-doc".to_string(),
            user_prompt: three_page_prd(),
            request_id: "req-fail".to_string(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &NeverCancelled,
    ))?
    .err()
    .ok_or("expected mid-page provider failure")?;
    assert!(matches!(err, ApplicationError::Ai(_)));
    assert!(store.get_document("b72-fail-doc")?.is_none());

    // 2. LongMode::Standard on Long PRD rejects via MODE_BUDGET_EXCEEDED.
    let mode_err = poll_ready(ai_svc.generate_topology(
        &ThreePageMockProvider::new(None),
        &GenerateTopologyRequest {
            document_id: "b72-mode-err".to_string(),
            user_prompt: three_page_prd(),
            spec_mode: LongSpecMode::Standard,
            ..Default::default()
        },
        &NeverCancelled,
    ))?
    .err()
    .ok_or("expected MODE_BUDGET_EXCEEDED")?;
    assert_eq!(mode_err.error_code(), "AI_MODE_BUDGET_EXCEEDED");

    // 3. Bounded chat digest: 25 KB PRD with secret -> digest + <= 2048 byte redacted excerpt.
    let huge_prd = format!(
        "Secret sk-prd-secret-1234567890abcd\n{}",
        "Use ALB and ECS Fargate. ".repeat(1000)
    );
    let summary = summarize_prompt_for_chat(&huge_prd);
    assert!(summary.was_truncated);
    assert!(summary.prompt_source_digest.starts_with("sha256:"));
    assert!(summary.summary_excerpt_redacted.len() <= MAX_BOUNDED_CHAT_EXCERPT_BYTES);
    assert!(!summary
        .summary_excerpt_redacted
        .contains("sk-prd-secret-1234567890abcd"));

    // Also verify cancellation aborts cleanly and leaves DB untouched.
    let cancel_flag = AtomicCancelFlag::new();
    cancel_flag.cancel();
    let cancelled_err = poll_ready(ai_svc.generate_topology(
        &ThreePageMockProvider::new(None),
        &GenerateTopologyRequest {
            document_id: "b72-cancel-doc".to_string(),
            user_prompt: three_page_prd(),
            spec_mode: LongSpecMode::MultiPage,
            ..Default::default()
        },
        &cancel_flag,
    ))?
    .err()
    .ok_or("expected cancellation")?;
    assert!(matches!(cancelled_err, ApplicationError::Ai(_)));
    assert!(store.get_document("b72-cancel-doc")?.is_none());

    // 4. Short prompt uses Fast Path (blueprint = None, 1 page_layout).
    struct ShortMock;
    impl AiProviderPort for ShortMock {
        fn provider_id(&self) -> &str {
            "short-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "short-mock".to_string(),
                model_id: "m1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 64 * 1024,
                max_output_tokens: 4096,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete_structured<'a>(
            &'a self,
            request: AiCompletionRequest,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                Ok(AiCompletionResponse {
                    provider_id: "short-mock".to_string(),
                    model_id: "m1".to_string(),
                    request_id: request.request_id,
                    content: copy_fp_patch(
                        "page_main",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_c", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "s3_x", "kind": "service", "label": "S3", "parent": "aws_c" } }
                        ]),
                    ),
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let fast = poll_ready(ai_svc.generate_topology(
        &ShortMock,
        &GenerateTopologyRequest {
            document_id: "b72-short".to_string(),
            user_prompt: "Create an S3 bucket in AWS Cloud".to_string(),
            request_id: "req-short".to_string(),
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(fast.status, SemanticHealStatus::ReadyForApproval);
    assert!(fast.blueprint.is_none());
    assert!(fast.coverage_report.is_none());
    assert_eq!(fast.page_layouts.len(), 1);
    Ok(())
}

#[test]
fn mcp_long_spec_and_restore_mark_approved_preserve_proposer_actor_binding() -> TestResult {
    struct V6Wrap {
        inner: Arc<InMemoryStore>,
        proposals: Mutex<BTreeMap<String, ProposalRecord>>,
    }
    impl V6Wrap {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                inner: InMemoryStore::new(),
                proposals: Mutex::new(BTreeMap::new()),
            })
        }
    }
    impl DocumentRepository for V6Wrap {
        fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
            self.inner.get_document(id)
        }
        fn save_document(
            &self,
            expected_revision: Option<u64>,
            doc: &ArchitectureDocument,
            updated_at_epoch_secs: u64,
        ) -> Result<DocumentSummary, PortError> {
            self.inner
                .save_document(expected_revision, doc, updated_at_epoch_secs)
        }
        fn commit_document_change_atomic(
            &self,
            doc: &ArchitectureDocument,
            expected_rev: Option<u64>,
            version_snapshot: Option<&DocumentVersionRecord>,
            audit_event: Option<&AuditEventRecord>,
            run_cas: Option<(&str, &str, &str, u64)>,
        ) -> Result<DocumentSummary, PortError> {
            self.inner.commit_document_change_atomic(
                doc,
                expected_rev,
                version_snapshot,
                audit_event,
                run_cas,
            )
        }
        fn commit_document_change_with_cas_v6(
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
                rec.document_id = Some(doc.meta.id.clone());
                rec.is_pre_document_draft = false;
            }
            self.inner.commit_document_change_atomic(
                doc,
                expected_rev,
                version_snapshot,
                audit_event,
                None,
            )
        }
        fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
            self.inner.list_documents()
        }
        fn delete_document(&self, expected_revision: u64, id: &str) -> Result<(), PortError> {
            self.inner.delete_document(expected_revision, id)
        }
        fn delete_document_with_receipt_atomic(
            &self,
            expected_revision: u64,
            id: &str,
            audit_event: &AuditEventRecord,
            run_cas: Option<RunCasSpec<'_>>,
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
            self.inner.delete_document_with_receipt_atomic(
                expected_revision,
                id,
                audit_event,
                None,
                receipt,
            )
        }
        fn apply_history_cursor_transition_atomic(
            &self,
            doc: &ArchitectureDocument,
            expected_rev: u64,
            next_cursor: &p2a_ports::DocumentHistoryCursor,
            audit_event: &AuditEventRecord,
            now_epoch_secs: u64,
        ) -> Result<DocumentSummary, PortError> {
            self.inner.apply_history_cursor_transition_atomic(
                doc,
                expected_rev,
                next_cursor,
                audit_event,
                now_epoch_secs,
            )
        }
    }
    impl VersionRepository for V6Wrap {
        fn create_version(
            &self,
            doc: &ArchitectureDocument,
            parent_version_id: Option<&str>,
            actor: &str,
            summary: &str,
            created_at_epoch_secs: u64,
        ) -> Result<DocumentVersionSummary, PortError> {
            self.inner.create_version(
                doc,
                parent_version_id,
                actor,
                summary,
                created_at_epoch_secs,
            )
        }
        fn list_versions(
            &self,
            document_id: &str,
        ) -> Result<Vec<DocumentVersionSummary>, PortError> {
            self.inner.list_versions(document_id)
        }
        fn get_version_snapshot(
            &self,
            document_id: &str,
            version_id: &str,
        ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
            self.inner.get_version_snapshot(document_id, version_id)
        }
        fn get_history_cursor(
            &self,
            document_id: &str,
        ) -> Result<Option<p2a_ports::DocumentHistoryCursor>, PortError> {
            self.inner.get_history_cursor(document_id)
        }
        fn restore_version(
            &self,
            expected_revision: u64,
            version_id: &str,
            document_id: &str,
            actor: &str,
            now_epoch_secs: u64,
        ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
            self.inner.restore_version(
                expected_revision,
                version_id,
                document_id,
                actor,
                now_epoch_secs,
            )
        }
    }
    impl AuditLogPort for V6Wrap {
        fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
            self.inner.record_event(event)
        }
        fn list_events(
            &self,
            document_id: Option<&str>,
            limit: usize,
        ) -> Result<Vec<AuditEventRecord>, PortError> {
            self.inner.list_events(document_id, limit)
        }
    }
    impl RuntimeRunRepository for V6Wrap {
        fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
            self.inner.save_run(run)
        }
        fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
            self.inner.get_run(run_id)
        }
        fn list_runs(
            &self,
            document_id: &str,
            kind: Option<&str>,
            limit: usize,
        ) -> Result<Vec<RuntimeRunRecord>, PortError> {
            self.inner.list_runs(document_id, kind, limit)
        }
        fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
            self.inner.purge_expired_runs(now_epoch_secs)
        }
        fn list_run_sync_summaries(
            &self,
            kind: &str,
            limit: usize,
        ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
            self.inner.list_run_sync_summaries(kind, limit)
        }
        fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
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
                .ok_or_else(|| PortError::not_found("proposal not found"))?;
            if rec.status != update.expected_status
                || rec.state_revision != update.expected_state_revision
            {
                return Err(PortError::conflict("proposal CAS conflict"));
            }
            rec.status = update.new_status.to_string();
            rec.state_revision = rec.state_revision.saturating_add(1);
            if let Some(art) = update.updated_artifact {
                rec.artifact = art.clone();
            }
            rec.updated_at_epoch_secs = Some(update.now_epoch_secs);
            Ok(rec.clone())
        }
        fn query_proposals_paged(
            &self,
            filter: &p2a_ports::ProposalQueryFilter,
        ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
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
            self.inner.get_terminal_receipt(run_id)
        }
        fn purge_expired_with_retention(
            &self,
            now_epoch_secs: u64,
            retention_secs: u64,
        ) -> Result<usize, PortError> {
            self.inner
                .purge_expired_with_retention(now_epoch_secs, retention_secs)
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let policy = Arc::new(DefaultApprovalPolicy);
    let ai_svc = AiArchitectureService::new(&registry, policy.as_ref());
    let store = V6Wrap::new();
    let verifier = Arc::new(ApprovalTokenGuard::from_key_bytes([0x22u8; 32]));
    let entropy: Arc<dyn EntropySourcePort> = Arc::new(DeterministicTestEntropy::new());
    let runtime_runs = RuntimeRunService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        policy.clone(),
        verifier.clone(),
        catalog,
        entropy,
    );

    let now = 1_700_000_000u64;
    let preview = poll_ready(ai_svc.generate_topology(
        &ThreePageMockProvider::new(None),
        &GenerateTopologyRequest {
            document_id: "mcp-long-doc".to_string(),
            user_prompt: three_page_prd(),
            request_id: "req-mcp-long".to_string(),
            now_epoch_secs: now,
            ttl_secs: 900,
            spec_mode: LongSpecMode::MultiPage,
            max_pages: Some(3),
            ..Default::default()
        },
        &NeverCancelled,
    ))??;

    // 1. MCP persists long_spec_preview with proposer_actor = "mcp-agent:claude" (no approval_binding).
    let mcp_actor = ApprovalActor::McpAgent {
        client: "claude".to_string(),
    };
    runtime_runs.save_long_spec_preview_with_actor(&preview, Some(&mcp_actor))?;

    // 2. CLI human reviewer marks approved -> minted token binds to proposer ("mcp-agent:claude").
    let marked = runtime_runs.decide_proposal_cas(
        DecideProposalCasRequest {
            proposal_id: preview.provenance.proposal_id.clone(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "cli-mark-nonce-1".to_string(),
            },
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 5,
        },
        None,
    )?;
    assert!(matches!(
        marked,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));

    // 3. MCP commit_human_approved_proposal by McpAgent("claude") MUST succeed (no actor mismatch).
    let committed =
        runtime_runs.commit_human_approved_proposal(CommitHumanApprovedProposalRequest {
            document_id: "mcp-long-doc".to_string(),
            proposal_id: preview.provenance.proposal_id.clone(),
            expected_document_revision: 0,
            actor: mcp_actor.clone(),
            approval_token_id: None,
            now_epoch_secs: now + 10,
        })?;
    assert_eq!(committed.document.meta.id, "mcp-long-doc");
    let v1_id = committed.version.version_id;

    // 4. mcp_restore_request with proposer = McpAgent("claude") -> mark_approved by WebUser -> approve by WebUser.
    runtime_runs.create_restore_request_proposal(CreateRestoreRequestProposal {
        proposal_id: "prop_restore_mcp_1".to_string(),
        document_id: "mcp-long-doc".to_string(),
        version_id: v1_id,
        expected_revision: 0,
        proposer_actor: mcp_actor,
        approval_binding: None,
        created_at_epoch_secs: now + 15,
        ttl_secs: 600,
    })?;
    let restore_mark = runtime_runs.decide_proposal_cas(
        DecideProposalCasRequest {
            proposal_id: "prop_restore_mcp_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::MarkApproved {
                nonce: "web-mark-nonce-2".to_string(),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 20,
        },
        None,
    )?;
    assert!(matches!(
        restore_mark,
        McpProposalDecisionOutcome::MarkedApproved { .. }
    ));
    let restore_done = runtime_runs.decide_proposal_cas(
        DecideProposalCasRequest {
            proposal_id: "prop_restore_mcp_1".to_string(),
            document_id: None,
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: None,
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(1),
            now_epoch_secs: now + 25,
        },
        None,
    )?;
    assert!(matches!(
        restore_done,
        McpProposalDecisionOutcome::Committed(_)
    ));

    // 5. BUG-1: A second long_spec_preview with base_document_revision == 0 targeting existing
    //    rev-0 document MUST be treated create-only and fail with DOC_ALREADY_EXISTS (never overwrite).
    let mut dup_preview = preview;
    dup_preview.provenance.proposal_id = "prop_long_dup_rev0".to_string();
    dup_preview.provenance.base_document_revision = 0;
    runtime_runs.save_long_spec_preview_with_actor(&dup_preview, Some(&ApprovalActor::WebUser))?;
    let dup_res = runtime_runs.decide_proposal_cas(
        DecideProposalCasRequest {
            proposal_id: "prop_long_dup_rev0".to_string(),
            document_id: None,
            decision: McpProposalDecision::ApproveAndCommit {
                approval_token: None,
                fallback_nonce: Some("nonce-dup-rev0".to_string()),
            },
            reviewer_actor: ApprovalActor::WebUser,
            expected_document_revision: Some(0),
            expected_state_revision: Some(0),
            now_epoch_secs: now + 30,
        },
        None,
    );
    assert!(matches!(
        dup_res,
        Err(ApplicationError::Conflict {
            code: "DOC_ALREADY_EXISTS",
            ..
        })
    ));
    Ok(())
}
