//! Tests for whitespace-loop truncation diagnostics, recovery prompts, and retry escalation.

use std::collections::VecDeque;
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    compute_effective_long_spec_budget, run_semantic_healing_request, HealRoundOutcome,
    MonotonicBudgetTracker, SemanticHealConfig, SemanticHealRequest, SemanticHealStatus,
};
use p2a_ai::long_spec::{
    analyze_spec, build_blueprint_source_sections, decompose_spec_to_blueprint,
    synthesize_blueprint_pages, validate_and_normalize_blueprint, ArchitectureBlueprint,
    DecomposeInput, LongSpecMode, PlannedPage, PlannerInput, RequirementPriority, SpecRequirement,
};
use p2a_ai::parser::{extract_and_parse_wire_patch, inspect_wire_truncation};
use p2a_ai::{
    ai_error_codes, build_completion_request, NoopProgressSink, PromptBuildInput,
    TRUNCATION_RECOVERY_NOTE,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, FixedClock, NetworkState,
    NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
use p2a_schema::{
    AiSelection, ArchitectureDocument, ValidationIssue, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use serde_json::json;

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future returned Pending in single-poll test executor".into()),
    }
}

fn empty_doc(page_id: &str) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "doc_trunc_recovery".to_string(),
            title: "Truncation Recovery Test".to_string(),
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

struct StubProvider {
    replies: Mutex<VecDeque<String>>,
    seen_requests: Mutex<Vec<AiCompletionRequest>>,
}

impl StubProvider {
    fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            seen_requests: Mutex::new(Vec::new()),
        }
    }

    fn captured(&self) -> Vec<AiCompletionRequest> {
        self.seen_requests
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for StubProvider {
    fn provider_id(&self) -> &str {
        "stub-trunc"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "stub-trunc".to_string(),
            model_id: "deepseek-chat".to_string(),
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
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if let Ok(mut guard) = self.seen_requests.lock() {
                guard.push(request.clone());
            }
            let raw_content = self
                .replies
                .lock()
                .map_err(|_| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "mutex poisoned",
                        false,
                    )
                })?
                .pop_front()
                .ok_or_else(|| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "no stubbed reply remaining",
                        false,
                    )
                })?;
            let content = if raw_content.contains("__COPY_FP__") {
                let fp = request
                    .user_prompt
                    .split("\"base_topology_fingerprint\":\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("sha256:missing");
                raw_content.replace("__COPY_FP__", fp)
            } else {
                raw_content
            };
            Ok(AiCompletionResponse {
                provider_id: "stub-trunc".to_string(),
                model_id: "deepseek-chat".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(100),
                    output_tokens: Some(150),
                    total_tokens: Some(250),
                },
            })
        })
    }
}

#[test]
fn whitespace_loop_truncation_reveals_pre_loop_json_tail_and_redacts_secrets(
) -> Result<(), Box<dyn Error>> {
    let secret = "sk-proj-truncationsecret9876543210";
    let json_prefix = format!(
        r#"{{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","operations":[{{"op":"add_node","node_hint":"key {secret}""#
    );
    let ws_loop: String = "\n\n \r\n\n ".chars().cycle().take(500).collect();
    assert_eq!(ws_loop.len(), 500);
    let payload = format!("{json_prefix}{ws_loop}");

    let diag = inspect_wire_truncation(&payload).ok_or("expected TruncatedResponseDiagnostic")?;
    assert_eq!(diag.unclosed_depth, 2);
    assert!(!diag.in_string);
    assert!(diag.redacted_tail.chars().count() <= 160);
    assert!(diag.redacted_tail.contains("[+500B whitespace loop]"));
    assert!(diag.redacted_tail.contains("node_hint"));
    assert!(diag.redacted_tail.contains("[REDACTED]"));
    assert!(!diag.redacted_tail.contains(secret));

    let err = extract_and_parse_wire_patch(&payload)
        .err()
        .ok_or("expected AI_RESPONSE_TRUNCATED error")?;
    assert_eq!(err.code(), ai_error_codes::RESPONSE_TRUNCATED);
    assert!(!err.to_string().contains(secret));
    assert!(err.to_string().contains("[+500B whitespace loop]"));

    // Multi-byte UTF-8 before whitespace loop truncates safely on char boundaries.
    let utf8_prefix = format!(
        r#"{{"patch_kind":"topology","operations":[{{"label":"{}""#,
        "kiến trúc 🚀 ".repeat(20)
    );
    let utf8_ws: String = "\r\n \n ".chars().cycle().take(64).collect();
    let utf8_payload = format!("{utf8_prefix}{utf8_ws}");
    let utf8_diag = inspect_wire_truncation(&utf8_payload)
        .ok_or("expected UTF-8 TruncatedResponseDiagnostic")?;
    assert_eq!(utf8_diag.unclosed_depth, 2);
    assert!(!utf8_diag.in_string);
    assert!(utf8_diag.redacted_tail.chars().count() <= 160);
    assert!(utf8_diag.redacted_tail.contains("[+64B whitespace loop]"));

    // Short trailing whitespace (< 32 bytes) keeps normal tail without whitespace-loop suffix.
    let short_ws_payload = format!("{json_prefix}  \r\n  ");
    let short_diag = inspect_wire_truncation(&short_ws_payload)
        .ok_or("expected short-ws TruncatedResponseDiagnostic")?;
    assert!(!short_diag.redacted_tail.contains("whitespace loop]"));
    assert!(!short_diag.redacted_tail.contains(secret));

    Ok(())
}

