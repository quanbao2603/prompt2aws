//! Acceptance & contract tests for `F-R17-05`: Atomic Duplicate/Paste & Semantic Fidelity.

use std::collections::BTreeMap;
use std::sync::Mutex;

use p2a_application::{
    ApplicationError, ApplyTopologyCommandRequest, CanvasEditService, CatalogService,
    DefaultApprovalPolicy, DocumentLifecycleService, DuplicateElementsRequest, DuplicatePinRect,
    DuplicateSnapshotPayload, SaveDocumentRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, AuditLogPort, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort,
    EntropySourcePort, HistoryCursorPort, NeverCancelled, PortError, VersionSnapshotPort,
};
use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, NodeLayoutOverride, Point2D,
};
use p2a_schema::patch::{EdgeChanges, PatchActor, PatchSource, CURRENT_PATCH_VERSION};
use p2a_schema::{
    fingerprint_full, fingerprint_topology, parse_yaml, ArchitectureDocument, ArchitecturePage,
    AwsRefSource, AwsResourceRef, BorderStyle, Container, ContainerIacSlot, ContainerKind, Edge,
    EdgeDirection, EdgeEmphasis, EdgeRelation, EdgeSemanticStyle, EdgeSimAction, EdgeSimActionType,
    FlowDirection, IconRef, Node, NodeIacSlot, NodeKind, NodePricingSlot, NodeSimProfile,
    SimEndpoint, Topology, TopologyOperation, TopologyPatch,
};
use p2a_security_core::ApprovalTokenGuard;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct SeqEntropy(std::sync::atomic::AtomicU8);
impl EntropySourcePort for SeqEntropy {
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
        let mut g = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
        match (expected_revision, g.get(&doc.meta.id)) {
            (None, Some(_)) => return Err(PortError::conflict("exists")),
            (Some(exp), Some(cur)) if cur.document_revision != exp => {
                return Err(PortError::conflict("revision mismatch"));
            }
            (Some(_), None) => return Err(PortError::not_found("not found")),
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
        let g = self.docs.lock().map_err(|_| PortError::conflict("lock"))?;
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
                .map_err(|_| PortError::conflict("lock"))?;
            g.push(DocumentVersionSnapshot {
                meta: DocumentVersionSummary {
                    version_id: ver.version_id.clone().unwrap_or_else(|| "v".to_string()),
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
            return Err(PortError::not_found("not found"));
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
            .map_err(|_| PortError::conflict("lock"))?;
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
        Ok(self.audit_events())
    }
}

fn embedded_catalog() -> Result<std::sync::Arc<CatalogRegistry>, Box<dyn std::error::Error>> {
    Ok(CatalogService::from_embedded()?.snapshot())
}

fn verifier() -> ApprovalTokenGuard {
    ApprovalTokenGuard::new(p2a_security_core::SecretString::new(
        "test-hmac-secret-for-duplicate-tests".to_string(),
    ))
}

fn rich_doc() -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "doc_dup_fidelity".to_string();
    doc.document_revision = 0;
    doc.extensions.insert(
        "x-custom".to_string(),
        serde_json::json!({ "owner": "platform-team" }),
    );

    let vpc_id = doc.pages[0].topology.containers[0].id.clone();
    let rich_container = Container {
        id: "comp_api_tier".to_string(),
        kind: ContainerKind::ComponentGroup,
        label: "API Tier".to_string(),
        subtitle: Some("Primary ingress".to_string()),
        parent: Some(vpc_id.clone()),
        icon_ref: Some(IconRef {
            namespace: "aws".to_string(),
            icon_id: "group_vpc".to_string(),
            asset: Some("groups/vpc.svg".to_string()),
        }),
        border_style: Some(BorderStyle::Dashed),
        metadata: BTreeMap::from([("tier".to_string(), serde_json::json!("edge"))]),
        iac: Some(ContainerIacSlot {
            resource_type: Some("aws_security_group".to_string()),
            resource_name: Some("api_sg".to_string()),
            custom_args: BTreeMap::from([("egress_open".to_string(), serde_json::json!(true))]),
        }),
        aws_ref: Some(AwsResourceRef {
            arn: Some("arn:aws:ec2:us-east-1:123456789012:security-group/sg-111".to_string()),
            resource_id: Some("sg-111".to_string()),
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::AwsDiscovery,
        }),
    };
    doc.pages[0].topology.containers.push(rich_container);

    let rich_node_a = Node {
        id: "api_gw".to_string(),
        kind: NodeKind::Service,
        label: "API Gateway".to_string(),
        subtitle: Some("REST v2".to_string()),
        parent: Some("comp_api_tier".to_string()),
        catalog_ref: doc.pages[0].topology.nodes[0].catalog_ref.clone(),
        icon_ref: Some(IconRef {
            namespace: "custom".to_string(),
            icon_id: "gw".to_string(),
            asset: Some("gw.svg".to_string()),
        }),
        metadata: BTreeMap::from([("owner".to_string(), serde_json::json!("core"))]),
        iac: Some(NodeIacSlot {
            resource_type: Some("aws_apigatewayv2_api".to_string()),
            resource_name: Some("public_api".to_string()),
            custom_args: BTreeMap::from([("protocol_type".to_string(), serde_json::json!("HTTP"))]),
        }),
        pricing: Some(NodePricingSlot {
            region: Some("us-east-1".to_string()),
            sku: Some("HTTP_API_MILLION".to_string()),
            unit: Some("million_requests".to_string()),
            quantity: Some(15.0),
            usage_profile: BTreeMap::from([("cache_gb".to_string(), serde_json::json!(1.5))]),
        }),
        simulation: Some(NodeSimProfile {
            enabled: Some(true),
            latency_ms: Some(12.5),
            failure_rate_pct: Some(0.1),
            concurrency_limit: Some(500),
            cache_hit_rate_pct: Some(40.0),
            queue_max_depth: None,
            cold_start_enabled: Some(false),
            requests_per_second: Some(250.0),
            endpoints: vec![SimEndpoint {
                id: "ep_health".to_string(),
                method: "GET".to_string(),
                path: "/health".to_string(),
                status: 200,
                target_node_id: Some("worker_fn".to_string()),
            }],
        }),
        aws_ref: Some(AwsResourceRef {
            arn: Some("arn:aws:apigateway:us-east-1::/apis/abc123".to_string()),
            resource_id: Some("abc123".to_string()),
            region: Some("us-east-1".to_string()),
            source: AwsRefSource::Ministack,
        }),
        custom_data: BTreeMap::from([("sla_tier".to_string(), serde_json::json!("platinum"))]),
    };

    let mut rich_node_b = rich_node_a.clone();
    rich_node_b.id = "worker_fn".to_string();
    rich_node_b.label = "Worker Lambda".to_string();
    rich_node_b.simulation = None;

    doc.pages[0].topology.nodes.push(rich_node_a);
    doc.pages[0].topology.nodes.push(rich_node_b);
    doc.pages[0].topology.edges.push(Edge {
        id: "edge_api_worker".to_string(),
        from: "api_gw".to_string(),
        to: "worker_fn".to_string(),
        label: Some("Invoke".to_string()),
        description: Some("Sync invoke over IAM-signed request".to_string()),
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::EventTrigger),
        style: Some(EdgeSemanticStyle {
            dashed: true,
            animated: true,
            emphasis: Some(EdgeEmphasis::Primary),
        }),
        iac_dependency: Some(true),
        simulation_action: Some(EdgeSimAction {
            action_type: EdgeSimActionType::Trigger,
            query: Some("async=false".to_string()),
            payload_template: Some("{\"ping\":true}".to_string()),
        }),
    });

    doc.pages[0].layout_overrides.containers.insert(
        "comp_api_tier".to_string(),
        ContainerLayoutOverride {
            x: Some(100.0),
            y: Some(120.0),
            w: Some(340.0),
            h: Some(220.0),
            pinned: true,
            locked: false,
            collapsed: false,
            direction: None,
            layer_id: Some("layer_1".to_string()),
        },
    );
    doc.pages[0].layout_overrides.nodes.insert(
        "api_gw".to_string(),
        NodeLayoutOverride {
            x: Some(140.0),
            y: Some(180.0),
            w: None,
            h: None,
            pinned: true,
            label_position: None,
            layer_id: Some("layer_1".to_string()),
        },
    );
    doc.pages[0].layout_overrides.edges.insert(
        "edge_api_worker".to_string(),
        EdgeLayoutOverride {
            source_port: None,
            target_port: None,
            waypoints: vec![Point2D { x: 200.0, y: 200.0 }],
            label_offset: None,
            color: Some("#2563eb".to_string()),
            routing_style: None,
        },
    );

    doc.pages.push(ArchitecturePage {
        id: "page_2".to_string(),
        name: "Secondary Page".to_string(),
        direction: FlowDirection::Lr,
        profiles: vec!["aws".to_string()],
        topology: Topology::default(),
        layout_overrides: Default::default(),
        projections: Default::default(),
    });
    Ok(doc)
}

#[test]
fn duplicate_elements_atomic_preserves_100pct_canonical_fields_pins_and_single_revision(
) -> Result<(), Box<dyn std::error::Error>> {
    let repo = InMemoryRepo::new();
    let entropy = SeqEntropy(std::sync::atomic::AtomicU8::new(1));
    let policy = DefaultApprovalPolicy;
    let lifecycle =
        DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let ws = CanvasEditService::new(lifecycle.clone());
    let catalog = embedded_catalog()?;
    let guard = verifier();
    let doc = rich_doc()?;

    lifecycle.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::CanvasUser,
        summary: "init rich doc",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_700_000_000,
    })?;
    let initial_versions = repo.version_count(&doc.meta.id);
    let initial_audits = repo.audit_events().len();

    let res = ws.duplicate_elements_atomic(
        &doc.meta.id,
        &DuplicateElementsRequest {
            expected_document_revision: 0,
            source_page_id: Some("page_main".to_string()),
            target_page_id: Some("page_main".to_string()),
            selected_container_ids: vec!["comp_api_tier".to_string()],
            selected_node_ids: vec!["api_gw".to_string(), "worker_fn".to_string()],
            snapshot: None,
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 1,
            request_id: Some("dup-req-1".to_string()),
        },
        &catalog,
        &ApprovalActor::CanvasUser,
        1_700_000_010,
        &NeverCancelled,
    )?;

    assert_eq!(res.document.document_revision, 1);
    assert_eq!(res.summary.document_revision, 1);
    assert_eq!(repo.version_count(&doc.meta.id), initial_versions + 1);
    assert_eq!(repo.audit_events().len(), initial_audits + 1);
    assert_eq!(
        repo.audit_events().last().map(|e| e.action.as_str()),
        Some("duplicate_elements")
    );
    assert!(res.fidelity_warnings.is_empty());
    assert_eq!(
        res.document.extensions.get("x-custom"),
        Some(&serde_json::json!({ "owner": "platform-team" }))
    );

    let c_copy_id = &res.id_map["comp_api_tier"];
    let gw_copy_id = &res.id_map["api_gw"];
    let fn_copy_id = &res.id_map["worker_fn"];

    let p0 = &res.document.pages[0];
    let c_copy = p0
        .topology
        .containers
        .iter()
        .find(|c| c.id == *c_copy_id)
        .ok_or("missing copied container")?;
    let c_orig = p0
        .topology
        .containers
        .iter()
        .find(|c| c.id == "comp_api_tier")
        .ok_or("missing orig container")?;
    assert_eq!(c_copy.iac, c_orig.iac);
    assert_eq!(c_copy.aws_ref, c_orig.aws_ref);
    assert_eq!(c_copy.metadata, c_orig.metadata);
    assert_eq!(c_copy.icon_ref, c_orig.icon_ref);
    assert_eq!(c_copy.border_style, c_orig.border_style);
    assert_eq!(c_copy.parent, c_orig.parent);

    let gw_copy = p0
        .topology
        .nodes
        .iter()
        .find(|n| n.id == *gw_copy_id)
        .ok_or("missing copied node")?;
    let gw_orig = p0
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "api_gw")
        .ok_or("missing orig node")?;
    assert_eq!(gw_copy.parent.as_deref(), Some(c_copy_id.as_str()));
    assert_eq!(gw_copy.iac, gw_orig.iac);
    assert_eq!(gw_copy.pricing, gw_orig.pricing);
    assert_eq!(gw_copy.aws_ref, gw_orig.aws_ref);
    assert_eq!(gw_copy.custom_data, gw_orig.custom_data);
    assert_eq!(gw_copy.metadata, gw_orig.metadata);
    assert_eq!(gw_copy.icon_ref, gw_orig.icon_ref);
    assert_eq!(gw_copy.catalog_ref, gw_orig.catalog_ref);
    assert_eq!(
        gw_copy
            .simulation
            .as_ref()
            .and_then(|s| s.endpoints.first())
            .and_then(|ep| ep.target_node_id.as_deref()),
        Some(fn_copy_id.as_str())
    );

    assert_eq!(res.duplicated_edge_ids.len(), 1);
    let e_copy = p0
        .topology
        .edges
        .iter()
        .find(|e| e.id == res.duplicated_edge_ids[0])
        .ok_or("missing copied edge")?;
    assert_eq!(e_copy.from, *gw_copy_id);
    assert_eq!(e_copy.to, *fn_copy_id);
    assert_eq!(
        e_copy.description.as_deref(),
        Some("Sync invoke over IAM-signed request")
    );
    assert_eq!(e_copy.iac_dependency, Some(true));
    assert!(e_copy
        .style
        .as_ref()
        .is_some_and(|s| s.dashed && s.animated));
    assert!(e_copy.simulation_action.is_some());

    let c_ovr = p0
        .layout_overrides
        .containers
        .get(c_copy_id)
        .ok_or("missing copied container pin")?;
    assert!(c_ovr.pinned);
    assert_eq!(c_ovr.x, Some(140.0));
    assert_eq!(c_ovr.y, Some(160.0));
    assert_eq!(c_ovr.w, Some(340.0));
    assert_eq!(c_ovr.h, Some(220.0));
    assert_eq!(c_ovr.layer_id.as_deref(), Some("layer_1"));

    let n_ovr = p0
        .layout_overrides
        .nodes
        .get(gw_copy_id)
        .ok_or("missing copied node pin")?;
    assert!(n_ovr.pinned);
    assert_eq!(n_ovr.x, Some(180.0));
    assert_eq!(n_ovr.y, Some(220.0));
    Ok(())
}

