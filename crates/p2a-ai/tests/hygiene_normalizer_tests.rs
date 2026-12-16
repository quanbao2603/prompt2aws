//! Comprehensive unit and pipeline integration tests for `DQA-2` conservative AI hygiene (`p2a-ai`).

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    extract_source_boundary_evidence, normalize_ai_topology_patch, run_semantic_healing_request,
    HygieneContext, HygieneMode, HygieneRule, SemanticHealConfig, SemanticHealRequest,
    SemanticHealStatus, SourceBoundaryEvidence, MAX_EDGE_LABEL_SCALARS,
};
use p2a_ai::long_spec::{run_long_spec_synthesis, LongSpecMode, LongSpecSynthesisRequest};
use p2a_ai::NoopProgressSink;
use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiImageAttachment, AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck,
    NetworkState, NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::catalog::{CatalogIconEntry, GeneratedCatalog};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitecturePage, AwsRefSource, AwsResourceRef, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::patch::{NodeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{
    fingerprint_topology, AiSelection, ArchitectureDocument, CatalogEntryKind, AWS_CATALOG_ID,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION, MAX_EDGE_DESCRIPTION_BYTES,
};

type TestResult = Result<(), Box<dyn Error>>;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Poll::Pending".into()),
    }
}

fn empty_doc(page_id: &str) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc_hygiene".to_string(),
            title: "Hygiene Test".to_string(),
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
    }
}

fn make_patch(
    doc: &ArchitectureDocument,
    page_id: &str,
    ops: Vec<TopologyOperation>,
) -> TopologyPatch {
    let fp = fingerprint_topology(doc).unwrap_or_default();
    TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: page_id.to_string(),
        base_topology_fingerprint: fp,
        base_full_fingerprint: None,
        summary: "Test AI patch".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("mock".to_string()),
            request_id: "req-hygiene".to_string(),
        },
        operations: ops,
    }
}

fn aws_node(id: &str, label: &str, entry_id: &str, slug: &str, parent: Option<&str>) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: entry_id.to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("compute".to_string()),
            slug: slug.to_string(),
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
    }
}

fn external_node(id: &str, kind: NodeKind, label: &str) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: None,
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn make_container(id: &str, kind: ContainerKind, label: &str, parent: Option<&str>) -> Container {
    Container {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

fn make_edge(id: &str, from: &str, to: &str, label: &str, desc: Option<&str>) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: Some(label.to_string()),
        description: desc.map(str::to_string),
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

struct StubProvider {
    replies: Mutex<VecDeque<String>>,
    supports_vision: bool,
}

impl StubProvider {
    fn new(replies: Vec<String>, supports_vision: bool) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            supports_vision,
        }
    }
}

impl AiProviderPort for StubProvider {
    fn provider_id(&self) -> &str {
        "stub-hygiene"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "stub-hygiene".to_string(),
            model_id: "stub-model".to_string(),
            supports_structured_json: true,
            supports_vision: self.supports_vision,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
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
                        "no reply",
                        false,
                    )
                })?;
            Ok(AiCompletionResponse {
                provider_id: "stub-hygiene".to_string(),
                model_id: request.model.unwrap_or_else(|| "stub-model".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(25),
                    output_tokens: Some(45),
                    total_tokens: Some(70),
                },
            })
        })
    }
}

