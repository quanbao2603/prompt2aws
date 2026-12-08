//! Application-layer tests for `WorkspaceDocumentService::diff_version_against_live` (`WLP-7`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use p2a_application::{
    replace_document_proposal_id, ApplicationError, CatalogService, DefaultApprovalPolicy,
    WorkspaceDocumentService,
};
use p2a_ports::{
    ApprovalAction, ApprovalActor, AuditEventRecord, AuditLogPort, DocumentRepository,
    DocumentSummary, DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary,
    EntropySourcePort, PortError, VersionRepository,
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
use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, NodeLayoutOverride, Point2D,
};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument,
};
use p2a_security_core::ApprovalTokenGuard;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct InMemoryRepo {
    docs: Mutex<BTreeMap<String, ArchitectureDocument>>,
    versions: Mutex<Vec<DocumentVersionSnapshot>>,
    audits: Mutex<Vec<AuditEventRecord>>,
    unsupported_version_id: Option<String>,
}

impl InMemoryRepo {
    fn new(unsupported_version_id: Option<&str>) -> Self {
        Self {
            docs: Mutex::new(BTreeMap::new()),
            versions: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            unsupported_version_id: unsupported_version_id.map(str::to_string),
        }
    }
}

impl DocumentRepository for InMemoryRepo {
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

impl VersionRepository for InMemoryRepo {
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
        if self.unsupported_version_id.as_deref() == Some(version_id) {
            return Err(PortError::not_supported(
                "VERSION_SNAPSHOT_UNSUPPORTED: simulated incompatible snapshot",
            ));
        }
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
        Ok(Vec::new())
    }
}

