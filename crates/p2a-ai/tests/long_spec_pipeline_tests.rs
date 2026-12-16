//! Offline end-to-end tests for `Wave B7-1` 3-stage Long-Spec Pipeline (`p2a-ai`).

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    audit_requirements_coverage, parse_and_validate_blueprint, run_long_spec_synthesis, AiError,
    AiProgressEvent, AiProgressStage, ArchitectureBlueprint, BlueprintSourceSection,
    CoverageItemStatus, FnProgressSink, LongSpecSynthesisRequest, NoopProgressSink, PlannedPage,
    RequirementPriority, SemanticHealConfig, SpecRequirement, SYSTEM_PROMPT_VERSION,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, AtomicCancelFlag, BoxFuture, CancellationCheck, NetworkState, NeverCancelled,
    PortError, TokenUsage,
};
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogSnapshotRef, DocumentMeta, FlowDirection, Node,
    NodeKind, Topology, ValidationReport,
};
use serde_json::json;

fn block_on_ready<F: Future>(fut: F) -> Option<F::Output> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

struct ScriptedMockProvider {
    replies: Mutex<VecDeque<String>>,
    seen_prompts: Mutex<Vec<String>>,
    on_call: Option<Box<dyn Fn(usize) + Send + Sync>>,
}

impl ScriptedMockProvider {
    fn with_hook(replies: Vec<String>, hook: impl Fn(usize) + Send + Sync + 'static) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            seen_prompts: Mutex::new(Vec::new()),
            on_call: Some(Box::new(hook)),
        }
    }

    fn prompts(&self) -> Vec<String> {
        self.seen_prompts
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for ScriptedMockProvider {
    fn provider_id(&self) -> &str {
        "scripted-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "scripted-mock".to_string(),
            model_id: "mock-b7-1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            let call_idx = if let Ok(mut g) = self.seen_prompts.lock() {
                g.push(request.user_prompt.clone());
                g.len()
            } else {
                1
            };
            if let Some(ref hook) = self.on_call {
                hook(call_idx);
            }
            let content = self
                .replies
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .unwrap_or_else(|| "{}".to_string());
            Ok(AiCompletionResponse {
                provider_id: "scripted-mock".to_string(),
                model_id: "mock-b7-1".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(400),
                    output_tokens: Some(250),
                    total_tokens: Some(650),
                },
            })
        })
    }
}