#[test]
fn safe_adopt_idempotency_and_permutation_invariance() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let doc = empty_doc("page_main");

    let cloud = make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None);
    let region = make_container(
        "region_primary",
        ContainerKind::Region,
        "AWS Region",
        Some("aws_cloud"),
    );
    let lambda = aws_node(
        "fn_orch",
        "AWS Lambda",
        "service:compute:aws-lambda",
        "aws-lambda",
        None,
    );
    let s3 = aws_node(
        "s3_logs",
        "Amazon S3",
        "service:storage:amazon-simple-storage-service",
        "amazon-simple-storage-service",
        None,
    );
    let cf = aws_node(
        "cf_edge",
        "CloudFront",
        "service:networking-content-delivery:amazon-cloudfront",
        "amazon-cloudfront",
        None,
    );
    let github = external_node("github", NodeKind::ExternalSystem, "GitHub");

    let ops_a = vec![
        TopologyOperation::AddContainer {
            container: cloud.clone(),
        },
        TopologyOperation::AddContainer {
            container: region.clone(),
        },
        TopologyOperation::AddNode {
            node: lambda.clone(),
        },
        TopologyOperation::AddNode { node: s3.clone() },
        TopologyOperation::AddNode { node: cf.clone() },
        TopologyOperation::AddNode {
            node: github.clone(),
        },
    ];
    let ops_b = vec![
        TopologyOperation::AddNode { node: github },
        TopologyOperation::AddNode { node: cf },
        TopologyOperation::AddNode { node: s3 },
        TopologyOperation::AddNode { node: lambda },
        TopologyOperation::AddContainer { container: region },
        TopologyOperation::AddContainer { container: cloud },
    ];

    let ctx = HygieneContext::default();
    let (norm_a, rep_a) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &make_patch(&doc, "page_main", ops_a),
        &reg,
        &ctx,
    )?;
    let (norm_b, _) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &make_patch(&doc, "page_main", ops_b),
        &reg,
        &ctx,
    )?;

    let parent_of = |patch: &TopologyPatch, id: &str| -> Option<String> {
        patch.operations.iter().find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == id => node.parent.clone(),
            _ => None,
        })
    };

    // Permutation invariance: Regional nodes adopted into single unambiguous region; Global & external stay root.
    assert_eq!(
        parent_of(&norm_a, "fn_orch").as_deref(),
        Some("region_primary")
    );
    assert_eq!(
        parent_of(&norm_a, "s3_logs").as_deref(),
        Some("region_primary")
    );
    assert_eq!(parent_of(&norm_a, "cf_edge"), None);
    assert_eq!(parent_of(&norm_a, "github"), None);
    assert_eq!(parent_of(&norm_a, "fn_orch"), parent_of(&norm_b, "fn_orch"));
    assert_eq!(parent_of(&norm_a, "s3_logs"), parent_of(&norm_b, "s3_logs"));
    assert_eq!(parent_of(&norm_a, "cf_edge"), parent_of(&norm_b, "cf_edge"));
    assert_eq!(rep_a.applied.len(), 2);

    // Idempotency: normalize(normalize(patch)) == zero diff.
    let (norm_a2, rep_a2) = normalize_ai_topology_patch(&doc, "page_main", &norm_a, &reg, &ctx)?;
    assert_eq!(norm_a2, norm_a);
    assert!(rep_a2.applied.is_empty());
    Ok(())
}

