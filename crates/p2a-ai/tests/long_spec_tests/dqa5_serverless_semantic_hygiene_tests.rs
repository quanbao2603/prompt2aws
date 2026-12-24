//! DQA-5 Semantic & Hygiene Regression Suite (`p2a-ai`).
//!
//! Covers `documents/plans/update/web_local.md` §3.5.1–§3.5.3:
//! 1. Semantic Layer: `serverless_incident_remediation.md` driven via deterministic stubbed
//!    `AiProviderPort` through `run_semantic_healing_request` and `run_long_spec_synthesis`.
//! 2. Hygiene Layer: Safe adoption, short edge labels, redaction, actor/direction preservation,
//!    idempotency, permutation invariance, Unicode NFC/NFD/CJK/ZWJ, and XML-like plain text.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    extract_source_boundary_evidence, normalize_ai_topology_patch, run_semantic_healing_request,
    HygieneContext, HygieneMode, HygieneRule, SemanticHealConfig, SemanticHealRequest,
    SemanticHealStatus, MAX_EDGE_LABEL_SCALARS,
};
use p2a_ai::long_spec::{
    audit_requirements_coverage, run_long_spec_synthesis, ArchitectureBlueprint,
    CoverageItemStatus, LongSpecMode, LongSpecSynthesisRequest, PlannedPage, RequirementPriority,
    SpecRequirement,
};
use p2a_ai::{extract_and_parse_wire_patch, NoopProgressSink, SYSTEM_PROMPT_VERSION};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::layout::{LayoutOverrides, NodeLayoutOverride};
use p2a_schema::model::{
    ArchitecturePage, CatalogRef, Container, ContainerKind, DocumentMeta, Edge, EdgeDirection,
    FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::patch::{PatchActor, PatchSource, TopologyOperation, TopologyPatch};
use p2a_schema::{
    fingerprint_topology, parse_yaml, AiSelection, ArchitectureDocument, CatalogEntryKind,
    AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};
use serde_json::{json, Value};

const SERVERLESS_SPEC_MD: &str =
    include_str!("../../../../fixtures/long_spec/serverless_incident_remediation.md");
const SERVERLESS_CANONICAL_YAML: &str =
    include_str!("../../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

type TestResult = Result<(), Box<dyn Error>>;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Poll::Pending on synchronous stub".into()),
    }
}

#[derive(Clone)]
struct RecordedCall {
    system_prompt: String,
    user_prompt: String,
    max_output_tokens: u32,
}

enum StubStep {
    PatchFromDocOps(Value),
    Raw(String),
}

struct DeterministicStubProvider {
    steps: Mutex<VecDeque<StubStep>>,
    recorded: Mutex<Vec<RecordedCall>>,
    max_context_bytes: usize,
}

impl DeterministicStubProvider {
    fn new(steps: Vec<StubStep>) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            recorded: Mutex::new(Vec::new()),
            max_context_bytes: 128 * 1024,
        }
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.recorded.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl AiProviderPort for DeterministicStubProvider {
    fn provider_id(&self) -> &str {
        "dqa5-deterministic-stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "dqa5-deterministic-stub".to_string(),
            model_id: "stub-semantic-1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: self.max_context_bytes,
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
            if let Ok(mut guard) = self.recorded.lock() {
                guard.push(RecordedCall {
                    system_prompt: request.system_prompt.clone(),
                    user_prompt: request.user_prompt.clone(),
                    max_output_tokens: request.max_output_tokens,
                });
            }
            let step = self
                .steps
                .lock()
                .map_err(|_| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "stub mutex poisoned",
                        false,
                    )
                })?
                .pop_front()
                .ok_or_else(|| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "unexpected extra provider call",
                        false,
                    )
                })?;

            let content = match step {
                StubStep::Raw(raw) => raw,
                StubStep::PatchFromDocOps(ops) => {
                    let fp = request
                        .user_prompt
                        .split("\"base_topology_fingerprint\":\"")
                        .nth(1)
                        .and_then(|s| s.split('"').next())
                        .unwrap_or("sha256:0");
                    let page_id = request
                        .user_prompt
                        .split("\"page_id\":\"")
                        .nth(1)
                        .and_then(|s| s.split('"').next())
                        .unwrap_or("page_main");
                    json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": page_id,
                        "base_topology_fingerprint": fp,
                        "summary": "Serverless incident remediation architecture in us-east-1",
                        "source": { "actor": "ai", "request_id": request.request_id },
                        "operations": ops
                    })
                    .to_string()
                }
            };

            Ok(AiCompletionResponse {
                provider_id: "dqa5-deterministic-stub".to_string(),
                model_id: request
                    .model
                    .unwrap_or_else(|| "stub-semantic-1".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(400),
                    output_tokens: Some(300),
                    total_tokens: Some(700),
                },
            })
        })
    }
}