fn patch_json(page_id: &str, ops: serde_json::Value) -> String {
    json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": "sha256:ignored_for_empty",
        "summary": format!("Synthesize {page_id}"),
        "source": { "actor": "ai", "request_id": "req-1" },
        "operations": ops
    })
    .to_string()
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
        "source": { "actor": "ai", "request_id": "req-1" },
        "operations": ops
    })
    .to_string()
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
fn three_page_prd_synthesizes_pages_keeps_cross_links_in_metadata_and_audits_coverage(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let prd = three_page_prd();
    let bp_json = json!({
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
        "cross_page_links": [
            { "from_page": "page_edge", "from_service": "waf", "to_page": "page_app", "to_service": "alb", "protocol": "HTTPS" }
        ]
    })
    .to_string();

    // Note: Dynamic fingerprint extraction for page patches via custom wrapper provider below.
    struct ThreePageProvider(Mutex<Vec<String>>);
    impl AiProviderPort for ThreePageProvider {
        fn provider_id(&self) -> &str {
            "three-page-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "three-page-mock".to_string(),
                model_id: "m1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 16_384,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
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
                "cross_page_links": [
                    { "from_page": "page_edge", "from_service": "waf", "to_page": "page_app", "to_service": "alb", "protocol": "HTTPS" }
                ]
            }).to_string();
            Box::pin(async move {
                let idx = if let Ok(mut g) = self.0.lock() {
                    g.push(request.user_prompt.clone());
                    g.len()
                } else {
                    1
                };
                let content = match idx {
                    1 => bp,
                    2 => copy_fp_patch(
                        "page_edge",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_edge", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "cf_1", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_edge" } },
                            { "op": "add_node", "node": { "id": "waf_1", "kind": "service", "label": "AWS WAF", "parent": "aws_edge" } },
                            { "op": "add_edge", "edge": { "id": "e_cf_waf", "from": "cf_1", "to": "waf_1", "label": "Filter", "direction": "one_way" } }
                        ]),
                    ),
                    3 => copy_fp_patch(
                        "page_app",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_app", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "alb_1", "kind": "service", "label": "Application Load Balancer", "parent": "aws_app" } },
                            { "op": "add_node", "node": { "id": "ecs_1", "kind": "service", "label": "Amazon ECS", "parent": "aws_app" } },
                            { "op": "add_edge", "edge": { "id": "e_alb_ecs", "from": "alb_1", "to": "ecs_1", "label": "HTTP", "direction": "one_way" } }
                        ]),
                    ),
                    _ => copy_fp_patch(
                        "page_data",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_data", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "rds_1", "kind": "service", "label": "Amazon RDS", "parent": "aws_data" } },
                            { "op": "add_node", "node": { "id": "s3_1", "kind": "service", "label": "Amazon S3", "parent": "aws_data" } },
                            { "op": "add_edge", "edge": { "id": "e_rds_s3", "from": "rds_1", "to": "s3_1", "label": "Backup", "direction": "one_way" } }
                        ]),
                    ),
                };
                Ok(AiCompletionResponse {
                    provider_id: "three-page-mock".to_string(),
                    model_id: "m1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage {
                        input_tokens: Some(500),
                        output_tokens: Some(300),
                        total_tokens: Some(800),
                    },
                })
            })
        }
    }
    let _ = bp_json;
    let events: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
    let sink = FnProgressSink(|ev| {
        if let Ok(mut g) = events.lock() {
            g.push(ev);
        }
    });
    let prov = ThreePageProvider(Mutex::new(Vec::new()));
    let cfg = SemanticHealConfig::default();
    let res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &prov,
        registry: &registry,
        document_id: "doc_commerce",
        document_title: "Commerce",
        user_prompt: &prd,
        request_id: "req-b7-1",
        config: &cfg,
        max_pages: 4,
        max_requirements: 40,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &sink,
    }))
    .ok_or("pending")??;

    assert_eq!(res.document.pages.len(), 3);
    assert!(!res.validation.has_errors());
    assert!(!res.provenance.used_fallback_single_page);
    assert_eq!(
        res.provenance.prompt_contract_version,
        SYSTEM_PROMPT_VERSION
    );
    assert_eq!(res.blueprint.cross_page_links.len(), 1);
    for page in &res.document.pages {
        let node_ids: Vec<&str> = page.topology.nodes.iter().map(|n| n.id.as_str()).collect();
        for edge in &page.topology.edges {
            assert!(node_ids.contains(&edge.from.as_str()) && node_ids.contains(&edge.to.as_str()));
        }
    }
    assert_eq!(res.coverage_report.exact_count, 3);
    assert_eq!(res.coverage_report.coverage_pct, 100.0);
    assert!(res.coverage_report.passes_threshold);
    assert!(res.coverage_report.hard_requirements_satisfied);

    let stages: Vec<AiProgressStage> = events
        .lock()
        .map(|g| g.iter().map(|e| e.stage).collect())
        .unwrap_or_default();
    assert!(stages.contains(&AiProgressStage::AnalyzingSpec));
    assert!(stages.contains(&AiProgressStage::DecomposingBlueprint));
    assert!(stages.contains(&AiProgressStage::SynthesizingPage));
    assert!(stages.contains(&AiProgressStage::Validating));
    assert!(stages.contains(&AiProgressStage::AuditingCoverage));
    assert!(stages.contains(&AiProgressStage::Ready));
    Ok(())
}

