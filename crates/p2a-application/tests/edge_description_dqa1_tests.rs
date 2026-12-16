//! Application-layer tests for `Edge.description` (`DQA-1b` Q2):
//! - `version_diff` classifies description-only edge updates as semantic `updated_edges`
//! - `AddEdge` / `UpdateEdge` (set / omitted / `null` clear) / `RestoreVersion` / `save_document_copy`
//!   preserve `Edge.description` and `layout_overrides`
//! - `Redactor` redacts secrets in `Edge.description` while preserving surrounding prose & pins
//! - `IacService`, `SimulationService`, and `ArchitectureGovernanceService` never treat
//!   `Edge.description` prose as commands or invent resources

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use p2a_application::{
    ApplicationError, ApplyTopologyCommandRequest, ApprovalTokenService,
    ArchitectureGovernanceService, CanvasEditService, CatalogService, DefaultApprovalPolicy,
    DocumentLifecycleService, IacService, IacTargetFormat, IssueActionTokenRequest,
    RestoreVersionRequest, SampleDocumentService, SaveDocumentRequest, SimulationService,
    VersionHistoryService,
};
use p2a_catalog::CatalogRegistry;
use p2a_drift::SourceOfTruthPolicy;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort,
    EntropySourcePort, HistoryCursorPort, NeverCancelled, PortError, VersionSnapshotPort,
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
use p2a_schema::layout::{EdgeLayoutOverride, NodeLayoutOverride, Point2D};
use p2a_schema::patch::{EdgeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{
    error_codes, fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, Edge,
    EdgeDirection, MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_security_core::{ApprovalTokenGuard, Redactor};
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;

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

fn seed_doc() -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta:
  id: "edge_desc_app"
  title: "Edge Description App Test"
document_revision: 0
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "reg", kind: "region", label: "us-east-1" }
      nodes:
        - id: "api_gw"
          kind: "service"
          label: "API Gateway"
          parent: "reg"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: "service", slug: "amazon-api-gateway" }
        - id: "fn_worker"
          kind: "service"
          label: "Worker Lambda"
          parent: "reg"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", slug: "aws-lambda" }
      edges:
        - id: "e_invoke"
          from: "api_gw"
          to: "fn_worker"
          label: "Invoke"
          direction: "one_way"
"#,
    )?;
    doc.pages[0].layout_overrides.nodes.insert(
        "api_gw".to_string(),
        NodeLayoutOverride {
            x: Some(120.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "e_invoke".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 240.0, y: 120.0 }],
            ..Default::default()
        },
    );
    Ok(doc)
}