fn build_doc_yaml(id: &str, rev: u64) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    Ok(parse_yaml(&format!(
        r#"
schema_version: 1
meta:
  id: "{id}"
  title: "Diff Test"
document_revision: {rev}
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - {{ id: "reg", kind: "region", label: "us-east-1" }}
      nodes:
        - id: "n_keep"
          kind: "service"
          label: "Original Label"
          parent: "reg"
          catalog_ref: {{ catalog_id: "aws-official", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", slug: "amazon-simple-storage-service" }}
        - id: "n_only_in_v0"
          kind: "service"
          label: "Old Lambda"
          parent: "reg"
          catalog_ref: {{ catalog_id: "aws-official", entry_id: "service:compute:aws-lambda", kind: "service", slug: "aws-lambda" }}
      edges:
        - {{ id: "e_keep", from: "n_keep", to: "n_only_in_v0", direction: "one_way" }}
  - id: "page_old_only"
    name: "Legacy Page"
    profiles: ["aws"]
    topology:
      nodes:
        - id: "n_legacy"
          kind: "service"
          label: "Legacy Bucket"
          catalog_ref: {{ catalog_id: "aws-official", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", slug: "amazon-simple-storage-service" }}
"#
    ))?)
}

#[test]
fn diff_version_verifies_restore_direction_layout_only_and_cross_doc_guard() -> TestResult {
    let repo = InMemoryRepo::new(Some("ver_unsupported"));
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = WorkspaceDocumentService::new(&repo, &repo, &repo, &policy, &entropy);
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let snap = catalog.snapshot();
    let guard = ApprovalTokenGuard::from_key_bytes([0x33u8; 32]);
    let actor = ApprovalActor::WebUser;

    // Revision 0: has n_only_in_v0, e_keep, and page_old_only.
    let doc_v0 = build_doc_yaml("doc_a", 0)?;
    let (_sum0, ver0) = ws.save_document(None, &doc_v0, &snap, &actor, "v0", None, &guard, 100)?;

    // Revision 1: layout-only changes (pin node, resize container, edge waypoint) -> NO semantic diff!
    let mut doc_v1 = doc_v0.clone();
    doc_v1.document_revision = 1;
    doc_v1.pages[0].layout_overrides.nodes.insert(
        "n_keep".to_string(),
        NodeLayoutOverride {
            x: Some(120.0),
            y: Some(240.0),
            pinned: true,
            ..Default::default()
        },
    );
    doc_v1.pages[0].layout_overrides.containers.insert(
        "reg".to_string(),
        ContainerLayoutOverride {
            w: Some(500.0),
            h: Some(400.0),
            pinned: true,
            ..Default::default()
        },
    );
    doc_v1.pages[0].layout_overrides.edges.insert(
        "e_keep".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 200.0, y: 150.0 }],
            ..Default::default()
        },
    );
    let (_sum1, ver1) = ws.save_document(
        Some(0),
        &doc_v1,
        &snap,
        &actor,
        "v1 layout only",
        None,
        &guard,
        110,
    )?;

    // Diff ver0 against live (which is currently doc_v1, layout-only difference):
    let layout_diff = ws.diff_version_against_live("doc_a", &ver0.version_id, &catalog)?;
    assert_eq!(layout_diff.live_revision, 1);
    assert_eq!(layout_diff.version_revision, 0);
    assert_eq!(layout_diff.summary.added_nodes, 0);
    assert_eq!(layout_diff.summary.removed_nodes, 0);
    assert_eq!(layout_diff.summary.updated_nodes, 0);
    assert_eq!(layout_diff.summary.layout_only_nodes, 1);
    assert_eq!(layout_diff.summary.layout_only_containers, 1);
    assert_eq!(layout_diff.summary.layout_only_edges, 1);
    assert_eq!(layout_diff.pages[0].layout_only_node_ids, vec!["n_keep"]);
    assert_eq!(layout_diff.pages[0].layout_only_container_ids, vec!["reg"]);
    assert_eq!(layout_diff.pages[0].layout_only_edge_ids, vec!["e_keep"]);
    assert!(layout_diff.pages[0].removed_node_ids.is_empty());
    assert!(layout_diff.pages[0].updated_node_ids.is_empty());
    assert!(!layout_diff.page_layouts.is_empty());
    assert!(layout_diff.layout_unavailable_reason.is_none());

    // Revision 2 (live): remove n_only_in_v0, e_keep, and page_old_only; modify n_keep; add n_live_only and page_live_only.
    let mut doc_v2 = doc_v1.clone();
    doc_v2.document_revision = 2;
    doc_v2.pages[0]
        .topology
        .nodes
        .retain(|n| n.id != "n_only_in_v0");
    doc_v2.pages[0].topology.edges.clear();
    if let Some(n) = doc_v2.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|n| n.id == "n_keep")
    {
        n.label = "Live Renamed Label".to_string();
    }
    let mut new_node = doc_v0.pages[0].topology.nodes[0].clone();
    new_node.id = "n_live_only".to_string();
    doc_v2.pages[0].topology.nodes.push(new_node);
    let mut live_only_page = doc_v0.pages[1].clone();
    live_only_page.id = "page_live_only".to_string();
    live_only_page.name = "Live Only".to_string();
    doc_v2.pages.retain(|p| p.id != "page_old_only");
    doc_v2.pages.push(live_only_page);
    let v1_fp = fingerprint_topology(&doc_v1)?;
    let replace_tok = WorkspaceDocumentService::issue_signed_action_token(
        &replace_document_proposal_id("doc_a", 1),
        ApprovalAction::ImportOverwrite,
        actor.clone(),
        "doc_a",
        1,
        &v1_fp,
        115,
        300,
        "nonce_vdiff_2".to_string(),
        &guard,
    )?;
    ws.save_document(
        Some(1),
        &doc_v2,
        &snap,
        &actor,
        "v2 semantic edits",
        Some(&replace_tok),
        &guard,
        120,
    )?;

    // Diff ver0 against live (doc_v2) in RESTORE direction:
    let sem_diff = ws.diff_version_against_live("doc_a", &ver0.version_id, &catalog)?;
    assert_eq!(sem_diff.live_revision, 2);
    assert_eq!(sem_diff.version_revision, 0);
    assert_eq!(sem_diff.summary.added_pages, vec!["page_old_only"]);
    assert_eq!(sem_diff.summary.removed_pages, vec!["page_live_only"]);
    assert_eq!(sem_diff.summary.updated_pages, vec!["page_main"]);
    // On restore to ver0: n_only_in_v0 (+1 on page_main) and n_legacy (+1 on page_old_only) are added;
    // n_live_only (-1 on page_main) and n_legacy (-1 on page_live_only) are removed;
    // n_keep (~1 on page_main) is updated.
    assert_eq!(sem_diff.summary.added_nodes, 2);
    assert_eq!(sem_diff.summary.removed_nodes, 2);
    assert_eq!(sem_diff.summary.updated_nodes, 1);
    assert_eq!(sem_diff.summary.added_edges, 1);
    assert_eq!(sem_diff.summary.removed_edges, 0);

    // Cross-document version_id must return NotFound (VERSION_NOT_FOUND).
    let doc_b = build_doc_yaml("doc_b", 0)?;
    let (_sumb, verb) =
        ws.save_document(None, &doc_b, &snap, &actor, "doc b", None, &guard, 130)?;
    let cross_err = ws
        .diff_version_against_live("doc_a", &verb.version_id, &catalog)
        .err()
        .ok_or("expected cross-doc version_id to fail")?;
    assert!(matches!(
        cross_err,
        ApplicationError::NotFound {
            code: "VERSION_NOT_FOUND",
            ..
        }
    ));

    // Unsupported snapshot error maps cleanly to InvalidInput { code: "VERSION_SNAPSHOT_UNSUPPORTED" }.
    let unsupported_err = ws
        .diff_version_against_live("doc_a", "ver_unsupported", &catalog)
        .err()
        .ok_or("expected unsupported snapshot to fail")?;
    assert!(matches!(
        unsupported_err,
        ApplicationError::InvalidInput {
            code: "VERSION_SNAPSHOT_UNSUPPORTED",
            ..
        }
    ));

    // Validation-blocked snapshot degrades gracefully with empty page_layouts and layout_unavailable_reason.
    let mut invalid_doc = build_doc_yaml("doc_invalid", 0)?;
    invalid_doc.pages[0].topology.containers[0].kind = p2a_schema::ContainerKind::PrivateSubnet;
    let ver_inv_record = DocumentVersionRecord {
        version_id: Some("ver_invalid_seed".to_string()),
        parent_version_id: None,
        actor: actor.audit_label(),
        summary: "invalid".to_string(),
        created_at_epoch_secs: 140,
    };
    repo.commit_document_change_atomic(&invalid_doc, None, Some(&ver_inv_record), None, None)?;
    let inv_diff = ws.diff_version_against_live("doc_invalid", "ver_invalid_seed", &catalog)?;
    assert!(inv_diff.page_layouts.is_empty());
    assert!(inv_diff
        .layout_unavailable_reason
        .as_deref()
        .is_some_and(|r| r.contains("VALIDATION_BLOCKED")));

    let _ = ver1;
    Ok(())
}