#[test]
fn malformed_blueprint_falls_back_to_single_page_staged_and_truncation_recovers(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let prd = three_page_prd();

    struct FallbackAndTruncateProvider(Mutex<Vec<String>>);
    impl AiProviderPort for FallbackAndTruncateProvider {
        fn provider_id(&self) -> &str {
            "fb-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "fb-mock".to_string(),
                model_id: "m1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 16_384,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                let idx = if let Ok(mut g) = self.0.lock() {
                    g.push(request.user_prompt.clone());
                    g.len()
                } else {
                    1
                };
                let content = match idx {
                    // 3 malformed/truncated blueprint responses trigger SinglePageStaged fallback.
                    1..=3 => "{\"project_summary\":\"cut".to_string(),
                    // 1st page pass hits RESPONSE_TRUNCATED.
                    4 => "{\"patch_kind\":\"topology\",\"operations\":[{\"op\":\"add_node\""
                        .to_string(),
                    // 2nd page pass recovers cleanly.
                    _ => copy_fp_patch(
                        "page_main",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_main", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "cf_m", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_main" } },
                            { "op": "add_node", "node": { "id": "alb_m", "kind": "service", "label": "Application Load Balancer", "parent": "aws_main" } },
                            { "op": "add_node", "node": { "id": "rds_m", "kind": "service", "label": "Amazon RDS", "parent": "aws_main" } }
                        ]),
                    ),
                };
                Ok(AiCompletionResponse {
                    provider_id: "fb-mock".to_string(),
                    model_id: "m1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let prov = FallbackAndTruncateProvider(Mutex::new(Vec::new()));
    let res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &prov,
        registry: &registry,
        document_id: "doc_fb",
        document_title: "Fallback",
        user_prompt: &prd,
        request_id: "req-fb",
        config: &SemanticHealConfig::default(),
        max_pages: 4,
        max_requirements: 40,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")??;

    assert!(res.provenance.used_fallback_single_page);
    assert_eq!(res.document.pages.len(), 1);
    assert_eq!(res.document.pages[0].id, "page_main");
    let prompts = prov.0.lock().map(|g| g.clone()).unwrap_or_default();
    assert!(prompts
        .last()
        .is_some_and(|p| p.contains("TRUNCATION RECOVERY")));
    Ok(())
}

#[test]
fn mid_page_cancellation_stops_before_remaining_pages() -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let prd = three_page_prd();
    let cancel = AtomicCancelFlag::new();
    let cancel_hook = cancel.clone();

    let bp = json!({
        "project_summary": "3-tier",
        "pages": [
            { "page_id": "page_a", "page_name": "A", "section_indices": [0], "estimated_services": ["s3"] },
            { "page_id": "page_b", "page_name": "B", "section_indices": [1], "estimated_services": ["rds"] }
        ],
        "requirements": [
            { "id": "REQ-01", "title": "A", "target_page_id": "page_a", "expected_services": ["s3"] },
            { "id": "REQ-02", "title": "B", "target_page_id": "page_b", "expected_services": ["rds"] }
        ]
    })
    .to_string();
    let p_a = patch_json("page_a", json!([]));
    let prov = ScriptedMockProvider::with_hook(vec![bp, p_a], move |call_idx| {
        if call_idx == 2 {
            cancel_hook.cancel();
        }
    });
    let err = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &prov,
        registry: &registry,
        document_id: "doc_c",
        document_title: "Cancel",
        user_prompt: &prd,
        request_id: "req-cancel",
        config: &SemanticHealConfig::default(),
        max_pages: 4,
        max_requirements: 40,
        coverage_threshold_pct: 85,
        cancel: &cancel,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err();
    assert!(matches!(err, Some(AiError::Cancelled)));
    assert_eq!(prov.prompts().len(), 2);
    Ok(())
}

