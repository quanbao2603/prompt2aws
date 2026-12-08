//! Pure application tests for Wave `WL-5` (5A `MoveNodeParent` & 5B Page/What-If Pricing).

use std::collections::BTreeMap;
use std::sync::Mutex;

use p2a_application::{
    estimate_offline_for_page, ApplicationError, DefaultApprovalPolicy, MoveNodeParentRequest,
    PricingEstimateOptions, PricingWhatIfNodeOverride, WorkspaceDocumentService,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, DocumentRepository, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, EntropySourcePort,
    NeverCancelled, PortError, VersionRepository,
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
use p2a_schema::layout::Point2D;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument,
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
}

impl DocumentRepository for InMemoryWorkspaceRepo {
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, PortError> {
        let g = self
            .docs
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(g.get(id).cloned())
    }

    fn save_document(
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

    fn commit_document_change_atomic(
        &self,
        doc: &ArchitectureDocument,
        expected_rev: Option<u64>,
        version_snapshot: Option<&DocumentVersionRecord>,
        audit_event: Option<&AuditEventRecord>,
        _run_cas: Option<(&str, &str, &str, u64)>,
    ) -> Result<DocumentSummary, PortError> {
        let ts = version_snapshot
            .map(|v| v.created_at_epoch_secs)
            .unwrap_or(0);
        let summary = self.save_document(expected_rev, doc, ts)?;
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

    fn list_documents(&self) -> Result<Vec<DocumentSummary>, PortError> {
        Ok(Vec::new())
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

    fn commit_document_change_with_cas_v6(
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
        self.commit_document_change_atomic(doc, expected_rev, version_snapshot, audit_event, None)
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

impl VersionRepository for InMemoryWorkspaceRepo {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let mut g = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        let meta = DocumentVersionSummary {
            version_id: format!("ver_{}", g.len() + 1),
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
        g.push(DocumentVersionSnapshot {
            meta: meta.clone(),
            document: doc.clone(),
        });
        Ok(meta)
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

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        let g = self
            .versions
            .lock()
            .map_err(|_| PortError::conflict("lock poisoned"))?;
        Ok(g.iter()
            .find(|v| v.meta.document_id == document_id && v.meta.version_id == version_id)
            .cloned())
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
            .ok_or_else(|| PortError::not_found("version not found"))?;
        let mut restored = snap.document;
        restored.document_revision = expected_revision.saturating_add(1);
        let restored = canonicalize_document(&restored);
        self.save_document(Some(expected_revision), &restored, now_epoch_secs)?;
        let ver = self.create_version(
            &restored,
            Some(version_id),
            actor,
            "restore",
            now_epoch_secs,
        )?;
        Ok((restored, ver))
    }
}

impl AuditLogPort for InMemoryWorkspaceRepo {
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
        Ok(Vec::new())
    }
}

const MULTI_TIER_DOC: &str = r#"
schema_version: 1
meta:
  id: "wl5_app_doc"
  title: "WL5 Test"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "vpc_main"
          kind: "vpc"
          label: "Main VPC"
          parent: "aws_cloud"
        - id: "sub_priv_1"
          kind: "private_subnet"
          label: "Private A"
          parent: "vpc_main"
        - id: "sub_priv_2"
          kind: "private_subnet"
          label: "Private B"
          parent: "vpc_main"
      nodes:
        - id: "ec2_app"
          kind: "service"
          label: "App EC2"
          parent: "sub_priv_1"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
        - id: "s3_logs"
          kind: "service"
          label: "Logs Bucket"
          parent: "aws_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:storage:amazon-simple-storage-service"
            kind: "service"
            category: "storage"
            slug: "amazon-simple-storage-service"
      edges: []
    layout_overrides:
      nodes:
        s3_logs:
          x: 420.0
          y: 120.0
          pinned: true
  - id: "page_2"
    name: "Analytics"
    profiles: ["aws"]
    topology:
      containers:
        - id: "p2_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "p2_s3"
          kind: "service"
          label: "Data Lake"
          parent: "p2_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:storage:amazon-simple-storage-service"
            kind: "service"
            category: "storage"
            slug: "amazon-simple-storage-service"
          pricing:
            sku: "s3-standard"
            quantity: 2.0
        - id: "p2_unknown_sku"
          kind: "service"
          label: "Mystery EC2"
          parent: "p2_cloud"
          catalog_ref:
            catalog_id: "aws-official"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            category: "compute"
            slug: "amazon-ec2"
          pricing:
            sku: "x9.nonexistent"
            quantity: 1.0
      edges: []
"#;

#[test]
fn move_node_parent_commits_atomically_preserves_pins_and_rolls_back_on_scope_error() -> TestResult
{
    let repo = InMemoryWorkspaceRepo::new();
    let catalog = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = WorkspaceDocumentService::new(&repo, &repo, &repo, &policy, &entropy);
    let doc = parse_yaml(MULTI_TIER_DOC)?;
    let guard = ApprovalTokenGuard::from_key_bytes([0x44u8; 32]);
    let (saved, _) = ws.save_document(
        None,
        &doc,
        &catalog,
        &ApprovalActor::WebUser,
        "seed",
        None,
        &guard,
        1_700_000_000,
    )?;

    // 1. Valid reparent: ec2_app sub_priv_1 -> sub_priv_2 with pin_position; unrelated s3_logs pin preserved.
    let res = ws.move_node_parent_atomic(
        &doc.meta.id,
        &MoveNodeParentRequest {
            expected_document_revision: saved.document_revision,
            page_id: "page_main".to_string(),
            node_id: "ec2_app".to_string(),
            new_parent_id: Some("sub_priv_2".to_string()),
            pin_position: Some(Point2D { x: 180.0, y: 210.0 }),
            request_id: Some("mv-ok-1".to_string()),
        },
        &catalog,
        &ApprovalActor::CanvasUser,
        1_700_000_010,
        &NeverCancelled,
    )?;
    assert_eq!(res.summary.document_revision, saved.document_revision + 1);
    let page = &res.document.pages[0];
    let moved = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "ec2_app")
        .ok_or("missing ec2_app")?;
    assert_eq!(moved.parent.as_deref(), Some("sub_priv_2"));
    assert_eq!(
        page.layout_overrides.nodes.get("s3_logs").and_then(|p| p.x),
        Some(420.0)
    );
    assert_eq!(
        page.layout_overrides.nodes.get("ec2_app").and_then(|p| p.x),
        Some(180.0)
    );

    // 2. Invalid AWS scope (Regional S3 bucket moved into Private Subnet) -> ValidationBlocked and zero DB change.
    let err = ws
        .move_node_parent_atomic(
            &doc.meta.id,
            &MoveNodeParentRequest {
                expected_document_revision: res.summary.document_revision,
                page_id: "page_main".to_string(),
                node_id: "s3_logs".to_string(),
                new_parent_id: Some("sub_priv_1".to_string()),
                pin_position: None,
                request_id: Some("mv-bad-scope".to_string()),
            },
            &catalog,
            &ApprovalActor::CanvasUser,
            1_700_000_020,
            &NeverCancelled,
        )
        .err()
        .ok_or("expected ValidationBlocked")?;
    assert!(matches!(err, ApplicationError::ValidationBlocked { .. }));

    let persisted = ws.open_document(&doc.meta.id)?.ok_or("doc missing")?;
    assert_eq!(persisted.document_revision, res.summary.document_revision);
    assert_eq!(
        persisted.pages[0]
            .topology
            .nodes
            .iter()
            .find(|n| n.id == "ec2_app")
            .and_then(|n| n.parent.as_deref()),
        Some("sub_priv_2")
    );
    Ok(())
}

#[test]
fn pricing_page_aware_validates_quantity_unknown_sku_and_what_if_non_mutating() -> TestResult {
    let doc = parse_yaml(MULTI_TIER_DOC)?;
    let before_fp = fingerprint_topology(&doc)?;

    // Page 2 prices `p2_s3` (2x $12.0 * 1.12 ap-southeast-1 = $26.88) and marks `p2_unknown_sku`.
    let report = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            region: Some("ap-southeast-1".to_string()),
            page_id: Some("page_2".to_string()),
            what_if_overrides: BTreeMap::new(),
        },
    )?;
    assert_eq!(report.line_items.len(), 1);
    assert_eq!(report.line_items[0].node_id, "p2_s3");
    assert!((report.total_monthly_usd_est - 26.88).abs() < 0.01);
    assert_eq!(
        report.unknown_sku_node_ids,
        vec!["p2_unknown_sku".to_string()]
    );

    // What-If override prices `p2_unknown_sku` as `t3.micro` x3 in RAM without altering doc.
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "p2_unknown_sku".to_string(),
        PricingWhatIfNodeOverride {
            sku: Some("t3.micro".to_string()),
            quantity: Some(3.0),
        },
    );
    let what_if = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            region: Some("us-east-1".to_string()),
            page_id: Some("page_2".to_string()),
            what_if_overrides: overrides,
        },
    )?;
    assert!(what_if.unknown_sku_node_ids.is_empty());
    assert_eq!(what_if.line_items.len(), 2);
    assert_eq!(fingerprint_topology(&doc)?, before_fp);

    // Invalid page_id -> PageNotFound.
    let missing_page = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            page_id: Some("missing_page".to_string()),
            ..Default::default()
        },
    )
    .err()
    .ok_or("expected PageNotFound")?;
    assert!(matches!(
        missing_page,
        ApplicationError::PageNotFound { .. }
    ));

    // Negative / NaN / > 1_000_000 quantities -> PRICING_INVALID_QUANTITY (including unknown node overrides).
    for target_node in ["p2_s3", "unknown_override_node"] {
        for bad_qty in [-1.0, f64::NAN, f64::INFINITY, 1_000_001.0] {
            let mut bad_ov = BTreeMap::new();
            bad_ov.insert(
                target_node.to_string(),
                PricingWhatIfNodeOverride {
                    sku: None,
                    quantity: Some(bad_qty),
                },
            );
            let err = estimate_offline_for_page(
                &doc,
                &PricingEstimateOptions {
                    page_id: Some("page_2".to_string()),
                    what_if_overrides: bad_ov,
                    ..Default::default()
                },
            )
            .err()
            .ok_or("expected PRICING_INVALID_QUANTITY")?;
            assert_eq!(err.error_code(), "PRICING_INVALID_QUANTITY");
        }
    }
    Ok(())
}