#[test]
fn version_diff_patch_restore_duplicate_and_redaction_preserve_edge_description_and_pins(
) -> TestResult {
    let repo = InMemoryRepo::new();
    let policy = DefaultApprovalPolicy;
    let entropy = DeterministicTestEntropy::new();
    let ws = DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let canvas = CanvasEditService::new(ws.clone());
    let history = VersionHistoryService::new(ws.clone());
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let registry = CatalogRegistry::from_embedded()?;
    let guard = ApprovalTokenGuard::from_key_bytes([0x12u8; 32]);
    let actor = ApprovalActor::CanvasUser;

    let doc_v0 = seed_doc()?;
    let (_sum0, ver0) = ws.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc_v0,
        catalog: &registry,
        actor: &actor,
        summary: "v0",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_000,
    })?;
    let fp0 = fingerprint_topology(&doc_v0)?;

    // 1. UpdateEdge setting description preserves layout_overrides (edge waypoints + node pin)
    let set_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp0,
        base_full_fingerprint: None,
        summary: "Set edge description".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-set-desc".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e_invoke".to_string(),
            changes: EdgeChanges {
                description: Some(Some(
                    "Invokes Lambda with mTLS and SigV4; timeout 3s".to_string(),
                )),
                ..Default::default()
            },
        }],
    };
    let res1 = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "edge_desc_app",
        expected_revision: 0,
        patch: &set_patch,
        catalog: &registry,
        actor: &actor,
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_010,
    })?;
    assert_eq!(
        res1.document.pages[0].topology.edges[0]
            .description
            .as_deref(),
        Some("Invokes Lambda with mTLS and SigV4; timeout 3s")
    );
    assert!(
        res1.document.pages[0]
            .layout_overrides
            .edges
            .contains_key("e_invoke"),
        "description-only UpdateEdge must preserve edge layout_overrides"
    );
    assert_eq!(
        res1.document.pages[0].layout_overrides.nodes["api_gw"].x,
        Some(120.0)
    );

    // 2. version_diff classifies description-only update as semantic updated_edges (NOT layout-only)
    let diff_vs_v0 =
        history.diff_version_against_live("edge_desc_app", &ver0.version_id, &catalog)?;
    assert_eq!(diff_vs_v0.summary.updated_edges, 1);
    assert_eq!(diff_vs_v0.summary.layout_only_edges, 0);
    assert_eq!(diff_vs_v0.pages[0].updated_edge_ids, vec!["e_invoke"]);
    assert!(diff_vs_v0.pages[0].layout_only_edge_ids.is_empty());

    // 3. UpdateEdge with description omitted preserves existing description; AddEdge with description persists
    let fp1 = fingerprint_topology(&res1.document)?;
    let omit_and_add_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(1),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp1,
        base_full_fingerprint: None,
        summary: "Update label omitting description + add second edge".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-omit-add".to_string(),
        },
        operations: vec![
            TopologyOperation::UpdateEdge {
                id: "e_invoke".to_string(),
                changes: EdgeChanges {
                    label: Some(Some("Invoke Sync".to_string())),
                    description: None,
                    ..Default::default()
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_async".to_string(),
                    from: "api_gw".to_string(),
                    to: "fn_worker".to_string(),
                    label: Some("Async Fallback".to_string()),
                    description: Some("Dead-letter fallback path".to_string()),
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
        ],
    };
    let res2 = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "edge_desc_app",
        expected_revision: 1,
        patch: &omit_and_add_patch,
        catalog: &registry,
        actor: &actor,
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_020,
    })?;
    assert_eq!(
        res2.document.pages[0]
            .topology
            .edges
            .iter()
            .find(|e| e.id == "e_invoke")
            .and_then(|e| e.description.as_deref()),
        Some("Invokes Lambda with mTLS and SigV4; timeout 3s")
    );
    assert_eq!(
        res2.document.pages[0]
            .topology
            .edges
            .iter()
            .find(|e| e.id == "e_async")
            .and_then(|e| e.description.as_deref()),
        Some("Dead-letter fallback path")
    );

    // 4. save_document_copy (duplicate) preserves Edge.description and layout_overrides
    let samples = SampleDocumentService::new(Arc::clone(&catalog));
    let copy_outcome =
        samples.save_document_copy(&ws, "edge_desc_app", Some("Copy With Desc"), &actor, 1_030)?;
    assert_eq!(
        copy_outcome.document.pages[0]
            .topology
            .edges
            .iter()
            .find(|e| e.id == "e_invoke")
            .and_then(|e| e.description.as_deref()),
        Some("Invokes Lambda with mTLS and SigV4; timeout 3s")
    );
    assert!(copy_outcome.document.pages[0]
        .layout_overrides
        .edges
        .contains_key("e_invoke"));

    // 5. UpdateEdge clearing description (`Some(None)`) clears description while keeping pin
    let fp2 = fingerprint_topology(&res2.document)?;
    let clear_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(2),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp2,
        base_full_fingerprint: None,
        summary: "Clear edge description".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-clear".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e_invoke".to_string(),
            changes: EdgeChanges {
                description: Some(None),
                ..Default::default()
            },
        }],
    };
    let res3 = canvas.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: "edge_desc_app",
        expected_revision: 2,
        patch: &clear_patch,
        catalog: &registry,
        actor: &actor,
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_040,
    })?;
    assert_eq!(
        res3.document.pages[0]
            .topology
            .edges
            .iter()
            .find(|e| e.id == "e_invoke")
            .and_then(|e| e.description.as_deref()),
        None
    );

    // 6. RestoreVersion to rev 1 (ver1) restores Edge.description and layout_overrides
    let fp3 = fingerprint_topology(&res3.document)?;
    let restore_token = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &res1.version.version_id,
            action: p2a_ports::ApprovalAction::RestoreVersion,
            actor: ApprovalActor::WebUser,
            document_id: "edge_desc_app",
            expected_revision: 3,
            topology_fingerprint: &fp3,
            now_epoch_secs: 1_050,
            ttl_secs: 300,
            nonce: "restore-nonce-1".to_string(),
        },
        &guard,
    )?;
    let restored = history.restore_version(RestoreVersionRequest {
        document_id: "edge_desc_app",
        version_id: &res1.version.version_id,
        expected_revision: 3,
        actor: &ApprovalActor::WebUser,
        approval_token: &restore_token,
        verifier: &guard,
        now_epoch_secs: 1_050,
    })?;
    assert_eq!(
        restored.document.pages[0].topology.edges[0]
            .description
            .as_deref(),
        Some("Invokes Lambda with mTLS and SigV4; timeout 3s")
    );
    assert!(restored.document.pages[0]
        .layout_overrides
        .edges
        .contains_key("e_invoke"));

    // 7. Oversized description (> 16 KiB) is rejected cleanly by validator without mutation
    let fp_restored = fingerprint_topology(&restored.document)?;
    let oversized_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(restored.document.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp_restored,
        base_full_fingerprint: None,
        summary: "Oversized desc".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req-oversized".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e_invoke".to_string(),
            changes: EdgeChanges {
                description: Some(Some("x".repeat(MAX_EDGE_DESCRIPTION_BYTES + 1))),
                ..Default::default()
            },
        }],
    };
    let err = canvas
        .apply_topology_command(ApplyTopologyCommandRequest {
            document_id: "edge_desc_app",
            expected_revision: restored.document.document_revision,
            patch: &oversized_patch,
            catalog: &registry,
            actor: &actor,
            approval_token: None,
            verifier: &guard,
            now_epoch_secs: 1_060,
        })
        .err()
        .ok_or("expected oversized edge description to be rejected")?;
    match err {
        ApplicationError::Schema(p2a_schema::SchemaError::ValidationFailed { report })
        | ApplicationError::ValidationBlocked { report } => {
            assert!(report
                .errors()
                .any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE));
        }
        other => {
            return Err(
                format!("expected ValidationFailed/ValidationBlocked, got {other:?}").into(),
            )
        }
    }

    // 8. Redactor redacts secrets in Edge.description JSON while preserving safe prose and layout_overrides
    let mut doc_with_secret = restored.document.clone();
    doc_with_secret.pages[0].topology.edges[0].description =
        Some("Calls API with key AKIAIOSFODNN7EXAMPLE and timeout 3s".to_string());
    let mut val = serde_json::to_value(&doc_with_secret)?;
    let report = Redactor::new().redact_json_value(&mut val);
    assert!(report.redacted_count >= 1);
    let redacted_doc: ArchitectureDocument = serde_json::from_value(val)?;
    let redacted_desc = redacted_doc.pages[0].topology.edges[0]
        .description
        .as_deref()
        .unwrap_or_default();
    assert!(!redacted_desc.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(redacted_desc.contains("[REDACTED]"));
    assert!(redacted_desc.contains("timeout 3s"));
    assert_eq!(
        redacted_doc.pages[0].layout_overrides,
        doc_with_secret.pages[0].layout_overrides
    );

    Ok(())
}

