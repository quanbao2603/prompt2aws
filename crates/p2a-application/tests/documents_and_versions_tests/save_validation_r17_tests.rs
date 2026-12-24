//! Acceptance & contract tests for `F-R17-01`: whole-document save validation,
//! `DocumentLimits`, CAS, semantic destructive diff policy, `preview_replace_document` /
//! `commit_replace_document`, `import_or_replace_document`, and `add_page`.

use std::collections::BTreeMap;
use std::sync::Mutex;

use p2a_application::{
    replace_document_proposal_id, ApplicationError, CatalogService, DefaultApprovalPolicy,
    DocumentLifecycleService, ImportOrReplaceDocumentRequest, PageService,
    PreviewReplaceDocumentRequest, SaveDocumentRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalTokenVerifierPort,
    AuditEventRecord, AuditLogPort, DocumentReadPort, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort, EntropySourcePort,
    HistoryCursorPort, PolicyPort, PortError, ProposedAction, VerifyApprovalTokenRequest,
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

struct FailingEntropySource;

impl EntropySourcePort for FailingEntropySource {
    fn fill_bytes(&self, _dest: &mut [u8]) -> Result<(), PortError> {
        Err(PortError::csprng_unavailable("simulated OS CSPRNG failure"))
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        Err(PortError::csprng_unavailable("simulated OS CSPRNG failure"))
    }
}
use p2a_schema::{
    fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, ContainerKind,
    SchemaError, MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct InMemoryRepo {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
}

impl InMemoryRepo {
    fn new() -> Self {
        Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
        }
    }

    fn version_count(&self, doc_id: &str) -> usize {
        self.versions
            .lock()
            .map(|g| g.iter().filter(|v| v.meta.document_id == doc_id).count())
            .unwrap_or(0)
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

impl DocumentReadPort for InMemoryRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        let g = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(g.get(id).cloned())
    }

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
    }
}