#[test]
fn build_completion_request_escalates_temperature_and_disables_json_mode_after_truncation(
) -> Result<(), Box<dyn Error>> {
    let empty = empty_doc("page_main");

    let (r1_req, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r1",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: Vec::new(),
        heal_round: 1,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r1_req.temperature_tenths, 1);
    assert!(r1_req.expect_json);
    assert!(!r1_req.user_prompt.contains("TRUNCATION RECOVERY"));
    assert!(r1_req
        .system_prompt
        .contains("compact single-line JSON, no blank lines"));

    let trunc_issue = vec![ValidationIssue::error(
        ai_error_codes::RESPONSE_TRUNCATED,
        "$",
        "truncated before closing braces",
    )];

    let (r2_trunc, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r2-trunc",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: trunc_issue.clone(),
        heal_round: 2,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r2_trunc.temperature_tenths, 3);
    assert!(!r2_trunc.expect_json);
    assert!(r2_trunc.user_prompt.contains(TRUNCATION_RECOVERY_NOTE));
    assert!(r2_trunc.user_prompt.contains(
        "Emit compact minified single-line JSON (no pretty-printing, indentation, or blank lines)"
    ));

    let (r3_trunc, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r3-trunc",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: trunc_issue,
        heal_round: 3,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r3_trunc.temperature_tenths, 5);
    assert!(!r3_trunc.expect_json);
    assert!(r3_trunc.user_prompt.contains(TRUNCATION_RECOVERY_NOTE));

    // Non-truncation wire retry escalates temperature (2 -> 3) while keeping expect_json = true.
    let wire_issue = vec![ValidationIssue::error(
        ai_error_codes::WIRE_CONTRACT_VIOLATION,
        "$",
        "missing operations",
    )];
    let (r2_wire, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r2-wire",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: wire_issue.clone(),
        heal_round: 2,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r2_wire.temperature_tenths, 2);
    assert!(r2_wire.expect_json);
    assert!(!r2_wire.user_prompt.contains("TRUNCATION RECOVERY"));

    let (r3_wire, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r3-wire",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: wire_issue,
        heal_round: 3,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r3_wire.temperature_tenths, 3);
    assert!(r3_wire.expect_json);

    // Quality refinement (Warning-only feedback) stays at temperature_tenths = 1 and expect_json = true.
    let (r2_quality, _) = build_completion_request(PromptBuildInput {
        request_id: "req-r2-qual",
        model: Some("deepseek-chat".to_string()),
        user_prompt: "Create serverless Lambda + S3 bucket in us-east-1",
        document: &empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: vec![ValidationIssue::warning(
            "BP_TEST_WARNING",
            "$.operations",
            "quality warning",
        )],
        heal_round: 2,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    assert_eq!(r2_quality.temperature_tenths, 1);
    assert!(r2_quality.expect_json);
    assert!(!r2_quality.user_prompt.contains("TRUNCATION RECOVERY"));

    Ok(())
}

#[test]
fn semantic_healing_recovers_from_whitespace_loop_truncation_on_round_2(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        model: Some("deepseek-chat".to_string()),
        ..Default::default()
    };

    let ws_loop: String = "\n\n \r\n\n ".chars().cycle().take(500).collect();
    let r1_truncated = format!(
        r#"{{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"__COPY_FP__","operations":[{{"op":"add_container","container":{{"id":"aws_cloud","kind":"aws_cloud","label":"AWS Cloud"}}{ws_loop}"#
    );
    let r2_valid = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Compact serverless upload flow",
        "source": { "actor": "ai", "request_id": "trunc-r2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "Primary Region", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            {
                "op": "add_node",
                "node": {
                    "id": "ingest_lambda",
                    "kind": "service",
                    "label": "AWS Lambda",
                    "parent": "region_east",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:compute:aws-lambda",
                        "kind": "service",
                        "slug": "aws-lambda"
                    }
                }
            },
            {
                "op": "add_node",
                "node": {
                    "id": "data_bucket",
                    "kind": "service",
                    "label": "Amazon S3",
                    "parent": "region_east",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:storage:amazon-simple-storage-service",
                        "kind": "service",
                        "slug": "amazon-simple-storage-service"
                    }
                }
            },
            {
                "op": "add_edge",
                "edge": {
                    "id": "edge_lambda_s3",
                    "from": "ingest_lambda",
                    "to": "data_bucket",
                    "label": "PutObject",
                    "description": "Write payload via TLS with SSE-S3 encryption",
                    "direction": "one_way"
                }
            }
        ]
    })
    .to_string();

    let stub = StubProvider::new(vec![r1_truncated, r2_valid]);
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create Lambda writing to S3 in us-east-1",
        selection: AiSelection::default(),
        request_id: "trunc-heal-e2e",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    assert_eq!(outcome.traces.len(), 2);
    assert_eq!(outcome.traces[0].outcome, HealRoundOutcome::WireParseFailed);
    assert_eq!(outcome.traces[1].outcome, HealRoundOutcome::Passed);

    let captured = stub.captured();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0].temperature_tenths, 1);
    assert!(captured[0].expect_json);
    assert_eq!(captured[1].temperature_tenths, 3);
    assert!(!captured[1].expect_json);
    assert!(captured[1].user_prompt.contains(TRUNCATION_RECOVERY_NOTE));
    assert!(captured[1].user_prompt.contains("[+500B whitespace loop]"));

    Ok(())
}