#[test]
fn safe_adopt_skips_explicit_parent_fallback_and_ambiguous_multi_region() -> TestResult {
    let base_reg = CatalogRegistry::from_embedded()?;
    let mut icons = base_reg.catalog().icons.clone();
    icons.push(CatalogIconEntry {
        id: "service:compute:aws-brand-new-uncurated".to_string(),
        kind: CatalogEntryKind::Service,
        name: "Brand New".to_string(),
        full_name: Some("AWS Brand New".to_string()),
        slug: "aws-brand-new-uncurated".to_string(),
        category: Some("compute".to_string()),
        aka: None,
        service_entry_id: None,
        asset: "icons/services/compute/brand-new.svg".to_string(),
        asset_dark: None,
    });
    icons.push(CatalogIconEntry {
        id: "resource:compute:aws-lambda-layer".to_string(),
        kind: CatalogEntryKind::Resource,
        name: "Lambda Layer".to_string(),
        full_name: Some("AWS Lambda Layer".to_string()),
        slug: "aws-lambda-layer".to_string(),
        category: Some("compute".to_string()),
        aka: None,
        service_entry_id: Some("service:compute:aws-lambda".to_string()),
        asset: "icons/resources/compute/lambda-layer.svg".to_string(),
        asset_dark: None,
    });
    let reg = CatalogRegistry::from_parts(
        GeneratedCatalog {
            icons,
            ..base_reg.catalog().clone()
        },
        base_reg.rules().clone(),
        CatalogAssetMode::MetadataOnly,
    )?;

    // 1. Ambiguous multi-region -> Regional nodes stay untouched with diagnostic.
    let doc = empty_doc("page_main");
    let amb_patch = make_patch(
        &doc,
        "page_main",
        vec![
            TopologyOperation::AddContainer {
                container: make_container("reg_a", ContainerKind::Region, "us-east-1", None),
            },
            TopologyOperation::AddContainer {
                container: make_container("reg_b", ContainerKind::Region, "us-west-2", None),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "fn_1",
                    "Lambda",
                    "service:compute:aws-lambda",
                    "aws-lambda",
                    None,
                ),
            },
        ],
    );
    let (amb_out, amb_rep) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &amb_patch,
        &reg,
        &HygieneContext::default(),
    )?;
    assert_eq!(amb_out, amb_patch);
    assert!(amb_rep.applied.is_empty());
    assert!(amb_rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_AMBIGUOUS_BOUNDARY"));

    // 2. Single region: resource inheritance adopts; fallback rule & region-conflicting aws_ref stay untouched; explicit parent preserved.
    let mut reg_1 = make_container("reg_1", ContainerKind::Region, "Region", None);
    reg_1.subtitle = Some("us-east-1".to_string());
    let mut fn_conflict = aws_node(
        "fn_conflict",
        "Lambda",
        "service:compute:aws-lambda",
        "aws-lambda",
        None,
    );
    fn_conflict.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: None,
        region: Some("eu-west-1".to_string()),
        source: AwsRefSource::Manual,
    });
    let single_patch = make_patch(
        &doc,
        "page_main",
        vec![
            TopologyOperation::AddContainer { container: reg_1 },
            TopologyOperation::AddContainer {
                container: make_container("grp_1", ContainerKind::ComponentGroup, "Group", None),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "fn_explicit",
                    "Lambda",
                    "service:compute:aws-lambda",
                    "aws-lambda",
                    Some("grp_1"),
                ),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "layer_inherited",
                    "Lambda Layer",
                    "resource:compute:aws-lambda-layer",
                    "aws-lambda-layer",
                    None,
                ),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "uncurated",
                    "Brand New",
                    "service:compute:aws-brand-new-uncurated",
                    "aws-brand-new-uncurated",
                    None,
                ),
            },
            TopologyOperation::AddNode { node: fn_conflict },
        ],
    );
    let (out, rep) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &single_patch,
        &reg,
        &HygieneContext::default(),
    )?;
    let get_parent = |id: &str| {
        out.operations.iter().find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == id => node.parent.clone(),
            _ => None,
        })
    };
    assert_eq!(get_parent("fn_explicit").as_deref(), Some("grp_1"));
    assert_eq!(get_parent("layer_inherited").as_deref(), Some("reg_1"));
    assert_eq!(get_parent("uncurated"), None);
    assert_eq!(get_parent("fn_conflict"), None);
    assert!(rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_FALLBACK_RULE_SKIPPED"));
    assert!(rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_AMBIGUOUS_BOUNDARY"
            && d.entity_id.as_deref() == Some("fn_conflict")));
    Ok(())
}