impl DocumentWritePort for InMemoryRepo {
    fn commit_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<DocumentSummary, PortError> {
        if run_cas.is_some() {
            return Err(PortError::not_supported("run_cas not configured"));
        }
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .or_else(|| audit_event.map(|e| e.created_at_epoch_secs))
            .unwrap_or(0);
        let summary = self.save_document_inner(expected_rev, doc, ts)?;
        if let Some(ver) = version_snapshot {
            let mut g = self
                .versions
                .lock()
                .map_err(|_| PortError::conflict("lock poisoned"))?;
            let vid = ver
                .version_id
                .clone()
                .unwrap_or_else(|| format!("ver_{}", g.len() + 1));
            g.push(DocumentVersionSnapshot {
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
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        _receipt: &p2a_ports::ProposalTerminalReceipt,
    ) -> Result<(), PortError> {
        if run_cas.is_some() {
            return Err(PortError::not_supported("run_cas not configured"));
        }
        self.delete_document(expected_revision, id)?;
        self.record_event(audit_event)
    }
}

impl HistoryCursorPort for InMemoryRepo {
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

impl VersionSnapshotPort for InMemoryRepo {
    fn create_version(
        &self,
        _doc: &ArchitectureDocument,
        _parent_version_id: Option<&str>,
        _actor: &str,
        _summary: &str,
        _created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        Err(PortError::not_supported("unused"))
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        let g = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(g.iter()
            .rev()
            .filter(|v| v.meta.document_id == document_id)
            .map(|v| v.meta.clone())
            .collect())
    }

    fn get_version_snapshot(
        &self,
        _document_id: &str,
        _version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        Ok(None)
    }
}

impl AuditLogPort for InMemoryRepo {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let mut g = self
            .audits
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        g.push(event.clone());
        Ok(())
    }

    fn list_events(
        &self,
        _document_id: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        Ok(self.audit_events())
    }
}

struct DenyAgentOverwritePolicy;
impl PolicyPort for DenyAgentOverwritePolicy {
    fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        if matches!(
            actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        ) {
            return ApprovalDecision::Denied {
                reason: "policy denied destructive overwrite by agent".to_string(),
            };
        }
        DefaultApprovalPolicy.evaluate_approval(actor, action)
    }
}

fn valid_doc(id: &str) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    Ok(parse_yaml(&format!(
        r#"
schema_version: 1
document_revision: 0
meta:
  id: "{id}"
  title: "R17-A1 Save Test"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - {{ id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }}
        - {{ id: "vpc_1", kind: "vpc", label: "VPC", parent: "aws_cloud" }}
      nodes:
        - id: "api_1"
          kind: "service"
          label: "API Gateway"
          parent: "aws_cloud"
          catalog_ref: {{ catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: "service", slug: "amazon-api-gateway" }}
        - id: "fn_1"
          kind: "service"
          label: "Lambda"
          parent: "vpc_1"
          catalog_ref: {{ catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", slug: "aws-lambda" }}
      edges:
        - {{ id: "e_1", from: "api_1", to: "fn_1", relation: "event_trigger" }}
"#
    ))?)
}

#[test]
fn save_document_enforces_limits_validator_cas_and_destructive_approval() -> TestResult {
    let repo = InMemoryRepo::new();
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let catalog = CatalogRegistry::from_embedded()?;
    let guard = ApprovalTokenGuard::from_key_bytes([0x11u8; 32]);

    // 1. DocumentLimits (>32 pages and >16 KiB edge description) rejected with ZERO side effects.
    let mut too_many_pages = valid_doc("doc_limits")?;
    for i in 2..=34usize {
        let mut p = too_many_pages.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        too_many_pages.pages.push(p);
    }
    let pages_err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: None,
            doc: &too_many_pages,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "too many pages",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_000,
        })
        .err()
        .ok_or("expected >32 pages to be rejected")?;
    assert!(matches!(
        pages_err,
        ApplicationError::Schema(SchemaError::ValidationFailed { .. })
    ));
    assert_eq!(repo.version_count("doc_limits"), 0);
    assert!(repo.audit_events().is_empty());

    let mut huge_edge = valid_doc("doc_limits")?;
    huge_edge.pages[0].topology.edges[0].description =
        Some("x".repeat(MAX_EDGE_DESCRIPTION_BYTES + 1));
    let edge_err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: None,
            doc: &huge_edge,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "huge edge desc",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_001,
        })
        .err()
        .ok_or("expected >16 KiB edge description to be rejected")?;
    assert!(matches!(
        edge_err,
        ApplicationError::Schema(SchemaError::ValidationFailed { .. })
    ));
    assert_eq!(repo.version_count("doc_limits"), 0);

    // 2. Invalid AWS scope (PrivateSubnet without VPC) blocked by ArchitectureValidator.
    let mut invalid = valid_doc("doc_limits")?;
    invalid.pages[0].topology.containers[1].kind = ContainerKind::PrivateSubnet;
    let val_err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: None,
            doc: &invalid,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "invalid scope",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_002,
        })
        .err()
        .ok_or("expected invalid scope to be blocked")?;
    assert!(matches!(
        val_err,
        ApplicationError::ValidationBlocked { .. }
    ));
    assert_eq!(repo.version_count("doc_limits"), 0);
    assert!(repo.audit_events().is_empty());

    // 3. Initial valid save succeeds; non-destructive title update succeeds without approval token.
    let doc0 = valid_doc("doc_r17")?;
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc0,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "seed",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_010,
    })?;
    let mut meta_only = doc0.clone();
    meta_only.document_revision = 1;
    meta_only.meta.title = "Non-Destructive Title".to_string();
    ws.save_document(SaveDocumentRequest {
        expected_revision: Some(0),
        doc: &meta_only,
        catalog: &catalog,
        actor: &ApprovalActor::McpAgent {
            client: "mcp-test".to_string(),
        },
        summary: "metadata update",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_011,
    })?;

    // 4. Stale CAS revision returns EditGateConflict with ZERO new versions/audits.
    let mut stale = meta_only.clone();
    stale.document_revision = 1;
    let ver_before = repo.version_count("doc_r17");
    let aud_before = repo.audit_events().len();
    let cas_err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: Some(0),
            doc: &stale,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "stale",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_012,
        })
        .err()
        .ok_or("expected stale CAS conflict")?;
    assert!(matches!(cas_err, ApplicationError::EditGateConflict { .. }));
    assert_eq!(repo.version_count("doc_r17"), ver_before);
    assert_eq!(repo.audit_events().len(), aud_before);

    // 5. Destructive delete (removing node with edge) WITHOUT token is rejected.
    let mut destructive = meta_only.clone();
    destructive.document_revision = 2;
    destructive.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != "fn_1");
    destructive.pages[0].topology.edges.clear();
    let unapproved = ws
        .save_document(SaveDocumentRequest {
            expected_revision: Some(1),
            doc: &destructive,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "remove fn_1",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_013,
        })
        .err()
        .ok_or("expected destructive save without token to fail")?;
    assert!(matches!(
        unapproved,
        ApplicationError::ApprovalRejected { .. }
    ));
    assert_eq!(repo.version_count("doc_r17"), ver_before);

    // 6. preview_replace_document mints one-time HMAC token -> commit_replace_document succeeds once; replay fails!
    let preview = ws.preview_replace_document(PreviewReplaceDocumentRequest {
        expected_revision: Some(1),
        doc: &destructive,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        nonce: Some("nonce_replace_1".to_string()),
        verifier: &guard,
        now_epoch_secs: 1_014,
    })?;
    assert!(preview.requires_approval);
    assert!(preview.diff.is_destructive);
    assert_eq!(preview.diff.removed_nodes, 1);
    assert_eq!(preview.diff.removed_nodes_with_edges, 1);
    assert_eq!(
        preview.proposal_id.as_deref(),
        Some(replace_document_proposal_id("doc_r17", 1).as_str())
    );
    let tok = preview
        .approval_token
        .ok_or("expected signed challenge token")?;

    let (saved2, _) = ws.commit_replace_document(SaveDocumentRequest {
        expected_revision: Some(1),
        doc: &destructive,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "approved destructive save",
        approval_token: Some(&tok),
        verifier: &guard,
        now_epoch_secs: 1_015,
    })?;
    assert_eq!(saved2.document_revision, 2);

    // Replay of same token at revision 2 (even with matching revision=1 -> CAS fails, or re-minted rev=2 -> replay fails).
    let replay_check = ApprovalTokenVerifierPort::verify_and_consume(
        &guard,
        &VerifyApprovalTokenRequest {
            token: &tok,
            expected_proposal_id: &replace_document_proposal_id("doc_r17", 1),
            expected_action: ApprovalAction::ImportOverwrite,
            expected_actor: &ApprovalActor::WebUser,
            expected_doc_id: "doc_r17",
            expected_revision: 1,
            expected_fingerprint: preview
                .current_topology_fingerprint
                .as_deref()
                .unwrap_or_default(),
            now_epoch_secs: 1_016,
        },
    );
    assert!(replay_check.is_err());

    Ok(())
}