#[test]
fn decompose_spec_to_blueprint_retry_after_truncation_disables_json_mode_and_raises_temp(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let prd = "# Core API\nLambda processes events and stores artifacts in Amazon S3.\n# Data Store\nAmazon DynamoDB stores metadata records.";
    let analysis = analyze_spec(prd)?;
    let (source_sections, _) = build_blueprint_source_sections(prd, &analysis);
    let cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        model: Some("deepseek-chat".to_string()),
        ..Default::default()
    };

    let ws_loop: String = "\n\n \r\n\n ".chars().cycle().take(128).collect();
    let truncated_bp = format!(
        r#"{{"project_summary":"Event platform","pages":[{{"page_id":"page_core","page_name":"Core""{ws_loop}"#
    );
    let valid_bp = json!({
        "project_summary": "Event platform using Lambda, S3, and DynamoDB",
        "pages": [{
            "page_id": "page_core",
            "page_name": "Core & Data",
            "tier_focus": "Lambda/S3/DDB",
            "section_indices": [0, 1],
            "estimated_services": ["aws-lambda", "amazon-simple-storage-service", "amazon-dynamodb"],
            "shared_boundary_refs": []
        }],
        "requirements": [{
            "id": "REQ-01",
            "title": "Process events and persist artifacts",
            "priority": "hard",
            "section_hint": 0,
            "expected_services": ["aws-lambda", "amazon-simple-storage-service", "amazon-dynamodb"],
            "target_page_id": "page_core"
        }],
        "cross_page_links": [],
        "assumptions": [],
        "ambiguities": [],
        "unknown_services": []
    })
    .to_string();

    let stub = StubProvider::new(vec![truncated_bp, valid_bp]);
    let caps = stub.capabilities();
    let budget = compute_effective_long_spec_budget(
        analysis.tier,
        cfg.max_output_tokens,
        false,
        &caps,
        &cfg.egress_policy,
        &cfg.admission_policy,
        cfg.deadline_ms,
    );
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let clock = FixedClock::new(10, 0);

    let (bp, used_fallback) = block_on_ready(decompose_spec_to_blueprint(DecomposeInput {
        provider: &stub,
        registry: &registry,
        prompt: prd,
        analysis: &analysis,
        source_sections: &source_sections,
        request_id: "bp-trunc-retry",
        config: &cfg,
        max_pages: 4,
        max_requirements: 40,
        tracker: &mut tracker,
        clock: &clock,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert!(!used_fallback);
    assert_eq!(bp.pages.len(), 1);
    assert_eq!(bp.pages[0].page_id, "page_core");

    let captured = stub.captured();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0].temperature_tenths, 1);
    assert!(captured[0].expect_json);
    assert_eq!(captured[1].temperature_tenths, 3);
    assert!(!captured[1].expect_json);
    assert!(captured[1].user_prompt.contains(TRUNCATION_RECOVERY_NOTE));

    Ok(())
}