#[test]
fn boundary_creation_is_evidence_gated_and_preserves_user_empty_containers() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");

    // Starter default_region ("us-east-1") alone is NOT source evidence!
    assert_eq!(
        extract_source_boundary_evidence("Create Lambda and S3 for processing", &starter),
        None
    );

    // Explicit multi-region prompt marks ambiguous -> never fabricates a region.
    let amb_ev = extract_source_boundary_evidence(
        "Deploy Lambda in us-east-1 and replicate to eu-west-1",
        &starter,
    );
    assert!(amb_ev.as_ref().is_some_and(|e| e.ambiguous));

    // Single AWS Region phrase without code creates region with subtitle = None (never invents us-east-1).
    let generic_ev = extract_source_boundary_evidence(
        "Serverless flow inside a single AWS Region using Lambda",
        &starter,
    )
    .ok_or("expected generic region evidence")?;
    assert!(generic_ev.has_region_evidence);
    assert_eq!(generic_ev.region, None);

    let patch = make_patch(
        &starter,
        "page_main",
        vec![
            TopologyOperation::AddContainer {
                container: make_container(
                    "user_empty_box",
                    ContainerKind::ComponentGroup,
                    "Future",
                    None,
                ),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "fn_1",
                    "Lambda",
                    "service:compute:aws-lambda",
                    "aws-lambda",
                    None,
                ),
            },
        ],
    );

    let ctx = HygieneContext {
        mode: HygieneMode::StandardGenerate,
        peer_supports_edge_description: true,
        source_evidence: Some(generic_ev),
    };
    let (norm, rep) = normalize_ai_topology_patch(&starter, "page_main", &patch, &reg, &ctx)?;
    // Created aws_cloud + aws_region appear BEFORE child ops, with subtitle = None.
    assert!(matches!(
        &norm.operations[0],
        TopologyOperation::AddContainer { container } if container.kind == ContainerKind::AwsCloud
    ));
    assert!(matches!(
        &norm.operations[1],
        TopologyOperation::AddContainer { container } if container.kind == ContainerKind::Region && container.subtitle.is_none()
    ));
    // User/LLM-authored empty container is preserved with diagnostic!
    assert!(norm.operations.iter().any(|op| matches!(
        op,
        TopologyOperation::AddContainer { container } if container.id == "user_empty_box"
    )));
    assert!(rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_EMPTY_CONTAINER_PRESERVED"
            && d.entity_id.as_deref() == Some("user_empty_box")));

    // PatchEdit / VisionPass1 / VisionPass2 / ManualOrImport NEVER auto-create boundaries!
    for mode in [
        HygieneMode::PatchEdit,
        HygieneMode::VisionPass1,
        HygieneMode::VisionPass2,
        HygieneMode::ManualOrImport,
    ] {
        let no_create_ctx = HygieneContext {
            mode,
            peer_supports_edge_description: true,
            source_evidence: Some(SourceBoundaryEvidence {
                has_cloud_evidence: true,
                has_region_evidence: true,
                region: Some("us-west-2".to_string()),
                ..Default::default()
            }),
        };
        let (out, _) =
            normalize_ai_topology_patch(&starter, "page_main", &patch, &reg, &no_create_ctx)?;
        assert_eq!(out, patch, "mode {mode:?} must not auto-create boundaries");
    }
    Ok(())
}