#[test]
fn cross_page_snapshot_paste_clears_uncopied_parent_with_fidelity_warning_and_rolls_back_on_failures(
) -> Result<(), Box<dyn std::error::Error>> {
    let repo = InMemoryRepo::new();
    let entropy = SeqEntropy(std::sync::atomic::AtomicU8::new(1));
    let policy = DefaultApprovalPolicy;
    let lifecycle =
        DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let ws = CanvasEditService::new(lifecycle.clone());
    let catalog = embedded_catalog()?;
    let guard = verifier();
    let doc = rich_doc()?;

    lifecycle.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::CanvasUser,
        summary: "init",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_700_000_000,
    })?;

    let c_orig = doc.pages[0]
        .topology
        .containers
        .iter()
        .find(|c| c.id == "comp_api_tier")
        .ok_or("missing comp")?
        .clone();
    let gw_orig = doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "api_gw")
        .ok_or("missing gw")?
        .clone();
    let fn_orig = doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "worker_fn")
        .ok_or("missing fn")?
        .clone();
    let edge_orig = doc.pages[0]
        .topology
        .edges
        .iter()
        .find(|e| e.id == "edge_api_worker")
        .ok_or("missing edge")?
        .clone();

    let mut pin_positions = BTreeMap::new();
    pin_positions.insert(
        "api_gw".to_string(),
        DuplicatePinRect {
            x: 140.0,
            y: 180.0,
            w: None,
            h: None,
        },
    );

    // Cross-page paste onto page_2: comp_api_tier had parent = vpc_1 (not on page_2) -> cleared with warning,
    // while api_gw keeps remapped parent = comp_api_tier_copy!
    let res = ws.duplicate_elements_atomic(
        &doc.meta.id,
        &DuplicateElementsRequest {
            expected_document_revision: 0,
            source_page_id: Some("page_main".to_string()),
            target_page_id: Some("page_2".to_string()),
            selected_container_ids: vec![],
            selected_node_ids: vec![],
            snapshot: Some(DuplicateSnapshotPayload {
                containers: vec![c_orig.clone()],
                nodes: vec![gw_orig.clone(), fn_orig.clone()],
                edges: vec![edge_orig.clone()],
                pin_positions: pin_positions.clone(),
            }),
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 2,
            request_id: Some("paste-p2".to_string()),
        },
        &catalog,
        &ApprovalActor::CanvasUser,
        1_700_000_010,
        &NeverCancelled,
    )?;

    assert_eq!(res.document.document_revision, 1);
    assert_eq!(res.fidelity_warnings.len(), 1);
    assert!(res.fidelity_warnings[0].contains("cleared missing parent"));
    let p2 = &res.document.pages[1];
    let c_p2 = &p2.topology.containers[0];
    assert_eq!(c_p2.parent, None);
    let gw_p2 = p2
        .topology
        .nodes
        .iter()
        .find(|n| n.id == res.id_map["api_gw"])
        .ok_or("missing gw on p2")?;
    assert_eq!(gw_p2.parent.as_deref(), Some(c_p2.id.as_str()));
    assert_eq!(gw_p2.iac, gw_orig.iac);
    assert_eq!(gw_p2.pricing, gw_orig.pricing);
    assert_eq!(gw_p2.custom_data, gw_orig.custom_data);
    let n_ovr = p2
        .layout_overrides
        .nodes
        .get(&res.id_map["api_gw"])
        .ok_or("missing pin on p2")?;
    assert_eq!(n_ovr.x, Some(220.0)); // 140 + 40 * 2
    assert_eq!(n_ovr.y, Some(260.0)); // 180 + 40 * 2

    let versions_before_fail = repo.version_count(&doc.meta.id);
    let audits_before_fail = repo.audit_events().len();

    // CAS mismatch -> EditGateConflict, zero side effects
    let cas_err = ws.duplicate_elements_atomic(
        &doc.meta.id,
        &DuplicateElementsRequest {
            expected_document_revision: 0, // stale (now at 1)
            source_page_id: None,
            target_page_id: Some("page_2".to_string()),
            selected_container_ids: vec![],
            selected_node_ids: vec![],
            snapshot: Some(DuplicateSnapshotPayload {
                containers: vec![],
                nodes: vec![gw_orig.clone()],
                edges: vec![],
                pin_positions: BTreeMap::new(),
            }),
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 1,
            request_id: None,
        },
        &catalog,
        &ApprovalActor::CanvasUser,
        1_700_000_020,
        &NeverCancelled,
    );
    assert!(matches!(
        cas_err,
        Err(ApplicationError::EditGateConflict { .. })
    ));

    // Validation failure: pasting a PrivateSubnet directly into root without VPC -> ValidationBlocked, zero side effects
    let mut bad_subnet = c_orig;
    bad_subnet.id = "priv_sub".to_string();
    bad_subnet.kind = ContainerKind::PrivateSubnet;
    bad_subnet.parent = None;
    let val_err = ws.duplicate_elements_atomic(
        &doc.meta.id,
        &DuplicateElementsRequest {
            expected_document_revision: 1,
            source_page_id: None,
            target_page_id: Some("page_2".to_string()),
            selected_container_ids: vec![],
            selected_node_ids: vec![],
            snapshot: Some(DuplicateSnapshotPayload {
                containers: vec![bad_subnet],
                nodes: vec![],
                edges: vec![],
                pin_positions: BTreeMap::new(),
            }),
            offset_x: 40.0,
            offset_y: 40.0,
            paste_count: 1,
            request_id: None,
        },
        &catalog,
        &ApprovalActor::CanvasUser,
        1_700_000_025,
        &NeverCancelled,
    );
    assert!(matches!(
        val_err,
        Err(ApplicationError::ValidationBlocked { .. })
    ));
    assert_eq!(repo.version_count(&doc.meta.id), versions_before_fail);
    assert_eq!(repo.audit_events().len(), audits_before_fail);
    assert_eq!(
        repo.get_document(&doc.meta.id)?
            .ok_or("missing doc")?
            .document_revision,
        1
    );
    Ok(())
}