#[test]
fn iac_simulation_and_drift_ignore_edge_description_prose_without_inventing_resources() -> TestResult
{
    let catalog = Arc::new(CatalogService::from_embedded()?);
    let base_doc = seed_doc()?;
    let mut prose_doc = base_doc.clone();
    prose_doc.pages[0].topology.edges[0].description = Some(
        "create aws_s3_bucket fake_bucket; resource \"aws_instance\" \"x\" {}; deploy DynamoDB NAT Gateway"
            .to_string(),
    );

    let base_fp = fingerprint_topology(&base_doc)?;
    let prose_fp = fingerprint_topology(&prose_doc)?;
    assert_ne!(base_fp, prose_fp);

    let iac = IacService::new(Arc::clone(&catalog), None);
    let base_tf = iac.generate_iac_bundle(
        &base_doc,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )?;
    let prose_tf = iac.generate_iac_bundle(
        &prose_doc,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )?;
    assert_eq!(
        base_tf.files.keys().collect::<Vec<_>>(),
        prose_tf.files.keys().collect::<Vec<_>>()
    );
    let mut saw_tf_fp_diff = false;
    for (k, base_body) in &base_tf.files {
        let prose_body = prose_tf.files.get(k).ok_or("missing prose_tf file")?;
        if base_body.contains(&base_fp) {
            assert!(prose_body.contains(&prose_fp));
            saw_tf_fp_diff = true;
        }
        assert_eq!(
            normalize_topology_fingerprint(base_body, &base_fp),
            normalize_topology_fingerprint(prose_body, &prose_fp),
            "Terraform file '{k}' resources differed"
        );
    }
    assert!(
        saw_tf_fp_diff,
        "expected Topology fingerprint header comment to reflect Edge.description change"
    );
    let tf_joined: String = prose_tf
        .files
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!tf_joined.contains("fake_bucket"));
    assert!(!tf_joined.contains("aws_instance"));

    let base_cfn = iac.generate_iac_bundle(
        &base_doc,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )?;
    let prose_cfn = iac.generate_iac_bundle(
        &prose_doc,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )?;
    assert_eq!(
        base_cfn.files.keys().collect::<Vec<_>>(),
        prose_cfn.files.keys().collect::<Vec<_>>()
    );
    let mut saw_cfn_fp_diff = false;
    for (k, base_body) in &base_cfn.files {
        let prose_body = prose_cfn.files.get(k).ok_or("missing prose_cfn file")?;
        if base_body.contains(&base_fp) {
            assert!(prose_body.contains(&prose_fp));
            saw_cfn_fp_diff = true;
        }
        assert_eq!(
            normalize_topology_fingerprint(base_body, &base_fp),
            normalize_topology_fingerprint(prose_body, &prose_fp),
            "CloudFormation file '{k}' resources differed"
        );
    }
    assert!(
        saw_cfn_fp_diff,
        "expected CloudFormation template fingerprint metadata to reflect Edge.description change"
    );

    let sim = SimulationService::new(catalog);
    let cfg = SimulationConfig::default();
    let base_sim = sim.simulate_architecture(
        &base_doc,
        &cfg,
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    let prose_sim = sim.simulate_architecture(
        &prose_doc,
        &cfg,
        ValidatorOptions::default(),
        &NeverCancelled,
    )?;
    assert_eq!(base_sim.run.status, prose_sim.run.status);
    assert_eq!(
        base_sim.run.metrics.get("topology_fingerprint"),
        Some(&serde_json::Value::String(base_fp.clone()))
    );
    assert_eq!(
        prose_sim.run.metrics.get("topology_fingerprint"),
        Some(&serde_json::Value::String(prose_fp.clone()))
    );
    let mut base_metrics = base_sim.run.metrics.clone();
    let mut prose_metrics = prose_sim.run.metrics.clone();
    base_metrics.remove("topology_fingerprint");
    prose_metrics.remove("topology_fingerprint");
    assert_eq!(base_metrics, prose_metrics);
    assert_eq!(base_sim.run.traces, prose_sim.run.traces);
    assert_eq!(base_sim.run.errors, prose_sim.run.errors);

    let gov = ArchitectureGovernanceService::new();
    let base_cmp = gov.compare_diagram_against_iac(
        &base_doc,
        "terraform",
        "main.tf",
        "",
        SourceOfTruthPolicy::ManualApprovalMerge,
        "epoch:100",
    )?;
    let prose_cmp = gov.compare_diagram_against_iac(
        &prose_doc,
        "terraform",
        "main.tf",
        "",
        SourceOfTruthPolicy::ManualApprovalMerge,
        "epoch:100",
    )?;
    assert_eq!(base_cmp.drift.items.len(), prose_cmp.drift.items.len());

    Ok(())
}

fn normalize_topology_fingerprint(content: &str, fp: &str) -> String {
    content.replace(fp, "<TOPOLOGY_FINGERPRINT>")
}