#[test]
fn blueprint_firewall_rejects_coordinates_xml_and_redacts_secrets_and_coverage_excludes_unknown(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let sections = vec![BlueprintSourceSection {
        index: 0,
        heading: "S1".to_string(),
        byte_start: 0,
        byte_end: 10,
        sha256: "abc".to_string(),
    }];

    // Coordinates & XML rejected
    assert!(parse_and_validate_blueprint(
        r#"{"project_summary":"ok","pages":[{"page_id":"page_a","page_name":"A","x":10}],"requirements":[{"id":"REQ-01","title":"t","target_page_id":"page_a"}]}"#,
        &sections, 4, 40
    ).is_err());
    assert!(parse_and_validate_blueprint(
        r#"{"project_summary":"<mxCell id='1'/>","pages":[{"page_id":"page_a","page_name":"A"}],"requirements":[{"id":"REQ-01","title":"t","target_page_id":"page_a"}]}"#,
        &sections, 4, 40
    ).is_err());

    // Raw secret redacted from blueprint
    let secret = "sk-proj-secret1234567890abcd";
    let bp_raw = format!(
        r#"{{"project_summary":"Uses key {secret}","pages":[{{"page_id":"page_a","page_name":"A"}}],"requirements":[{{"id":"REQ-01","title":"Store objects","target_page_id":"page_a","expected_services":["s3"]}},{{"id":"REQ-02","title":"Custom bus","target_page_id":"page_a","expected_services":["acme_custom_bus_xyz"]}},{{"id":"REQ-03","title":"Missing RDS","target_page_id":"page_a","expected_services":["rds"]}}]}}"#
    );
    let bp: ArchitectureBlueprint = parse_and_validate_blueprint(&bp_raw, &sections, 4, 40)?;
    assert!(!bp.project_summary.contains(secret));

    let s3_entry = registry
        .resolve_smart(None, Some("s3"), "Amazon S3")
        .ok_or("missing s3")?;
    let doc = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc".to_string(),
            title: "T".to_string(),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: Some(CatalogSnapshotRef {
                catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
                schema_version: registry.catalog().schema_version,
                content_hash: registry.catalog().content_hash.clone(),
            }),
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_a".to_string(),
            name: "A".to_string(),
            direction: FlowDirection::Lr,
            profiles: Vec::new(),
            topology: Topology {
                containers: Vec::new(),
                nodes: vec![Node {
                    id: "s3_1".to_string(),
                    kind: NodeKind::Service,
                    label: "Amazon S3".to_string(),
                    subtitle: None,
                    parent: None,
                    catalog_ref: Some(p2a_schema::model::CatalogRef {
                        catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
                        entry_id: s3_entry.id.clone(),
                        kind: s3_entry.kind,
                        category: s3_entry.category.clone(),
                        slug: s3_entry.slug.clone(),
                        asset: Some(s3_entry.asset.clone()),
                        service_entry_id: s3_entry.service_entry_id.clone(),
                        aliases: Vec::new(),
                        catalog_content_hash: None,
                    }),
                    icon_ref: None,
                    metadata: Default::default(),
                    iac: None,
                    pricing: None,
                    simulation: None,
                    aws_ref: None,
                    custom_data: Default::default(),
                }],
                edges: Vec::new(),
                annotations: Vec::new(),
            },
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    };

    let _ = (
        PlannedPage {
            page_id: "page_a".to_string(),
            page_name: "A".to_string(),
            tier_focus: String::new(),
            section_indices: vec![0],
            estimated_services: vec![],
            shared_boundary_refs: vec![],
        },
        RequirementPriority::Hard,
        SpecRequirement {
            id: "REQ-01".to_string(),
            title: "t".to_string(),
            priority: RequirementPriority::Hard,
            section_hint: None,
            expected_services: vec![],
            target_page_id: "page_a".to_string(),
        },
    );

    let cov = audit_requirements_coverage(
        &bp,
        &doc,
        &ValidationReport::default(),
        &registry,
        "digest",
        85,
    );
    assert_eq!(cov.exact_count, 1);
    assert_eq!(cov.unsupported_count, 1);
    assert_eq!(cov.missing_count, 1);
    assert!(!cov.hard_requirements_satisfied);
    assert!(!cov.passes_threshold);
    assert_eq!(cov.items[0].status, CoverageItemStatus::Exact);
    assert_eq!(cov.items[1].status, CoverageItemStatus::Unsupported);
    assert!(cov.items[1].requires_human_review);
    assert_eq!(cov.items[2].status, CoverageItemStatus::Missing);
    Ok(())
}