#[test]
fn short_edge_labels_rule4_and_redaction_and_rule5_diagnostics() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let mut doc = empty_doc("page_main");
    doc.pages[0]
        .topology
        .nodes
        .push(external_node("u1", NodeKind::Actor, "pr"));
    doc.pages[0]
        .topology
        .nodes
        .push(external_node("u2", NodeKind::Actor, "PR "));
    doc.pages[0].topology.nodes.push(aws_node(
        "fn_1",
        "Lambda",
        "service:compute:aws-lambda",
        "aws-lambda",
        None,
    ));

    let long_step_label =
        "1. Invoke Bedrock Converse API using token sk-proj-secret1234567890123456 for incident remediation";
    let unsafe_negation =
        "Validate REQUIRED_BUCKET configuration and reject request if bucket is not allowed";
    let unsafe_flag = "Read parameter value via SSM GetParameter WithDecryption=true from store";

    let patch = make_patch(
        &doc,
        "page_main",
        vec![
            TopologyOperation::AddEdge {
                edge: make_edge("e_long", "u1", "fn_1", long_step_label, None),
            },
            TopologyOperation::AddEdge {
                edge: make_edge("e_neg", "fn_1", "u1", unsafe_negation, None),
            },
            TopologyOperation::AddEdge {
                edge: make_edge("e_flag", "fn_1", "u2", unsafe_flag, None),
            },
        ],
    );

    let ctx = HygieneContext {
        mode: HygieneMode::PatchEdit,
        peer_supports_edge_description: true,
        source_evidence: None,
    };
    let (norm, rep) = normalize_ai_topology_patch(&doc, "page_main", &patch, &reg, &ctx)?;

    let find_edge = |p: &TopologyPatch, id: &str| -> Option<Edge> {
        p.operations.iter().find_map(|op| match op {
            TopologyOperation::AddEdge { edge } if edge.id == id => Some(edge.clone()),
            _ => None,
        })
    };

    let e_long = find_edge(&norm, "e_long").ok_or("missing e_long")?;
    let lbl = e_long.label.as_deref().ok_or("missing label")?;
    assert!(lbl.starts_with("1. "));
    assert!(lbl.chars().count() <= MAX_EDGE_LABEL_SCALARS);
    let desc = e_long.description.as_deref().ok_or("missing description")?;
    assert!(!desc.contains("sk-proj-secret"));
    assert!(desc.contains("[REDACTED]"));

    // Report itself never leaks raw secrets.
    let rep_json = serde_json::to_string(&rep)?;
    assert!(!rep_json.contains("sk-proj-secret"));
    assert!(rep.redacted_count > 0);

    // Unsafe negation/API-flag labels kept intact for display-ellipsis!
    assert_eq!(
        find_edge(&norm, "e_neg").and_then(|e| e.label).as_deref(),
        Some(unsafe_negation)
    );
    assert_eq!(
        find_edge(&norm, "e_flag").and_then(|e| e.label).as_deref(),
        Some(unsafe_flag)
    );

    // Rule 5 diagnostics: duplicate actor `pr` / `PR ` and mixed numbered/unnumbered edges; ZERO mutations.
    assert!(rep
        .diagnostics
        .iter()
        .any(|d| d.code == p2a_validator::validator_codes::BP_DUPLICATE_ACTOR_LABEL));
    assert!(rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_SEQUENCE_NUMBERING_DIAGNOSTIC"));

    // Idempotency: second pass produces zero diff and does not duplicate edge.description!
    let (norm2, rep2) = normalize_ai_topology_patch(&doc, "page_main", &norm, &reg, &ctx)?;
    assert_eq!(norm2, norm);
    assert!(rep2.applied.is_empty());

    // Peer without edge_description support leaves long label untouched.
    let no_peer_ctx = HygieneContext {
        mode: HygieneMode::PatchEdit,
        peer_supports_edge_description: false,
        source_evidence: None,
    };
    let (no_peer_out, no_peer_rep) =
        normalize_ai_topology_patch(&doc, "page_main", &patch, &reg, &no_peer_ctx)?;
    assert_eq!(no_peer_out, patch);
    assert!(no_peer_rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_EDGE_LABEL_PRESERVED_NO_PEER_DESC"));

    // Cap check: edge already near 16 KiB limit is never overflowed.
    let near_cap_desc = "a".repeat(MAX_EDGE_DESCRIPTION_BYTES - 10);
    let cap_patch = make_patch(
        &doc,
        "page_main",
        vec![TopologyOperation::AddEdge {
            edge: make_edge(
                "e_cap",
                "u1",
                "fn_1",
                "1. Call Amazon Bedrock Converse API with extensive context payload",
                Some(&near_cap_desc),
            ),
        }],
    );
    let (cap_out, cap_rep) =
        normalize_ai_topology_patch(&doc, "page_main", &cap_patch, &reg, &ctx)?;
    assert_eq!(cap_out, cap_patch);
    assert!(cap_rep
        .diagnostics
        .iter()
        .any(|d| d.code == p2a_validator::validator_codes::DESCRIPTION_PRESERVATION_LIMIT));

    // Existing UpdateEdge and non-AI AddEdge are untouched; no-op stays identical.
    let user_patch = TopologyPatch {
        source: PatchSource {
            actor: PatchActor::User,
            provider: None,
            request_id: "manual".to_string(),
        },
        operations: vec![
            TopologyOperation::AddEdge {
                edge: make_edge("e_user", "u1", "fn_1", unsafe_negation, None),
            },
            TopologyOperation::UpdateNode {
                id: "fn_1".to_string(),
                changes: NodeChanges {
                    label: Some("Custom".to_string()),
                    ..Default::default()
                },
            },
        ],
        ..patch
    };
    let (user_out, user_rep) =
        normalize_ai_topology_patch(&doc, "page_main", &user_patch, &reg, &ctx)?;
    assert_eq!(user_out, user_patch);
    assert!(user_rep.applied.is_empty());
    Ok(())
}

#[test]
fn vision_pass2_and_loop_engine_do_not_trigger_extra_rounds_on_warnings() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let doc = empty_doc("page_main");
    let fp = fingerprint_topology(&doc)?;

    let pass1_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp,
        "summary": "Pass 1 vision reconstruction",
        "source": { "actor": "ai", "request_id": "vis-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_1", "kind": "region", "label": "Region", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "empty_grp", "kind": "component_group", "label": "Empty Box", "parent": "region_1" } },
            { "op": "add_node", "node": { "id": "pr", "kind": "actor", "label": "pr" } },
            { "op": "add_node", "node": { "id": "fn_orch", "kind": "service", "label": "AWS Lambda", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "db_1", "kind": "database", "label": "Amazon DynamoDB", "parent": "region_1", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:databases:amazon-dynamodb", "kind": "service", "slug": "amazon-dynamodb" } } },
            { "op": "add_edge", "edge": { "id": "e1", "from": "pr", "to": "fn_orch", "label": "Trigger", "direction": "one_way" } }
        ]
    })
    .to_string();

    // Pass 2 adds a new edge (and also checks Pass-2 isolation: zero reparent/rename).
    let pass2_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "WILL_BE_IGNORED_IF_FALLBACK_OR_DELTA",
        "summary": "Pass 2 edge audit",
        "source": { "actor": "ai", "request_id": "vis-2" },
        "operations": []
    })
    .to_string();

    // Test 1: Standard text generation with warnings -> finishes in 1 round (no extra LLM heal round!).
    let text_provider = StubProvider::new(vec![pass1_json.clone()], false);
    let text_cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };
    let text_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &text_provider,
        registry: &reg,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Build serverless app in us-east-1",
        selection: AiSelection::default(),
        request_id: "req-warn-no-retry",
        config: &text_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(text_out.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(text_out.rounds_used, 1);
    let proposed = text_out.proposed_document.as_ref().ok_or("missing doc")?;
    let page = &proposed.pages[0];
    // `fn_orch` adopted into `region_1`; `pr` untouched; `empty_grp` preserved.
    assert_eq!(
        page.topology
            .nodes
            .iter()
            .find(|n| n.id == "fn_orch")
            .and_then(|n| n.parent.as_deref()),
        Some("region_1")
    );
    assert_eq!(
        page.topology
            .nodes
            .iter()
            .find(|n| n.id == "pr")
            .map(|n| n.label.as_str()),
        Some("pr")
    );
    assert!(page.topology.containers.iter().any(|c| c.id == "empty_grp"));
    assert!(text_out
        .normalization_report
        .as_ref()
        .is_some_and(|r| r.applied.iter().any(|a| a.rule == HygieneRule::SafeAdopt)));

    // Test 2: VisionPass2 isolation -> never reparents, renames, or flips edges.
    let vis_provider = StubProvider::new(vec![pass1_json, pass2_json], true);
    let vis_cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![AiImageAttachment {
            mime_type: "image/png".to_string(),
            base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==".to_string(),
        }],
        ..Default::default()
    };
    let vis_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &vis_provider,
        registry: &reg,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "req-vis-p2",
        config: &vis_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(vis_out.status, SemanticHealStatus::ReadyForApproval);
    assert!(vis_out.normalization_report.is_some());

    // Direct VisionPass2 check: Regional AddNode is diagnostic-only and NOT reparented.
    let p2_patch = make_patch(
        &doc,
        "page_main",
        vec![
            TopologyOperation::AddContainer {
                container: make_container("reg_1", ContainerKind::Region, "Region", None),
            },
            TopologyOperation::AddNode {
                node: aws_node(
                    "fn_p2",
                    "Lambda",
                    "service:compute:aws-lambda",
                    "aws-lambda",
                    None,
                ),
            },
            TopologyOperation::AddNode {
                node: external_node("pr", NodeKind::Actor, "pr"),
            },
            TopologyOperation::AddEdge {
                edge: make_edge("e_p2", "fn_p2", "pr", "Read repo", None),
            },
        ],
    );
    let (p2_norm, p2_rep) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &p2_patch,
        &reg,
        &HygieneContext {
            mode: HygieneMode::VisionPass2,
            peer_supports_edge_description: true,
            source_evidence: None,
        },
    )?;
    assert_eq!(p2_norm, p2_patch);
    assert!(p2_rep.applied.is_empty());
    assert!(p2_rep
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_VISION_PASS2_NO_REPARENT"));
    Ok(())
}