#[test]
fn update_edge_duplicate_returns_authoritative_app_duplicate_edge(
) -> Result<(), Box<dyn std::error::Error>> {
    let repo = InMemoryRepo::new();
    let entropy = SeqEntropy(std::sync::atomic::AtomicU8::new(1));
    let policy = DefaultApprovalPolicy;
    let lifecycle =
        DocumentLifecycleService::new(&repo, &repo, &repo, &repo, &repo, &policy, &entropy);
    let ws = CanvasEditService::new(lifecycle.clone());
    let catalog = embedded_catalog()?;
    let guard = verifier();
    let mut doc = rich_doc()?;
    doc.pages[0].topology.edges.push(Edge {
        id: "edge_reverse_worker".to_string(),
        from: "worker_fn".to_string(),
        to: "api_gw".to_string(),
        label: Some("Invoke".to_string()),
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::EventTrigger),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    });

    lifecycle.save_document(SaveDocumentRequest {
        expected_revision: None,
        doc: &doc,
        catalog: &catalog,
        actor: &ApprovalActor::CanvasUser,
        summary: "init",
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_700_000_000,
    })?;
    let topo_fp = fingerprint_topology(&doc)?;
    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: CURRENT_PATCH_VERSION,
        document_revision: None,
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: topo_fp,
        base_full_fingerprint: None,
        summary: "Reverse edge into duplicate".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "rev-dup".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "edge_reverse_worker".to_string(),
            changes: EdgeChanges {
                from: Some("api_gw".to_string()),
                to: Some("worker_fn".to_string()),
                ..Default::default()
            },
        }],
    };
    let err = ws.apply_topology_command(ApplyTopologyCommandRequest {
        document_id: &doc.meta.id,
        expected_revision: 0,
        patch: &patch,
        catalog: &catalog,
        actor: &ApprovalActor::CanvasUser,
        approval_token: None,
        verifier: &guard,
        now_epoch_secs: 1_700_000_010,
    });
    assert!(matches!(
        err,
        Err(ApplicationError::Conflict {
            code: "APP_DUPLICATE_EDGE",
            ..
        })
    ));
    Ok(())
}