#[test]
fn blueprint_normalization_and_empty_page_synthesis_rejection_work(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let sections = vec![
        BlueprintSourceSection {
            index: 0,
            heading: "Edge".to_string(),
            byte_start: 0,
            byte_end: 20,
            sha256: "abc".to_string(),
        },
        BlueprintSourceSection {
            index: 1,
            heading: "Data".to_string(),
            byte_start: 20,
            byte_end: 40,
            sha256: "def".to_string(),
        },
    ];
    let raw_bp = json!({
        "project_summary": "Normalized test",
        "pages": [
            { "page_id": "page-edge", "page_name": "Edge", "tier_focus": "CDN", "section_indices": [0], "estimated_services": ["amazon-cloudfront"], "shared_boundary_refs": [] },
            { "page_id": "Page Data", "page_name": "Data", "tier_focus": "S3", "section_indices": [1], "estimated_services": ["amazon-simple-storage-service"], "shared_boundary_refs": [] }
        ],
        "requirements": [
            { "id": "req-1", "title": "CDN", "priority": "HIGH", "section_hint": 0, "expected_services": ["amazon-cloudfront"], "target_page_id": "page-edge" },
            { "id": "REQ_2", "title": "S3", "priority": "should", "section_hint": 1, "expected_services": ["amazon-simple-storage-service"], "target_page_id": "page_data" }
        ],
        "cross_page_links": [
            { "from_page": "page-edge", "from_service": "amazon-cloudfront", "to_page": "Page Data", "to_service": "amazon-simple-storage-service", "protocol": "HTTPS" }
        ]
    })
    .to_string();
    let norm = parse_and_validate_blueprint(&raw_bp, &sections, 4, 20)?;
    assert_eq!(norm.pages[0].page_id, "page_edge");
    assert_eq!(norm.pages[1].page_id, "page_data");
    assert_eq!(norm.requirements[0].id, "REQ-01");
    assert_eq!(norm.requirements[0].priority, RequirementPriority::Hard);
    assert_eq!(norm.requirements[1].id, "REQ-02");
    assert_eq!(norm.requirements[1].priority, RequirementPriority::Soft);
    assert_eq!(norm.cross_page_links[0].from_page, "page_edge");
    assert_eq!(norm.cross_page_links[0].to_page, "page_data");

    // Empty `operations: []` page synthesis must be rejected with AI_EMPTY_PAGE_SYNTHESIS and retried.
    struct EmptyThenValidMock(Mutex<Vec<String>>);
    impl AiProviderPort for EmptyThenValidMock {
        fn provider_id(&self) -> &str {
            "empty-then-valid-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "empty-then-valid-mock".to_string(),
                model_id: "mock".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 16_384,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            let single_bp = json!({
                "project_summary": "Retry empty page",
                "pages": [{ "page_id": "page_main", "page_name": "Main", "tier_focus": "S3", "section_indices": [0], "estimated_services": ["amazon-simple-storage-service"], "shared_boundary_refs": [] }],
                "requirements": [{ "id": "REQ-01", "title": "S3 Bucket", "priority": "hard", "section_hint": 0, "expected_services": ["amazon-simple-storage-service"], "target_page_id": "page_main" }],
                "cross_page_links": []
            })
            .to_string();
            Box::pin(async move {
                let idx = if let Ok(mut g) = self.0.lock() {
                    g.push(request.user_prompt.clone());
                    g.len()
                } else {
                    1
                };
                let content = match idx {
                    1 => single_bp,
                    2 => copy_fp_patch("page_main", &request.user_prompt, json!([])),
                    _ => copy_fp_patch(
                        "page_main",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_c", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_node", "node": { "id": "s3_1", "kind": "service", "label": "Amazon S3", "parent": "aws_c" } }
                        ]),
                    ),
                };
                Ok(AiCompletionResponse {
                    provider_id: "empty-then-valid-mock".to_string(),
                    model_id: "mock".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let provider = EmptyThenValidMock(Mutex::new(Vec::new()));
    let prompt = format!(
        "# 1. Storage\n{}",
        "Amazon S3 durable object storage bucket. ".repeat(60)
    );
    let res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &provider,
        registry: &registry,
        document_id: "empty-retry-doc",
        document_title: "Empty Retry",
        user_prompt: &prompt,
        request_id: "req-empty-retry",
        config: &SemanticHealConfig::default(),
        max_pages: 2,
        max_requirements: 20,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future pending")??;
    assert_eq!(res.document.pages[0].topology.nodes.len(), 1);
    let prompts = provider.0.lock().map(|g| g.clone()).unwrap_or_default();
    assert_eq!(prompts.len(), 3);
    assert!(prompts[2].contains("AI_EMPTY_PAGE_SYNTHESIS"));
    Ok(())
}

#[test]
fn stage2_forwards_validation_failed_and_conflict_and_recovers_edge_compute_and_governance_pages(
) -> Result<(), Box<dyn std::error::Error>> {
    use p2a_ai::validate_and_normalize_blueprint;
    use p2a_validator::ValidatorOptions;

    let registry = CatalogRegistry::from_embedded()?;

    // 1. validate_and_normalize_blueprint populates empty PlannedPage.section_indices
    //    from requirement hints or valid source_sections fallback.
    let sections = vec![
        BlueprintSourceSection {
            index: 0,
            heading: "Edge Compute".to_string(),
            byte_start: 0,
            byte_end: 50,
            sha256: "s0".to_string(),
        },
        BlueprintSourceSection {
            index: 1,
            heading: "Governance".to_string(),
            byte_start: 50,
            byte_end: 100,
            sha256: "s1".to_string(),
        },
    ];
    let mut bp_empty_secs = ArchitectureBlueprint {
        project_summary: "Two-page edge + governance".to_string(),
        pages: vec![
            PlannedPage {
                page_id: "page_edge_compute".to_string(),
                page_name: "Edge Compute".to_string(),
                tier_focus: "CloudFront/ECS".to_string(),
                section_indices: Vec::new(),
                estimated_services: vec!["amazon-cloudfront".to_string()],
                shared_boundary_refs: Vec::new(),
            },
            PlannedPage {
                page_id: "page_governance_edge".to_string(),
                page_name: "Governance & Edge".to_string(),
                tier_focus: "IAM/Organizations".to_string(),
                section_indices: Vec::new(),
                estimated_services: vec!["aws-organizations".to_string()],
                shared_boundary_refs: Vec::new(),
            },
        ],
        requirements: vec![
            SpecRequirement {
                id: "REQ-01".to_string(),
                title: "Edge CDN".to_string(),
                priority: RequirementPriority::Hard,
                section_hint: Some(0),
                expected_services: vec!["amazon-cloudfront".to_string()],
                target_page_id: "page_edge_compute".to_string(),
            },
            SpecRequirement {
                id: "REQ-02".to_string(),
                title: "Org Governance".to_string(),
                priority: RequirementPriority::Hard,
                section_hint: None,
                expected_services: vec!["aws-organizations".to_string()],
                target_page_id: "page_governance_edge".to_string(),
            },
        ],
        cross_page_links: Vec::new(),
        source_sections: Vec::new(),
        assumptions: Vec::new(),
        ambiguities: Vec::new(),
        unknown_services: Vec::new(),
        blueprint_hash: String::new(),
    };
    validate_and_normalize_blueprint(&mut bp_empty_secs, &sections, 4, 40)?;
    assert_eq!(bp_empty_secs.pages[0].section_indices, vec![0]);
    assert_eq!(bp_empty_secs.pages[1].section_indices, vec![0, 1]);

    // 2. End-to-end Stage-2 recovery on `page_edge_compute` (Conflict -> ValidationFailed -> valid with `two_way`)
    //    and `page_governance_edge` (illegal AWS scope in subnet -> valid regional/account scope).
    struct Stage2RecoveryMock(Mutex<Vec<String>>);
    impl AiProviderPort for Stage2RecoveryMock {
        fn provider_id(&self) -> &str {
            "stage2-recovery-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "stage2-recovery-mock".to_string(),
                model_id: "mock-b7-4".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 16_384,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            let bp = json!({
                "project_summary": "Edge compute and governance",
                "pages": [
                    {
                        "page_id": "page_edge_compute",
                        "page_name": "Edge Compute",
                        "tier_focus": "CloudFront/WAF/ECS",
                        "section_indices": [],
                        "estimated_services": ["amazon-cloudfront", "amazon-elastic-container-service"],
                        "shared_boundary_refs": []
                    },
                    {
                        "page_id": "page_governance_edge",
                        "page_name": "Governance & Edge",
                        "tier_focus": "Organizations/IAM/WAF",
                        "section_indices": [1],
                        "estimated_services": ["aws-organizations", "aws-waf"],
                        "shared_boundary_refs": []
                    }
                ],
                "requirements": [
                    {
                        "id": "REQ-01",
                        "title": "Edge Compute",
                        "priority": "hard",
                        "expected_services": ["amazon-cloudfront", "amazon-elastic-container-service"],
                        "target_page_id": "page_edge_compute"
                    },
                    {
                        "id": "REQ-02",
                        "title": "Governance Edge",
                        "priority": "hard",
                        "section_hint": 1,
                        "expected_services": ["aws-organizations", "aws-waf"],
                        "target_page_id": "page_governance_edge"
                    }
                ],
                "cross_page_links": []
            })
            .to_string();
            Box::pin(async move {
                let idx = if let Ok(mut g) = self.0.lock() {
                    g.push(request.user_prompt.clone());
                    g.len()
                } else {
                    1
                };
                let content = match idx {
                    1 => bp,
                    // page_edge_compute Pass 1: stale fingerprint copied from example -> Conflict!
                    2 => json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": "page_edge_compute",
                        "base_topology_fingerprint": "sha256:COPY_FROM_CONTEXT",
                        "summary": "Stale fp",
                        "source": { "actor": "ai", "request_id": "r1" },
                        "operations": [
                            { "op": "add_node", "node": { "id": "cf", "kind": "service", "label": "Amazon CloudFront" } }
                        ]
                    })
                    .to_string(),
                    // page_edge_compute Pass 2: uses expected fp, triggers SchemaError::ValidationFailed (missing parent)
                    3 => copy_fp_patch(
                        "page_edge_compute",
                        &request.user_prompt,
                        json!([
                            { "op": "add_node", "node": { "id": "cf", "kind": "service", "label": "Amazon CloudFront", "parent": "nonexistent_parent_box" } }
                        ]),
                    ),
                    // page_edge_compute Pass 3: fixed hierarchy + enum alias `two_way`
                    4 => copy_fp_patch(
                        "page_edge_compute",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_c", "kind": "AwsCloud", "label": "AWS Cloud" } },
                            { "op": "add_container", "container": { "id": "vpc_e", "kind": "vpc", "label": "Edge VPC", "parent": "aws_c" } },
                            { "op": "add_container", "container": { "id": "priv_e", "kind": "private_subnet", "label": "Private Subnet", "parent": "vpc_e" } },
                            { "op": "add_node", "node": { "id": "cf_edge", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_c" } },
                            { "op": "add_node", "node": { "id": "ecs_edge", "kind": "service", "label": "Amazon ECS", "parent": "priv_e" } },
                            { "op": "add_edge", "edge": { "id": "e_cf_ecs", "from": "cf_edge", "to": "ecs_edge", "label": "Origin", "direction": "two_way" } }
                        ]),
                    ),
                    // page_governance_edge Pass 1: illegal AWS placement (CloudFront/WAF/Orgs inside private_subnet)
                    5 => copy_fp_patch(
                        "page_governance_edge",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_g", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_container", "container": { "id": "vpc_g", "kind": "vpc", "label": "Gov VPC", "parent": "aws_g" } },
                            { "op": "add_container", "container": { "id": "sub_g", "kind": "private_subnet", "label": "Bad Subnet", "parent": "vpc_g" } },
                            { "op": "add_node", "node": { "id": "waf_bad", "kind": "service", "label": "AWS WAF", "parent": "sub_g" } }
                        ]),
                    ),
                    // page_governance_edge Pass 2: fixed placement in aws_cloud / aws_account
                    _ => copy_fp_patch(
                        "page_governance_edge",
                        &request.user_prompt,
                        json!([
                            { "op": "add_container", "container": { "id": "aws_g", "kind": "aws_cloud", "label": "AWS Cloud" } },
                            { "op": "add_container", "container": { "id": "acct_g", "kind": "aws_account", "label": "Security Account", "parent": "aws_g" } },
                            { "op": "add_node", "node": { "id": "orgs_g", "kind": "service", "label": "AWS Organizations", "parent": "aws_g" } },
                            { "op": "add_node", "node": { "id": "waf_g", "kind": "service", "label": "AWS WAF", "parent": "acct_g" } },
                            { "op": "add_edge", "edge": { "id": "e_orgs_waf", "from": "orgs_g", "to": "waf_g", "label": "Guardrails", "direction": "one_way" } }
                        ]),
                    ),
                };
                Ok(AiCompletionResponse {
                    provider_id: "stage2-recovery-mock".to_string(),
                    model_id: "mock-b7-4".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let prd = format!(
        "# 1. Edge Compute\n{}\n\n# 2. Governance & Edge\n{}",
        "Amazon CloudFront edge caching and Amazon ECS Fargate compute tier. ".repeat(30),
        "AWS Organizations multi-account guardrails and AWS WAF edge protection. ".repeat(30),
    );
    let prov = Stage2RecoveryMock(Mutex::new(Vec::new()));
    let cfg = SemanticHealConfig {
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &prov,
        registry: &registry,
        document_id: "doc_b7_4_recovery",
        document_title: "B7-4 Recovery",
        user_prompt: &prd,
        request_id: "req-b7-4-recovery",
        config: &cfg,
        max_pages: 4,
        max_requirements: 40,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")??;

    assert_eq!(res.document.pages.len(), 2);
    assert!(
        !res.validation.has_errors(),
        "unexpected validation errors: {:?}",
        res.validation.issues
    );
    assert_eq!(res.coverage_report.coverage_pct, 100.0);

    let prompts = prov.0.lock().map(|g| g.clone()).unwrap_or_default();
    assert_eq!(prompts.len(), 6);
    // Pass 1 of page_edge_compute still gets non-empty SCOPED SPEC SECTIONS via fallback
    assert!(prompts[1].contains("### [0] 1. Edge Compute"));
    assert!(prompts[1].contains("NEVER inside `region`"));
    // Pass 2 of page_edge_compute gets Conflict feedback + expected fingerprint + PASS RECOVERY REMINDER
    assert!(prompts[2].contains("PATCH_CONFLICT_TOPOLOGY"));
    assert!(prompts[2].contains("expected base_topology_fingerprint='sha256:"));
    assert!(prompts[2].contains("PASS RECOVERY REMINDER"));
    // Pass 3 of page_edge_compute gets actionable SCHEMA_MISSING_PARENT diagnostic
    assert!(prompts[3].contains("SCHEMA_MISSING_PARENT"));
    assert!(prompts[3].contains("nonexistent_parent_box"));
    // Pass 2 of page_governance_edge gets AWS scope error + PASS RECOVERY REMINDER
    assert!(prompts[5].contains("INVALID_AWS_SCOPE"));
    assert!(prompts[5].contains("PASS RECOVERY REMINDER"));

    // 3. When all 3 passes fail, error includes bounded pass_history (`pass1[...]: ... || pass2[...] || pass3[...]`).
    struct AlwaysEmptyProvider;
    impl AiProviderPort for AlwaysEmptyProvider {
        fn provider_id(&self) -> &str {
            "always-empty"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "always-empty".to_string(),
                model_id: "m1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 16_384,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                let content = if request.user_prompt.contains("SPEC MANIFEST") {
                    json!({
                        "project_summary": "Always empty",
                        "pages": [{
                            "page_id": "page_main",
                            "page_name": "Main",
                            "tier_focus": "Edge",
                            "section_indices": [0],
                            "estimated_services": ["amazon-cloudfront"],
                            "shared_boundary_refs": []
                        }],
                        "requirements": [{
                            "id": "REQ-01",
                            "title": "Edge",
                            "priority": "hard",
                            "section_hint": 0,
                            "expected_services": ["amazon-cloudfront"],
                            "target_page_id": "page_main"
                        }],
                        "cross_page_links": []
                    })
                    .to_string()
                } else {
                    copy_fp_patch("page_main", &request.user_prompt, json!([]))
                };
                Ok(AiCompletionResponse {
                    provider_id: "always-empty".to_string(),
                    model_id: "m1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let fail_res = block_on_ready(run_long_spec_synthesis(LongSpecSynthesisRequest {
        provider: &AlwaysEmptyProvider,
        registry: &registry,
        document_id: "doc_hist",
        document_title: "History",
        user_prompt: &prd,
        request_id: "req-hist",
        config: &cfg,
        max_pages: 2,
        max_requirements: 20,
        coverage_threshold_pct: 85,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?;
    let err_msg = fail_res.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err_msg.contains("history:"));
    assert!(err_msg.contains("pass1[AI_SCHEMA_ERROR]: AI_EMPTY_PAGE_SYNTHESIS"));
    assert!(err_msg.contains("pass2[AI_SCHEMA_ERROR]: AI_EMPTY_PAGE_SYNTHESIS"));
    assert!(err_msg.contains("pass3[AI_SCHEMA_ERROR]: AI_EMPTY_PAGE_SYNTHESIS"));

    // 4. Multi-byte UTF-8 requirement ID (`"Yêu-1"`) must NEVER panic on byte slicing inside `normalize_req_id`.
    let utf8_bp = json!({
        "project_summary": "UTF-8 req id safety",
        "pages": [{ "page_id": "page_a", "page_name": "A", "section_indices": [0] }],
        "requirements": [{ "id": "Yêu-1", "title": "Vietnamese ID", "target_page_id": "page_a" }]
    })
    .to_string();
    let utf8_res = parse_and_validate_blueprint(&utf8_bp, &sections, 4, 40);
    assert!(utf8_res.is_err());
    Ok(())
}
