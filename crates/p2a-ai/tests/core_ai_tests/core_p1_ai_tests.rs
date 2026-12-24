use std::collections::BTreeMap;
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    run_semantic_healing_request, LongSpecAdmissionPolicy, SemanticHealConfig, SemanticHealRequest,
};
use p2a_ai::prompt::{classify_workload_intent, WorkloadIntent};
use p2a_ai::{
    ai_error_codes, build_completion_request, select_catalog_hints, NoopProgressSink,
    PromptBuildInput,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiImageAttachment,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, ClockPort, FixedClock,
    NetworkState, NeverCancelled, PortError, TokenUsage,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Node, NodeKind, Topology};
use p2a_schema::{
    fingerprint_topology, AiSelection, ArchitectureDocument, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use p2a_validator::ValidatorOptions;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future returned Pending in single-poll test executor".into()),
    }
}

fn empty_doc() -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc_core_p1_3".to_string(),
            title: "Core P1-3".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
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

#[test]
fn workload_intent_gates_dqa5_incident_agent_rules() -> Result<(), Box<dyn Error>> {
    let doc = empty_doc();

    let web_prompt = "Build a 3-tier web app with CloudFront, ALB, ECS, and RDS";
    assert_eq!(
        classify_workload_intent(web_prompt, &doc, "page_main"),
        WorkloadIntent::ServerlessWeb
    );
    let (web_req, _) = build_completion_request(PromptBuildInput {
        request_id: "web-1",
        model: None,
        user_prompt: web_prompt,
        document: &doc,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: Vec::new(),
        heal_round: 1,
        max_output_tokens: 4096,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert!(!web_req.system_prompt.contains("secret/token-fetch"));
    assert!(!web_req.system_prompt.contains("Orchestrator"));
    assert!(!web_req.system_prompt.contains("telemetry-read"));
    assert!(!web_req.system_prompt.contains("repo-read"));

    let automation_prompt =
        "Create an incident remediation orchestrator reading SSM parameter store and opening GitHub PRs";
    assert_eq!(
        classify_workload_intent(automation_prompt, &doc, "page_main"),
        WorkloadIntent::EventDrivenAutomation
    );
    let (inc_req, _) = build_completion_request(PromptBuildInput {
        request_id: "inc-1",
        model: None,
        user_prompt: automation_prompt,
        document: &doc,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: Vec::new(),
        heal_round: 1,
        max_output_tokens: 4096,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert!(inc_req.system_prompt.contains("secret/token"));
    assert!(inc_req.system_prompt.contains("telemetry-read"));
    assert!(inc_req.system_prompt.contains("repo-read"));

    let mut orch_doc = empty_doc();
    orch_doc.pages[0].topology.nodes.push(Node {
        id: "orch_lambda".to_string(),
        kind: NodeKind::Service,
        label: "Incident Orchestrator".to_string(),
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
    });
    assert_eq!(
        classify_workload_intent("Add retry policy", &orch_doc, "page_main"),
        WorkloadIntent::EventDrivenAutomation
    );
    Ok(())
}

#[test]
fn short_bilingual_prompts_match_multi_word_and_vietnamese_catalog_hints(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = empty_doc();

    for (prompt, expected_slug) in [
        (
            "Thiết kế hệ thống dùng api gateway và lambda",
            "amazon-api-gateway",
        ),
        (
            "Xây dựng hàng đợi tin nhắn xử lý bất đồng bộ",
            "amazon-simple-queue-service",
        ),
        ("Tạo workflow với step functions", "aws-step-functions"),
    ] {
        assert!(prompt.chars().count() < 400);
        let hints = select_catalog_hints(
            &registry,
            prompt,
            &doc,
            "page_main",
            &AiSelection::default(),
            12,
        );
        assert!(
            hints.len() <= 12,
            "hints length {} must respect max_hints=12",
            hints.len()
        );
        assert!(
            hints.iter().any(|h| h.slug == expected_slug),
            "expected '{expected_slug}' for short prompt '{prompt}', got: {:?}",
            hints.iter().map(|h| h.slug.as_str()).collect::<Vec<_>>()
        );
    }
    Ok(())
}

struct VisionDeadlineProvider {
    clock: Arc<FixedClock>,
    pass1_json: String,
    pass2_json: String,
    call_count: std::sync::Mutex<u32>,
}

impl AiProviderPort for VisionDeadlineProvider {
    fn provider_id(&self) -> &str {
        "vision-deadline-stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "vision-deadline-stub".to_string(),
            model_id: "vision-model".to_string(),
            supports_structured_json: true,
            supports_vision: true,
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
            let mut count = self.call_count.lock().map_err(|_| PortError::cancelled())?;
            *count += 1;
            let content = if *count == 1 {
                self.pass1_json.clone()
            } else {
                // Advance simulated clock beyond deadline during Pass-2 provider call.
                self.clock.set_monotonic_ms(2_000);
                self.pass2_json.clone()
            };
            Ok(AiCompletionResponse {
                provider_id: "vision-deadline-stub".to_string(),
                model_id: "vision-model".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(50),
                    output_tokens: Some(50),
                    total_tokens: Some(100),
                },
            })
        })
    }
}

#[test]
fn vision_audit_records_elapsed_and_enforces_deadline_post_pass2() -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = empty_doc();
    let fp = fingerprint_topology(&doc)?;
    // Pass-1 creates 2 component_groups without cross-group edges so Pass-2 audit triggers.
    let pass1_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp,
        "summary": "Pass 1",
        "source": { "actor": "ai", "request_id": "v1" },
        "operations": [
            { "op": "add_container", "container": { "id": "grp_a", "kind": "component_group", "label": "Group A" } },
            { "op": "add_container", "container": { "id": "grp_b", "kind": "component_group", "label": "Group B" } },
            { "op": "add_node", "node": { "id": "fn_a", "kind": "service", "label": "AWS Lambda", "parent": "grp_a", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "bkt_b", "kind": "service", "label": "Amazon S3", "parent": "grp_b", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:storage:amazon-simple-storage-service", "kind": "service", "slug": "amazon-simple-storage-service" } } }
        ]
    })
    .to_string();
    let pass2_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "ignored",
        "summary": "Pass 2",
        "source": { "actor": "ai", "request_id": "v2" },
        "operations": []
    })
    .to_string();

    let clock = Arc::new(FixedClock::zero());
    let provider = VisionDeadlineProvider {
        clock: Arc::clone(&clock),
        pass1_json,
        pass2_json,
        call_count: std::sync::Mutex::new(0),
    };
    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let clock_port: Arc<dyn ClockPort> = clock;
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        deadline_ms: Some(1_000),
        admission_policy: LongSpecAdmissionPolicy::default(),
        clock: Some(clock_port),
        validator_options: ValidatorOptions::default(),
        ..Default::default()
    };

    let err = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-deadline",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))?
    .err()
    .ok_or("expected DEADLINE_EXCEEDED after Pass-2 elapsed beyond deadline")?;
    assert_eq!(err.code(), ai_error_codes::DEADLINE_EXCEEDED);
    Ok(())
}