#[test]
fn add_page_and_import_replace_enforce_limits_and_agent_policy() -> TestResult {
    let repo = InMemoryRepo::new();
    let policy = DenyAgentOverwritePolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let pages = PageService::new(ws.clone());
    let catalog_svc = CatalogService::from_embedded()?;
    let catalog = catalog_svc.snapshot();
    let guard = ApprovalTokenGuard::from_key_bytes([0x22u8; 32]);

    // Seed 32-page document -> add_page #33 must fail with DocumentLimits!
    let mut doc32 = valid_doc("doc_32p")?;
    for i in 2..=32usize {
        let mut p = doc32.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        doc32.pages.push(p);
    }
    ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc32,
        catalog: &catalog,
        actor: &ApprovalActor::WebUser,
        summary: "seed 32 pages",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 2_000,
    })?;
    let add_err = pages
        .add_page(
            "doc_32p",
            0,
            "Page 33",
            None,
            &ApprovalActor::WebUser,
            2_001,
        )
        .err()
        .ok_or("expected page #33 to fail DocumentLimits")?;
    assert!(matches!(
        add_err,
        ApplicationError::Schema(SchemaError::ValidationFailed { .. })
    ));

    // Destructive import_or_replace_document without token rejected for human and denied for agent.
    let mut trimmed = valid_doc("doc_32p")?;
    trimmed.pages[0].topology.nodes.retain(|n| n.id != "fn_1");
    trimmed.pages[0].topology.edges.clear();
    let imp_no_tok = ws
        .import_or_replace_document(ImportOrReplaceDocumentRequest {
            catalog: &catalog_svc,
            doc: trimmed.clone(),
            expected_revision: Some(0),
            actor: &ApprovalActor::CliUser,
            summary: "destructive import",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 2_002,
        })
        .err()
        .ok_or("expected destructive import without token to fail")?;
    assert!(matches!(
        imp_no_tok,
        ApplicationError::ApprovalRejected { .. }
    ));

    let agent_preview = ws.preview_replace_document(PreviewReplaceDocumentRequest {
        expected_revision: Some(0),
        doc: &trimmed,
        catalog: &catalog,
        actor: &ApprovalActor::McpAgent {
            client: "cursor".to_string(),
        },
        nonce: Some("agent-nonce".to_string()),
        verifier: &guard,
        now_epoch_secs: 2_003,
    })?;
    assert!(agent_preview.approval_token.is_none());
    assert!(agent_preview.approval_denied_reason.is_some());

    Ok(())
}

#[test]
fn failing_entropy_source_aborts_save_without_predictable_fallback_or_side_effects() -> TestResult {
    let repo = InMemoryRepo::new();
    let policy = DefaultApprovalPolicy;
    let failing_entropy = FailingEntropySource;
    let ws =
        DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &failing_entropy);
    let catalog = CatalogRegistry::from_embedded()?;
    let guard = ApprovalTokenGuard::from_key_bytes([0x99u8; 32]);
    let doc = valid_doc("doc_csprng_fail")?;

    let err = ws
        .save_document(SaveDocumentRequest {
            expected_revision: None,
            doc: &doc,
            catalog: &catalog,
            actor: &ApprovalActor::WebUser,
            summary: "must fail closed on CSPRNG unavailability",
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 3_000,
        })
        .err()
        .ok_or("expected CSPRNG failure to abort save_document")?;
    assert_eq!(err.error_code(), port_error_codes::CSPRNG_UNAVAILABLE);
    assert!(repo.docs.lock().ok().is_some_and(|d| d.is_empty()));
    assert!(repo.versions.lock().ok().is_some_and(|v| v.is_empty()));
    assert!(repo.audits.lock().ok().is_some_and(|a| a.is_empty()));
    Ok(())
}