fn empty_doc(id: &str, page_id: &str) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: id.to_string(),
            title: "Serverless Incident Remediation".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: page_id.to_string(),
            name: "Serverless Incident Remediation".to_string(),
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

fn canonical_serverless_ops() -> Result<Value, Box<dyn Error>> {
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

fn assert_serverless_semantic_oracle(page: &ArchitecturePage) -> TestResult {
    // 1. Containers: aws_cloud -> region_us_east_1, ZERO VPC/subnet/NAT containers.
    let container_map: BTreeMap<&str, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    assert!(container_map.contains_key("aws_cloud"));
    let region = container_map
        .get("region_us_east_1")
        .ok_or("missing region_us_east_1")?;
    assert_eq!(region.kind, ContainerKind::Region);
    assert_eq!(region.parent.as_deref(), Some("aws_cloud"));

    for c in &page.topology.containers {
        assert!(
            !matches!(
                c.kind,
                ContainerKind::Vpc
                    | ContainerKind::AvailabilityZone
                    | ContainerKind::PublicSubnet
                    | ContainerKind::PrivateSubnet
            ),
            "forbidden VPC/subnet container fabricated: {} ({:?})",
            c.id,
            c.kind
        );
    }

    // 2. 8 Regional services sit inside `region_us_east_1`; Developer / Human Reviewer / GitHub sit outside Region.
    let node_map: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let expected_regional = [
        "demo_lambda",
        "log_group_demo",
        "cloudwatch_alarm",
        "eventbridge_rule",
        "orchestrator_lambda",
        "log_group_orchestrator",
        "ssm_parameter",
        "bedrock_converse",
    ];
    for id in expected_regional {
        let node = node_map
            .get(id)
            .ok_or_else(|| format!("missing regional node '{id}'"))?;
        assert_eq!(
            node.parent.as_deref(),
            Some("region_us_east_1"),
            "regional node '{id}' must reside in region_us_east_1"
        );
    }

    for ext_id in ["developer", "human_reviewer", "github"] {
        let node = node_map
            .get(ext_id)
            .ok_or_else(|| format!("missing external node '{ext_id}'"))?;
        assert_eq!(
            node.parent, None,
            "external actor/system '{ext_id}' must sit outside AWS Cloud / Region"
        );
    }
    assert_eq!(node_map["developer"].kind, NodeKind::Actor);
    assert_eq!(node_map["human_reviewer"].kind, NodeKind::Actor);
    assert_eq!(node_map["github"].kind, NodeKind::ExternalSystem);

    // 3. ZERO fabricated VPC / NAT / DynamoDB / SQS / Step Functions / API Gateway anywhere in nodes.
    let forbidden_terms = [
        "nat_gateway",
        "nat-gateway",
        "dynamodb",
        "sqs",
        "simple-queue-service",
        "step_functions",
        "step-functions",
        "api_gateway",
        "api-gateway",
        "virtual-private-cloud",
    ];
    for node in &page.topology.nodes {
        let hay = format!(
            "{} {} {}",
            node.id.to_ascii_lowercase(),
            node.label.to_ascii_lowercase(),
            node.catalog_ref
                .as_ref()
                .map(|c| c.slug.to_ascii_lowercase())
                .unwrap_or_default()
        );
        for term in forbidden_terms {
            assert!(
                !hay.contains(term),
                "forbidden non-MVP resource '{term}' fabricated on node '{}'",
                node.id
            );
        }
    }

    // 4. Two distinct CloudWatch Log Groups preserved (/aws/lambda/demo vs /aws/lambda/orchestrator).
    assert_ne!(
        node_map["log_group_demo"].id,
        node_map["log_group_orchestrator"].id
    );
    assert_eq!(
        node_map["log_group_demo"].subtitle.as_deref(),
        Some("/aws/lambda/demo")
    );
    assert_eq!(
        node_map["log_group_orchestrator"].subtitle.as_deref(),
        Some("/aws/lambda/orchestrator")
    );

    // 5. Caller -> callee API edges vs trigger edges vs distinct Read Repo / Open PR edges.
    let edge_map: BTreeMap<&str, &Edge> = page
        .topology
        .edges
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let expected_edges = [
        ("e_dev_demo", "developer", "demo_lambda"),
        ("e_demo_logs", "demo_lambda", "log_group_demo"),
        ("e_logs_alarm", "log_group_demo", "cloudwatch_alarm"),
        ("e_alarm_eb", "cloudwatch_alarm", "eventbridge_rule"),
        ("e_eb_orch", "eventbridge_rule", "orchestrator_lambda"),
        (
            "e_orch_logs",
            "orchestrator_lambda",
            "log_group_orchestrator",
        ),
        ("e_orch_ssm", "orchestrator_lambda", "ssm_parameter"),
        ("e_orch_gh_read", "orchestrator_lambda", "github"),
        ("e_orch_bedrock", "orchestrator_lambda", "bedrock_converse"),
        ("e_orch_gh_pr", "orchestrator_lambda", "github"),
        ("e_rev_gh", "human_reviewer", "github"),
    ];
    for (eid, from, to) in expected_edges {
        let edge = edge_map
            .get(eid)
            .ok_or_else(|| format!("missing expected edge '{eid}'"))?;
        assert_eq!(edge.from, from, "edge '{eid}' caller mismatch");
        assert_eq!(edge.to, to, "edge '{eid}' callee mismatch");
        assert_eq!(edge.direction, EdgeDirection::OneWay);
    }
    assert_ne!(edge_map["e_orch_gh_read"].id, edge_map["e_orch_gh_pr"].id);
    assert_eq!(
        edge_map["e_orch_gh_read"].label.as_deref(),
        Some("Read Repo")
    );
    assert_eq!(edge_map["e_orch_gh_pr"].label.as_deref(), Some("Open PR"));

    // 6. Security & logic constraints preserved in edge.description.
    let all_descriptions: String = page
        .topology
        .edges
        .iter()
        .filter_map(|e| e.description.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    for required_fragment in [
        "REQUIRED_BUCKET",
        "REQUIRED_BUKET",
        "ALARM",
        "src/handler.py",
        "src/config.py",
        "tests/test_handler.py",
        "WithDecryption=true",
        "SecureString",
        "correlation_id",
        "prompt-injection boundary",
        "JSON/patch validation",
        "human approval gate",
    ] {
        if !all_descriptions.contains(required_fragment) {
            return Err(format!(
                "missing critical semantic constraint '{required_fragment}' in edge descriptions"
            )
            .into());
        }
    }
    Ok(())
}

#[test]
fn semantic_serverless_spec_via_healing_and_long_spec_preserves_boundaries_directions_and_constraints(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let ops = canonical_serverless_ops()?;

    // A. Drive through `run_semantic_healing_request`
    let starter = empty_doc("doc_serverless_heal", "page_main");
    let heal_provider =
        DeterministicStubProvider::new(vec![StubStep::PatchFromDocOps(ops.clone())]);
    // Single-reply canonical fixture test uses `max_heal_rounds: 1` because Wave U7 enables
    // quality self-healing on `BP_ORCHESTRATOR_MISSING_EVIDENCE_READ` when `max_heal_rounds >= 2`
    // (the DQA-5 canonical fixture omits a `CloudWatch Logs -> Orchestrator` read edge).
    let heal_cfg = SemanticHealConfig {
        max_heal_rounds: 1,
        spec_mode: LongSpecMode::Auto,
        validator_options: ValidatorOptions {
            strict_aws: false,
            include_best_practices: true,
        },
        ..Default::default()
    };

    let heal_outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &heal_provider,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: SERVERLESS_SPEC_MD,
        selection: AiSelection::default(),
        request_id: "req-serverless-heal",
        config: &heal_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(heal_outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(heal_outcome.rounds_used, 1);
    assert!(!heal_outcome.validation.has_errors());
    let heal_doc = heal_outcome
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document from healing")?;
    assert_serverless_semantic_oracle(&heal_doc.pages[0])?;

    // Verify prompt version & bounded prompt context sent to provider.
    let heal_calls = heal_provider.calls();
    assert_eq!(heal_calls.len(), 1);
    assert!(heal_calls[0].system_prompt.contains(SYSTEM_PROMPT_VERSION));
    assert!(heal_calls[0].max_output_tokens > 0 && heal_calls[0].max_output_tokens <= 16_384);
    assert!(heal_calls[0].user_prompt.contains("REQUIRED_BUKET"));
    assert!(heal_calls[0].user_prompt.contains("WithDecryption=true"));

    // B. Drive through `run_long_spec_synthesis` (Blueprint -> Scoped Page -> Validation -> Coverage)
    let bp_json = json!({
        "project_summary": "AWS Serverless Incident Remediation in us-east-1",
        "pages": [{
            "page_id": "page_main",
            "page_name": "Serverless Incident Remediation",
            "tier_focus": "Regional Serverless Remediation",
            "section_indices": [0, 1, 2, 3],
            "estimated_services": [
                "aws-lambda",
                "amazon-cloudwatch",
                "amazon-eventbridge",
                "aws-systems-manager"
            ],
            "shared_boundary_refs": []
        }],
        "requirements": [
            {
                "id": "REQ-01",
                "title": "Demo & Orchestrator Lambda with CloudWatch Logs/Alarms, EventBridge, and SSM",
                "priority": "hard",
                "section_hint": 2,
                "expected_services": [
                    "aws-lambda",
                    "amazon-cloudwatch",
                    "amazon-eventbridge",
                    "aws-systems-manager"
                ],
                "target_page_id": "page_main"
            },
            {
                "id": "REQ-02",
                "title": "Bedrock Converse API Remediation Synthesis",
                "priority": "soft",
                "section_hint": 2,
                "expected_services": ["aws-lambda", "amazon-bedrock"],
                "target_page_id": "page_main"
            },
            {
                "id": "REQ-03",
                "title": "3-file allowlist, REQUIRED_BUCKET vs REQUIRED_BUKET, WithDecryption=true, and human approval gate",
                "priority": "soft",
                "section_hint": 3,
                "expected_services": [],
                "target_page_id": "page_main"
            }
        ],
        "cross_page_links": [],
        "unknown_services": ["amazon-bedrock"]
    })
    .to_string();

    let ls_provider = DeterministicStubProvider::new(vec![
        StubStep::Raw(bp_json),
        StubStep::PatchFromDocOps(ops),
    ]);
    let ls_cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        ..Default::default()
    };
    let ls_result = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &ls_provider,
        registry: &registry,
        document_id: "doc_serverless_ls",
        document_title: "Serverless Incident Remediation",
        user_prompt: SERVERLESS_SPEC_MD,
        request_id: "req-serverless-ls",
        config: &ls_cfg,
        max_pages: 1,
        max_requirements: 10,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert!(!ls_result.validation.has_errors());
    assert_serverless_semantic_oracle(&ls_result.document.pages[0])?;

    // C. Verify coverage report honestly reports Partial / Ambiguous when details live in edge.description
    // or use uncataloged Bedrock, and NEVER proves semantic constraints from service names alone.
    let cov = &ls_result.coverage_report;
    assert_eq!(cov.items[0].status, CoverageItemStatus::Exact);
    assert_eq!(cov.items[1].status, CoverageItemStatus::Partial);
    assert!(cov.items[1].requires_human_review);
    assert_eq!(cov.items[2].status, CoverageItemStatus::Ambiguous);
    assert!(cov.items[2].requires_human_review);

    // Strip every `edge.description` from a clone: service-level coverage stays identical,
    // proving coverage alone is NOT semantic proof — only the semantic oracle catches lost constraints!
    let mut stripped_doc = ls_result.document.clone();
    for e in &mut stripped_doc.pages[0].topology.edges {
        e.description = None;
    }
    let stripped_bp = ArchitectureBlueprint {
        project_summary: ls_result.blueprint.project_summary.clone(),
        pages: vec![PlannedPage {
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            tier_focus: "Serverless".to_string(),
            section_indices: vec![0],
            estimated_services: vec!["aws-lambda".to_string()],
            shared_boundary_refs: Vec::new(),
        }],
        requirements: vec![SpecRequirement {
            id: "REQ-01".to_string(),
            title: "Service presence only".to_string(),
            priority: RequirementPriority::Hard,
            section_hint: Some(0),
            expected_services: vec!["aws-lambda".to_string(), "aws-systems-manager".to_string()],
            target_page_id: "page_main".to_string(),
        }],
        cross_page_links: Vec::new(),
        source_sections: Vec::new(),
        assumptions: Vec::new(),
        ambiguities: Vec::new(),
        unknown_services: Vec::new(),
        blueprint_hash: "sha256:oracle-check".to_string(),
    };
    let stripped_cov = audit_requirements_coverage(
        &stripped_bp,
        &stripped_doc,
        &ls_result.validation,
        &registry,
        "sha256:src",
        85,
    );
    assert_eq!(stripped_cov.exact_count, 1);
    assert!(assert_serverless_semantic_oracle(&stripped_doc.pages[0]).is_err());
    Ok(())
}

#[test]
fn global_and_unknown_resources_are_not_forced_into_region_boundary() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = empty_doc("doc_global_unknown", "page_main");

    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fingerprint_topology(&doc)?,
        base_full_fingerprint: None,
        summary: "Global, Regional, and icon-only nodes".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("stub".to_string()),
            request_id: "req-global".to_string(),
        },
        operations: vec![
            TopologyOperation::AddContainer {
                container: Container {
                    id: "aws_cloud".to_string(),
                    kind: ContainerKind::AwsCloud,
                    label: "AWS Cloud".to_string(),
                    subtitle: None,
                    parent: None,
                    icon_ref: None,
                    border_style: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    aws_ref: None,
                },
            },
            TopologyOperation::AddContainer {
                container: Container {
                    id: "region_us_east_1".to_string(),
                    kind: ContainerKind::Region,
                    label: "US East".to_string(),
                    subtitle: Some("us-east-1".to_string()),
                    parent: Some("aws_cloud".to_string()),
                    icon_ref: None,
                    border_style: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    aws_ref: None,
                },
            },
            TopologyOperation::AddNode {
                node: Node {
                    id: "cf_global".to_string(),
                    kind: NodeKind::Service,
                    label: "CloudFront".to_string(),
                    subtitle: None,
                    parent: None,
                    catalog_ref: Some(CatalogRef {
                        catalog_id: AWS_CATALOG_ID.to_string(),
                        entry_id: "service:networking-content-delivery:amazon-cloudfront"
                            .to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some("networking-content-delivery".to_string()),
                        slug: "amazon-cloudfront".to_string(),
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
            TopologyOperation::AddNode {
                node: Node {
                    id: "iam_global".to_string(),
                    kind: NodeKind::Service,
                    label: "IAM".to_string(),
                    subtitle: None,
                    parent: Some("aws_cloud".to_string()),
                    catalog_ref: Some(CatalogRef {
                        catalog_id: AWS_CATALOG_ID.to_string(),
                        entry_id: "service:security-identity:aws-identity-and-access-management"
                            .to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some("security-identity".to_string()),
                        slug: "aws-identity-and-access-management".to_string(),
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
            TopologyOperation::AddNode {
                node: Node {
                    id: "unknown_custom".to_string(),
                    kind: NodeKind::Service,
                    label: "Custom Unknown Engine".to_string(),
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
                },
            },
            TopologyOperation::AddNode {
                node: Node {
                    id: "lambda_reg".to_string(),
                    kind: NodeKind::Service,
                    label: "Demo Lambda".to_string(),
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
        ],
    };

    let (norm, rep) = normalize_ai_topology_patch(
        &doc,
        "page_main",
        &patch,
        &registry,
        &HygieneContext::default(),
    )?;
    let parent_of = |id: &str| -> Option<String> {
        norm.operations.iter().find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == id => node.parent.clone(),
            _ => None,
        })
    };

    assert_eq!(parent_of("cf_global"), None);
    assert_eq!(parent_of("iam_global").as_deref(), Some("aws_cloud"));
    assert_eq!(parent_of("unknown_custom"), None);
    assert_eq!(parent_of("lambda_reg").as_deref(), Some("region_us_east_1"));
    assert_eq!(rep.applied.len(), 1);
    assert_eq!(rep.applied[0].entity_id, "lambda_reg");

    // Global & unknown nodes at root do not produce INVALID_AWS_SCOPE errors.
    let applied_doc = match p2a_schema::apply_topology_patch(&doc, &norm)? {
        p2a_schema::PatchApplyOutcome::Applied { document, .. } => *document,
        p2a_schema::PatchApplyOutcome::Conflict { .. } => {
            return Err("unexpected fingerprint conflict".into())
        }
    };
    let val =
        ArchitectureValidator::new(&registry).validate(&applied_doc, ValidatorOptions::default());
    assert!(
        !val.has_errors(),
        "unexpected validation errors: {:?}",
        val.issues
    );
    Ok(())
}

fn aws_service_node(
    id: &str,
    label: &str,
    entry_id: &str,
    slug: &str,
    parent: Option<&str>,
) -> Node {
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

#[test]
fn hygiene_normalizer_preserves_actors_directions_pins_and_is_idempotent_and_permutation_invariant(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let mut base = empty_doc("doc_hygiene_dqa5", "page_main");

    // Pre-existing pinned node + container + database node on base document (must NEVER be deleted or reparented).
    base.pages[0].topology.containers.push(Container {
        id: "existing_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: "AWS Cloud".to_string(),
        subtitle: None,
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    base.pages[0].topology.containers.push(Container {
        id: "region_us_east_1".to_string(),
        kind: ContainerKind::Region,
        label: "US East".to_string(),
        subtitle: Some("us-east-1".to_string()),
        parent: Some("existing_cloud".to_string()),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    base.pages[0].topology.containers.push(Container {
        id: "explicit_group".to_string(),
        kind: ContainerKind::ComponentGroup,
        label: "Remediation Group".to_string(),
        subtitle: None,
        parent: Some("region_us_east_1".to_string()),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    base.pages[0].topology.nodes.push(aws_service_node(
        "pre_existing_lambda",
        "Existing Lambda",
        "service:compute:aws-lambda",
        "aws-lambda",
        Some("region_us_east_1"),
    ));
    base.pages[0].topology.nodes.push(Node {
        id: "legacy_db".to_string(),
        kind: NodeKind::Database,
        label: "Legacy DB".to_string(),
        subtitle: None,
        parent: Some("region_us_east_1".to_string()),
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    });
    let pinned_override = NodeLayoutOverride {
        x: Some(320.0),
        y: Some(180.0),
        w: Some(128.0),
        h: Some(96.0),
        pinned: true,
        ..Default::default()
    };
    base.pages[0]
        .layout_overrides
        .nodes
        .insert("pre_existing_lambda".to_string(), pinned_override.clone());

    let verbose_safe_with_secret =
        "1. Orchestrator Lambda calls Amazon Bedrock using key AKIAIOSFODNN7EXAMPLE for incident remediation";
    let verbose_conflict_desc =
        "Orchestrator Lambda inspects allowlisted repository files before opening a pull request";

    let raw_ops = vec![
        TopologyOperation::AddNode {
            node: aws_service_node(
                "root_orch_lambda",
                "Orchestrator Lambda",
                "service:compute:aws-lambda",
                "aws-lambda",
                None,
            ),
        },
        TopologyOperation::AddNode {
            node: aws_service_node(
                "explicit_parent_ssm",
                "SSM Parameter",
                "service:management-tools:aws-systems-manager",
                "aws-systems-manager",
                Some("explicit_group"),
            ),
        },
        TopologyOperation::AddNode {
            node: Node {
                id: "actor_u1".to_string(),
                kind: NodeKind::Actor,
                label: "Users".to_string(),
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
            },
        },
        TopologyOperation::AddNode {
            node: Node {
                id: "actor_u2".to_string(),
                kind: NodeKind::Actor,
                label: " users ".to_string(),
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
            },
        },
        TopologyOperation::AddEdge {
            edge: Edge {
                id: "e_verbose_secret".to_string(),
                from: "root_orch_lambda".to_string(),
                to: "explicit_parent_ssm".to_string(),
                label: Some(verbose_safe_with_secret.to_string()),
                description: Some("Existing constraint: WithDecryption=true".to_string()),
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            },
        },
        TopologyOperation::AddEdge {
            edge: Edge {
                id: "e_verbose_conflict".to_string(),
                from: "actor_u1".to_string(),
                to: "root_orch_lambda".to_string(),
                label: Some(verbose_conflict_desc.to_string()),
                description: Some("3-file allowlist only".to_string()),
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            },
        },
        TopologyOperation::AddEdge {
            edge: Edge {
                id: "e_db_to_svc".to_string(),
                from: "legacy_db".to_string(),
                to: "root_orch_lambda".to_string(),
                label: Some("Read".to_string()),
                description: None,
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            },
        },
    ];

    let mut permuted_ops = raw_ops.clone();
    permuted_ops.reverse();

    let base_fp = fingerprint_topology(&base)?;
    let make_p = |ops: Vec<TopologyOperation>| TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: base_fp.clone(),
        base_full_fingerprint: None,
        summary: "Raw AI patch".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("stub".to_string()),
            request_id: "req-hyg-dqa5".to_string(),
        },
        operations: ops,
    };

    let ctx = HygieneContext {
        mode: HygieneMode::PatchEdit,
        peer_supports_edge_description: true,
        source_evidence: extract_source_boundary_evidence(SERVERLESS_SPEC_MD, &base),
    };

    let (norm_a, rep_a) =
        normalize_ai_topology_patch(&base, "page_main", &make_p(raw_ops), &registry, &ctx)?;
    let (norm_b, _) =
        normalize_ai_topology_patch(&base, "page_main", &make_p(permuted_ops), &registry, &ctx)?;

    let find_node = |p: &TopologyPatch, id: &str| -> Option<Node> {
        p.operations.iter().find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == id => Some(node.clone()),
            _ => None,
        })
    };
    let find_edge = |p: &TopologyPatch, id: &str| -> Option<Edge> {
        p.operations.iter().find_map(|op| match op {
            TopologyOperation::AddEdge { edge } if edge.id == id => Some(edge.clone()),
            _ => None,
        })
    };

    // 1. Safe adopt into unique region_us_east_1; explicit parent untouched.
    assert_eq!(
        find_node(&norm_a, "root_orch_lambda")
            .and_then(|n| n.parent)
            .as_deref(),
        Some("region_us_east_1")
    );
    assert_eq!(
        find_node(&norm_a, "explicit_parent_ssm")
            .and_then(|n| n.parent)
            .as_deref(),
        Some("explicit_group")
    );
    // Permutation invariance on boundary adoption & edge descriptions.
    assert_eq!(
        find_node(&norm_a, "root_orch_lambda").and_then(|n| n.parent),
        find_node(&norm_b, "root_orch_lambda").and_then(|n| n.parent)
    );
    assert_eq!(
        find_edge(&norm_a, "e_verbose_secret").and_then(|e| e.description),
        find_edge(&norm_b, "e_verbose_secret").and_then(|e| e.description)
    );

    // 2. Short edge label + redacted original label merged idempotently with pre-existing description.
    let e_sec = find_edge(&norm_a, "e_verbose_secret").ok_or("missing e_verbose_secret")?;
    let sec_lbl = e_sec.label.as_deref().ok_or("missing shortened label")?;
    assert!(sec_lbl.starts_with("1. "));
    assert!(sec_lbl.chars().count() <= MAX_EDGE_LABEL_SCALARS);
    let sec_desc = e_sec
        .description
        .as_deref()
        .ok_or("missing merged description")?;
    assert!(sec_desc.contains("Existing constraint: WithDecryption=true"));
    assert!(sec_desc.contains("[REDACTED]"));
    assert!(!sec_desc.contains("AKIAIOSFODNN7EXAMPLE"));

    let e_conf = find_edge(&norm_a, "e_verbose_conflict").ok_or("missing e_verbose_conflict")?;
    assert!(e_conf
        .label
        .as_deref()
        .is_some_and(|l| l.chars().count() <= MAX_EDGE_LABEL_SCALARS));
    let conf_desc = e_conf.description.as_deref().ok_or("missing conf_desc")?;
    assert!(conf_desc.contains("3-file allowlist only"));
    assert!(conf_desc.contains(verbose_conflict_desc));

    // Secret redacted in NormalizationReport JSON too.
    let rep_json = serde_json::to_string(&rep_a)?;
    assert!(!rep_json.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(rep_a.redacted_count > 0);

    // 3. Zero actor renaming (`Users` stays `Users`) + diagnostic emitted.
    assert_eq!(
        find_node(&norm_a, "actor_u1").map(|n| n.label).as_deref(),
        Some("Users")
    );
    assert_eq!(
        find_node(&norm_a, "actor_u2").map(|n| n.label).as_deref(),
        Some(" users ")
    );
    assert!(rep_a
        .diagnostics
        .iter()
        .any(|d| d.code == validator_codes::BP_DUPLICATE_ACTOR_LABEL));

    // 4. Zero edge-flip heuristic (`legacy_db -> root_orch_lambda` stays `from=legacy_db, to=root_orch_lambda`).
    let e_db = find_edge(&norm_a, "e_db_to_svc").ok_or("missing e_db_to_svc")?;
    assert_eq!(e_db.from, "legacy_db");
    assert_eq!(e_db.to, "root_orch_lambda");
    assert!(rep_a
        .diagnostics
        .iter()
        .any(|d| d.code == "HYGIENE_EDGE_DIRECTION_DIAGNOSTIC"));

    // 5. Idempotency: normalize(normalize(patch)) == zero diff.
    let (norm_a2, rep_a2) =
        normalize_ai_topology_patch(&base, "page_main", &norm_a, &registry, &ctx)?;
    assert_eq!(norm_a2, norm_a);
    assert!(rep_a2.applied.is_empty());

    // 6. Zero deletion of pre-existing entities or layout_overrides pins when applying patch.
    let applied = match p2a_schema::apply_topology_patch(&base, &norm_a)? {
        p2a_schema::PatchApplyOutcome::Applied { document, .. } => *document,
        p2a_schema::PatchApplyOutcome::Conflict { .. } => {
            return Err("unexpected patch conflict".into())
        }
    };
    let ids: BTreeSet<&str> = applied.pages[0]
        .topology
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert!(ids.contains("pre_existing_lambda"));
    assert!(ids.contains("legacy_db"));
    assert_eq!(
        applied.pages[0]
            .layout_overrides
            .nodes
            .get("pre_existing_lambda"),
        Some(&pinned_override)
    );
    assert!(rep_a
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::SafeAdopt));
    assert!(rep_a
        .applied
        .iter()
        .any(|c| c.rule == HygieneRule::ShortEdgeLabel));
    Ok(())
}

#[test]
fn hygiene_and_wire_firewall_handle_unicode_nfc_nfd_cjk_zwj_and_xml_text_safely() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let mut doc = empty_doc("doc_unicode", "page_main");
    doc.pages[0].topology.nodes.push(aws_service_node(
        "fn_a",
        "Lambda A",
        "service:compute:aws-lambda",
        "aws-lambda",
        None,
    ));
    doc.pages[0].topology.nodes.push(aws_service_node(
        "fn_b",
        "Lambda B",
        "service:compute:aws-lambda",
        "aws-lambda",
        None,
    ));

    let nfc_label = "GitHub pull request kiểm duyệt tự động cho quy trình phát triển phần mềm";
    let nfd_label =
        "GitHub pull request kie\u{0302}\u{0309}m duye\u{0323}t tu\u{031b}\u{0323} đo\u{0323}\u{0302}ng cho quy tri\u{0300}nh pha\u{0301}t trie\u{0302}\u{0309}n";
    let cjk_label =
        "自動修復オーケストレーターがロググループからエラーを取得してプルリクエストを作成する手順";
    let zwj_label =
        "👨‍👩‍👧‍👦 Team review workflow approval gate before production merge in us-east-1 region";
    let xml_like_label =
        "<script>alert('xss')</script> Validate & sanitize payload before PR creation";

    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(0),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fingerprint_topology(&doc)?,
        base_full_fingerprint: None,
        summary: "Unicode & XML plain text".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("stub".to_string()),
            request_id: "req-unicode".to_string(),
        },
        operations: vec![
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_nfc".to_string(),
                    from: "fn_a".to_string(),
                    to: "fn_b".to_string(),
                    label: Some(nfc_label.to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_nfd".to_string(),
                    from: "fn_a".to_string(),
                    to: "fn_b".to_string(),
                    label: Some(nfd_label.to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_cjk".to_string(),
                    from: "fn_a".to_string(),
                    to: "fn_b".to_string(),
                    label: Some(cjk_label.to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_zwj".to_string(),
                    from: "fn_a".to_string(),
                    to: "fn_b".to_string(),
                    label: Some(zwj_label.to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_xml".to_string(),
                    from: "fn_a".to_string(),
                    to: "fn_b".to_string(),
                    label: Some(xml_like_label.to_string()),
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

    let ctx = HygieneContext {
        mode: HygieneMode::PatchEdit,
        peer_supports_edge_description: true,
        source_evidence: None,
    };
    let (norm, rep) = normalize_ai_topology_patch(&doc, "page_main", &patch, &registry, &ctx)?;
    let (norm2, rep2) = normalize_ai_topology_patch(&doc, "page_main", &norm, &registry, &ctx)?;
    assert_eq!(norm2, norm);
    assert!(rep2.applied.is_empty());

    let get_edge = |id: &str| -> Option<Edge> {
        norm.operations.iter().find_map(|op| match op {
            TopologyOperation::AddEdge { edge } if edge.id == id => Some(edge.clone()),
            _ => None,
        })
    };

    let e_nfc = get_edge("e_nfc").ok_or("missing e_nfc")?;
    assert!(e_nfc
        .label
        .as_deref()
        .is_some_and(|l| l.chars().count() <= MAX_EDGE_LABEL_SCALARS));
    assert_eq!(e_nfc.description.as_deref(), Some(nfc_label));

    let e_nfd = get_edge("e_nfd").ok_or("missing e_nfd")?;
    assert!(e_nfd
        .label
        .as_deref()
        .is_some_and(|l| l.chars().count() <= MAX_EDGE_LABEL_SCALARS));
    assert_eq!(e_nfd.description.as_deref(), Some(nfd_label));

    // Single-token CJK > 42 scalars stays intact for display-ellipsis with diagnostic, without mid-scalar corruption.
    let e_cjk = get_edge("e_cjk").ok_or("missing e_cjk")?;
    assert_eq!(e_cjk.label.as_deref(), Some(cjk_label));
    assert!(rep.diagnostics.iter().any(|d| {
        d.code == "HYGIENE_EDGE_LABEL_UNSAFE_TO_SHORTEN" && d.entity_id.as_deref() == Some("e_cjk")
    }));

    // ZWJ emoji cluster is preserved cleanly at word boundary.
    let e_zwj = get_edge("e_zwj").ok_or("missing e_zwj")?;
    assert!(e_zwj
        .label
        .as_deref()
        .is_some_and(|l| l.starts_with("👨‍👩‍👧‍👦 ") && l.chars().count() <= MAX_EDGE_LABEL_SCALARS));
    assert_eq!(e_zwj.description.as_deref(), Some(zwj_label));

    // XML-like plain text preserved safely without HTML stripping/corruption.
    let e_xml = get_edge("e_xml").ok_or("missing e_xml")?;
    assert_eq!(e_xml.description.as_deref(), Some(xml_like_label));

    // Wire firewall still blocks Draw.io XML markup and coordinate injection.
    assert!(extract_and_parse_wire_patch("<mxfile><diagram/></mxfile>").is_err());
    assert!(extract_and_parse_wire_patch("<mxCell id=\"0\"/>").is_err());
    Ok(())
}