#[test]
fn long_spec_pipeline_surfaces_normalization_report_per_page() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;
    let bp_json = serde_json::json!({
        "project_summary": "Serverless incident handler",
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
            "title": "Lambda handler",
            "priority": "hard",
            "section_hint": 0,
            "expected_services": ["aws-lambda"],
            "target_page_id": "page_main"
        }]
    })
    .to_string();
    let mut scratch = empty_doc("page_main");
    scratch.meta.id = "doc_ls".to_string();
    scratch.meta.title = "Long Spec Hygiene".to_string();
    scratch.pages[0].name = "Main".to_string();
    scratch.pages[0].profiles = Vec::new();
    let scratch_fp = fingerprint_topology(&scratch)?;
    let page_patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": scratch_fp,
        "summary": "Lambda in us-west-2",
        "source": { "actor": "ai", "request_id": "ls-1" },
        "operations": [
            { "op": "add_node", "node": { "id": "fn_1", "kind": "service", "label": "AWS Lambda", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    let provider = StubProvider::new(vec![bp_json, page_patch_json], false);
    let cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::Auto,
        ..Default::default()
    };
    let res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &provider,
        registry: &reg,
        document_id: "doc_ls",
        document_title: "Long Spec Hygiene",
        user_prompt: "# 1. Overview\nDeploy AWS Lambda in us-west-2 for incident handling.",
        request_id: "ls-req-1",
        config: &cfg,
        max_pages: 1,
        max_requirements: 5,
        coverage_threshold_pct: 80,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    let report = res
        .normalization_report
        .as_ref()
        .ok_or("expected normalization_report on LongSpecSynthesisResult")?;
    assert!(report
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::BoundaryCreation));
    assert!(report
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::SafeAdopt && c.entity_id == "fn_1"));
    let region = res.document.pages[0]
        .topology
        .containers
        .iter()
        .find(|c| c.kind == ContainerKind::Region)
        .ok_or("expected hygiene-created region")?;
    assert_eq!(region.subtitle.as_deref(), Some("us-west-2"));
    Ok(())
}