#[test]
fn planner_page_retry_after_truncation_disables_json_mode_and_preserves_temp_escalation(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let prd = "# Serverless Page\nLambda writes uploaded objects to Amazon S3 in us-east-1.";
    let analysis = analyze_spec(prd)?;
    let (source_sections, _) = build_blueprint_source_sections(prd, &analysis);
    let mut blueprint = ArchitectureBlueprint {
        project_summary: "Serverless S3 upload".to_string(),
        requirements: vec![SpecRequirement {
            id: "REQ-01".to_string(),
            title: "Lambda writes S3".to_string(),
            priority: RequirementPriority::Hard,
            section_hint: Some(0),
            expected_services: vec![
                "aws-lambda".to_string(),
                "amazon-simple-storage-service".to_string(),
            ],
            target_page_id: "page_main".to_string(),
        }],
        pages: vec![PlannedPage {
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            tier_focus: "Serverless".to_string(),
            section_indices: vec![0],
            estimated_services: vec![
                "aws-lambda".to_string(),
                "amazon-simple-storage-service".to_string(),
            ],
            shared_boundary_refs: Vec::new(),
        }],
        cross_page_links: Vec::new(),
        source_sections: source_sections.clone(),
        assumptions: Vec::new(),
        ambiguities: Vec::new(),
        unknown_services: Vec::new(),
        blueprint_hash: String::new(),
    };
    validate_and_normalize_blueprint(&mut blueprint, &source_sections, 4, 40)?;

    let cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        model: Some("deepseek-chat".to_string()),
        ..Default::default()
    };

    let ws_loop: String = "\n\n \r\n\n ".chars().cycle().take(200).collect();
    let pass1_trunc = format!(
        r#"{{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"__COPY_FP__","operations":[{{"op":"add_container","container":{{"id":"aws_cloud","kind":"aws_cloud","label":"AWS Cloud"}}{ws_loop}"#
    );
    let pass2_valid = json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Serverless page",
        "source": { "actor": "ai", "request_id": "p2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "Region", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            {
                "op": "add_node",
                "node": {
                    "id": "fn_upload",
                    "kind": "service",
                    "label": "AWS Lambda",
                    "parent": "region_east",
                    "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" }
                }
            },
            {
                "op": "add_node",
                "node": {
                    "id": "bucket_upload",
                    "kind": "service",
                    "label": "Amazon S3",
                    "parent": "region_east",
                    "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:storage:amazon-simple-storage-service", "kind": "service", "slug": "amazon-simple-storage-service" }
                }
            },
            {
                "op": "add_edge",
                "edge": { "id": "e_fn_s3", "from": "fn_upload", "to": "bucket_upload", "label": "PutObject", "direction": "one_way" }
            }
        ]
    })
    .to_string();

    let stub = StubProvider::new(vec![pass1_trunc, pass2_valid]);
    let caps = stub.capabilities();
    let budget = compute_effective_long_spec_budget(
        analysis.tier,
        cfg.max_output_tokens,
        false,
        &caps,
        &cfg.egress_policy,
        &cfg.admission_policy,
        cfg.deadline_ms,
    );
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let clock = FixedClock::new(10, 0);

    let (doc, _warnings) = block_on_ready(synthesize_blueprint_pages(PlannerInput {
        provider: &stub,
        registry: &registry,
        document_id: "doc_planner_trunc",
        document_title: "Planner Trunc Test",
        prompt: prd,
        analysis: &analysis,
        blueprint: &blueprint,
        config: &cfg,
        tracker: &mut tracker,
        clock: &clock,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(doc.pages.len(), 1);
    assert_eq!(doc.pages[0].topology.nodes.len(), 2);

    let captured = stub.captured();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0].temperature_tenths, 1);
    assert!(captured[0].expect_json);
    assert_eq!(captured[1].temperature_tenths, 3);
    assert!(!captured[1].expect_json);
    assert!(captured[1].user_prompt.contains(TRUNCATION_RECOVERY_NOTE));

    Ok(())
}
