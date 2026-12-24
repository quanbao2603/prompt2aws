//! Deterministic characterization tests locking `EXT-B` Group 1 (`p2a-ai`) behavior
//! across `parser/{mod,extract,aliases,wire}`, `long_spec/planner/{mod,sections,budget}`,
//! and `healer/loop_engine/{mod,diagnostics,repair}`.

use std::collections::VecDeque;
use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{
    compute_effective_long_spec_budget, run_semantic_healing_request, MonotonicBudgetTracker,
    SemanticHealConfig, SemanticHealRequest, SemanticHealStatus,
};
use p2a_ai::long_spec::planner::{synthesize_blueprint_pages, PlannerInput};
use p2a_ai::long_spec::{
    analyze_spec, build_blueprint_source_sections, build_single_page_fallback_blueprint,
    LongSpecMode, SpecTier,
};
use p2a_ai::parser::{
    extract_and_parse_wire_patch, inspect_wire_truncation, normalize_enum_key,
    TruncatedResponseDiagnostic, MAX_AI_RESPONSE_BYTES,
};
use p2a_ai::{ai_error_codes, NoopProgressSink};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, FixedClock, NetworkState,
    NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::{
    fingerprint_topology, parse_yaml, AiSelection, AnnotationKind, CatalogEntryKind, ContainerKind,
    EdgeDirection, EdgeEmphasis, EdgeRelation, EdgeSimActionType, NodeKind, PatchActor,
    TopologyOperation,
};

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("future returned Pending in single-poll test executor".into()),
    }
}

struct ScriptedProvider {
    replies: Mutex<VecDeque<String>>,
}

impl ScriptedProvider {
    fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
        }
    }
}

impl AiProviderPort for ScriptedProvider {
    fn provider_id(&self) -> &str {
        "ext-b-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "ext-b-mock".to_string(),
            model_id: "mock-model-v1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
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
                        "mutex poisoned",
                        false,
                    )
                })?
                .pop_front()
                .ok_or_else(|| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "no scripted reply left",
                        false,
                    )
                })?;
            Ok(AiCompletionResponse {
                provider_id: "ext-b-mock".to_string(),
                model_id: request.model.unwrap_or_else(|| "mock-model-v1".to_string()),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(40),
                    output_tokens: Some(60),
                    total_tokens: Some(100),
                },
            })
        })
    }
}

fn minimal_valid_patch_json() -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:baseline",
        "summary": "Valid characterization patch",
        "source": { "actor": "ai", "request_id": "char-1" },
        "operations": []
    })
    .to_string()
}

#[test]
fn parser_extracts_bare_fenced_prefixed_and_unclosed_fence_json() -> Result<(), Box<dyn Error>> {
    let base = minimal_valid_patch_json();

    let bare = extract_and_parse_wire_patch(&base)?;
    assert_eq!(bare.target_page_id, "page_main");
    assert_eq!(bare.summary, "Valid characterization patch");

    let fenced = format!("```json\n{base}\n```");
    assert_eq!(extract_and_parse_wire_patch(&fenced)?, bare);

    let prefixed = format!("Here is the patch:\n```JSON\r\n{base}\r\n```\nDone.");
    assert_eq!(extract_and_parse_wire_patch(&prefixed)?, bare);

    let unclosed_fence_complete_json = format!("```json\n{base}");
    assert_eq!(
        extract_and_parse_wire_patch(&unclosed_fence_complete_json)?,
        bare
    );

    let trailing_prose = format!("{base}\nTrailing explanation {{ignored}}");
    assert_eq!(extract_and_parse_wire_patch(&trailing_prose)?, bare);
    Ok(())
}

#[test]
fn parser_malformed_truncated_oversized_and_redaction_characterization(
) -> Result<(), Box<dyn Error>> {
    assert_eq!(MAX_AI_RESPONSE_BYTES, 1024 * 1024);

    // No `{` anywhere -> WIRE_CONTRACT_VIOLATION and None from inspect_wire_truncation.
    let plain = "No JSON payload returned by model.";
    assert_eq!(inspect_wire_truncation(plain), None);
    let plain_err = extract_and_parse_wire_patch(plain)
        .err()
        .ok_or("expected plain text failure")?;
    assert_eq!(plain_err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);

    // Closed object with bad syntax -> WIRE_CONTRACT_VIOLATION (not RESPONSE_TRUNCATED).
    let malformed = r#"{"patch_kind":"topology","operations":[,}"#;
    assert_eq!(inspect_wire_truncation(malformed), None);
    let mal_err = extract_and_parse_wire_patch(malformed)
        .err()
        .ok_or("expected malformed JSON failure")?;
    assert_eq!(mal_err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);

    // Closed object with missing required `target_page_id` -> WIRE_CONTRACT_VIOLATION.
    let missing_page = r#"{"patch_kind":"topology","patch_version":1,"base_topology_fingerprint":"sha256:x","operations":[]}"#;
    let mp_err = extract_and_parse_wire_patch(missing_page)
        .err()
        .ok_or("expected missing target_page_id failure")?;
    assert_eq!(mp_err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);

    // Truncated inside string with secret token -> deterministic diagnostic + redaction.
    let secret = "sk-proj-characterization9876543210";
    let trunc_in_str = format!(
        "```json\n{{\"target_page_id\":\"page_main\",\"operations\":[{{\"op\":\"add_node\",\"node\":{{\"label\":\"{secret}"
    );
    let diag: TruncatedResponseDiagnostic =
        inspect_wire_truncation(&trunc_in_str).ok_or("expected TruncatedResponseDiagnostic")?;
    assert!(diag.in_string);
    assert_eq!(diag.unclosed_depth, 3);
    assert!(diag.parser_offset > 0);
    assert_eq!(diag.response_sha256.len(), 64);
    assert!(!diag.redacted_tail.contains(secret));

    let trunc_err = extract_and_parse_wire_patch(&trunc_in_str)
        .err()
        .ok_or("expected RESPONSE_TRUNCATED")?;
    assert_eq!(trunc_err.code(), ai_error_codes::RESPONSE_TRUNCATED);
    assert!(!trunc_err.to_string().contains(secret));

    // Truncated outside string (escaped quote inside string does not fool scanner).
    let trunc_after_esc = r#"{"target_page_id":"page_\"main","operations":[{"op":"add_node""#;
    let diag2 = inspect_wire_truncation(trunc_after_esc)
        .ok_or("expected TruncatedResponseDiagnostic for unclosed array/object")?;
    assert!(!diag2.in_string);
    assert_eq!(diag2.unclosed_depth, 2);

    // Exact size cap enforcement.
    let pad_len = MAX_AI_RESPONSE_BYTES + 1 - r#"{"a":""}"#.len();
    let over_cap = format!("{{\"a\":\"{}\"}}", "a".repeat(pad_len));
    assert_eq!(over_cap.len(), MAX_AI_RESPONSE_BYTES + 1);
    let size_err = extract_and_parse_wire_patch(&over_cap)
        .err()
        .ok_or("expected RESPONSE_TOO_LARGE")?;
    assert_eq!(size_err.code(), ai_error_codes::RESPONSE_TOO_LARGE);
    Ok(())
}

#[test]
fn parser_aliases_omitted_null_and_inferred_fields_characterization() -> Result<(), Box<dyn Error>>
{
    assert_eq!(normalize_enum_key(""), "");
    assert_eq!(normalize_enum_key("   "), "");
    assert_eq!(normalize_enum_key("S3Bucket"), "s3_bucket");
    assert_eq!(normalize_enum_key("AWSCloud"), "aws_cloud");
    assert_eq!(normalize_enum_key("On-Premises "), "on_premises");
    assert_eq!(normalize_enum_key("two__way_"), "two_way");

    // Omitted `summary` and `source: null` -> deterministic defaults.
    let defaulted_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "source": null,
        "operations": [
            {
                "op": "AddContainer",
                "container": { "id": "c_cloud", "label": "AWS Cloud" }
            },
            {
                "op": "AddContainer",
                "container": { "id": "c_priv", "label": "App Private Subnet", "parent": "c_cloud" }
            },
            {
                "op": "AddContainer",
                "container": { "id": "c_other", "label": "Shared Components", "parent": "c_cloud" }
            },
            {
                "op": "AddNode",
                "node": {
                    "id": "n_res",
                    "kind": null,
                    "label": "Topic",
                    "parent": "c_cloud",
                    "catalog_ref": { "entry_id": "resource:integration:sns-topic" }
                }
            },
            {
                "op": "AddNode",
                "node": {
                    "id": "n_grp",
                    "kind": "Queue",
                    "label": "SQS",
                    "catalog_ref": { "entry_id": "group:aws:auto-scaling" }
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e1",
                    "from": "n_res",
                    "to": "n_grp",
                    "direction": null,
                    "relation": "async",
                    "style": { "emphasis": "Muted" },
                    "simulation_action": { "action_type": "Trigger" }
                }
            },
            {
                "op": "AddAnnotation",
                "annotation": { "id": "ann1", "text": "Default note kind" }
            },
            {
                "op": "UpdateNode",
                "id": "n_res",
                "changes": { "kind": null, "label": "Renamed Topic" }
            },
            {
                "op": "UpdateEdge",
                "id": "e1",
                "changes": { "direction": null, "label": "Renamed Edge" }
            }
        ]
    })
    .to_string();

    let parsed = extract_and_parse_wire_patch(&defaulted_patch)?;
    assert_eq!(parsed.summary, "AI topology patch");
    assert_eq!(parsed.source.actor, PatchActor::Ai);
    assert_eq!(parsed.source.request_id, "ai-wire-1");

    match &parsed.operations[0] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(container.kind, ContainerKind::AwsCloud);
        }
        other => return Err(format!("expected AddContainer, got {other:?}").into()),
    }
    match &parsed.operations[1] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(container.kind, ContainerKind::PrivateSubnet);
        }
        other => return Err(format!("expected AddContainer, got {other:?}").into()),
    }
    match &parsed.operations[2] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(container.kind, ContainerKind::ComponentGroup);
            assert_eq!(container.border_style, None);
        }
        other => return Err(format!("expected AddContainer, got {other:?}").into()),
    }
    match &parsed.operations[3] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::Service);
            let cref = node.catalog_ref.as_ref().ok_or("missing catalog_ref")?;
            assert_eq!(cref.catalog_id, "aws-icons");
            assert_eq!(cref.kind, CatalogEntryKind::Resource);
            assert_eq!(cref.slug, "sns-topic");
        }
        other => return Err(format!("expected AddNode, got {other:?}").into()),
    }
    match &parsed.operations[4] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::Queue);
            let cref = node.catalog_ref.as_ref().ok_or("missing catalog_ref")?;
            assert_eq!(cref.kind, CatalogEntryKind::Group);
            assert_eq!(cref.slug, "auto-scaling");
        }
        other => return Err(format!("expected AddNode, got {other:?}").into()),
    }
    match &parsed.operations[5] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::OneWay);
            assert_eq!(edge.relation, Some(EdgeRelation::EventTrigger));
            assert_eq!(
                edge.style.as_ref().and_then(|s| s.emphasis),
                Some(EdgeEmphasis::Muted)
            );
            assert_eq!(
                edge.simulation_action.as_ref().map(|a| a.action_type),
                Some(EdgeSimActionType::Trigger)
            );
        }
        other => return Err(format!("expected AddEdge, got {other:?}").into()),
    }
    match &parsed.operations[6] {
        TopologyOperation::AddAnnotation { annotation } => {
            assert_eq!(annotation.kind, AnnotationKind::Note);
        }
        other => return Err(format!("expected AddAnnotation, got {other:?}").into()),
    }
    match &parsed.operations[7] {
        TopologyOperation::UpdateNode { changes, .. } => {
            assert_eq!(changes.kind, None);
            assert_eq!(changes.label.as_deref(), Some("Renamed Topic"));
        }
        other => return Err(format!("expected UpdateNode, got {other:?}").into()),
    }
    match &parsed.operations[8] {
        TopologyOperation::UpdateEdge { changes, .. } => {
            assert_eq!(changes.direction, None);
            assert_eq!(
                changes.label.as_ref().and_then(|v| v.as_deref()),
                Some("Renamed Edge")
            );
        }
        other => return Err(format!("expected UpdateEdge, got {other:?}").into()),
    }

    // String `source` alias (`"llm"` -> `PatchActor::Ai`, `"human"` -> `PatchActor::User`).
    let string_source = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "source": "human",
        "operations": []
    })
    .to_string();
    let parsed_str_src = extract_and_parse_wire_patch(&string_source)?;
    assert_eq!(parsed_str_src.source.actor, PatchActor::User);
    Ok(())
}

#[test]
fn parser_coordinate_layout_unknown_and_xml_firewall_characterization() -> Result<(), Box<dyn Error>>
{
    let xml_payloads = [
        "<mxCell id=\"2\" value=\"EC2\"/>",
        "```xml\n<mxfile><diagram/></mxfile>\n```",
        "<mxGraphModel dx=\"100\"><root/></mxGraphModel>",
    ];
    for payload in xml_payloads {
        let err = extract_and_parse_wire_patch(payload)
            .err()
            .ok_or("expected XML firewall rejection")?;
        assert_eq!(err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);
    }

    let forbidden_json_payloads = [
        serde_json::json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": "sha256:abc",
            "source": { "actor": "ai", "request_id": "r1" },
            "operations": [{
                "op": "add_node",
                "node": { "id": "n1", "kind": "service", "label": "Lambda", "x": 10, "y": 20 }
            }]
        })
        .to_string(),
        serde_json::json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": "sha256:abc",
            "source": { "actor": "ai", "request_id": "r2" },
            "operations": [{
                "op": "add_edge",
                "edge": {
                    "id": "e1",
                    "from": "a",
                    "to": "b",
                    "direction": "one_way",
                    "waypoints": [{ "x": 1, "y": 2 }]
                }
            }]
        })
        .to_string(),
        serde_json::json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": "page_main",
            "base_topology_fingerprint": "sha256:abc",
            "source": { "actor": "ai", "request_id": "r3" },
            "unexpected_top_field": true,
            "operations": []
        })
        .to_string(),
    ];
    for payload in forbidden_json_payloads {
        let err = extract_and_parse_wire_patch(&payload)
            .err()
            .ok_or("expected coordinate/unknown field rejection")?;
        assert_eq!(err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);
    }
    Ok(())
}

#[test]
fn healer_loop_engine_and_planner_module_exports_characterization() -> Result<(), Box<dyn Error>> {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;
    let registry = CatalogRegistry::from_embedded()?;

    // 1. Healer loop_engine: round 1 wire error -> round 2 valid patch.
    let round2_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Add S3 bucket",
        "source": { "actor": "ai", "request_id": "healer-char-1" },
        "operations": [
            {
                "op": "AddNode",
                "node": {
                    "id": "s3_audit",
                    "kind": "Service",
                    "label": "Amazon S3",
                    "parent": "aws_cloud",
                    "catalog_ref": { "entry_id": "service:storage:amazon-simple-storage-service" }
                }
            }
        ]
    })
    .to_string();

    let healer_provider = ScriptedProvider::new(vec!["not json".to_string(), round2_patch]);
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        clock: Some(Arc::new(FixedClock::zero())),
        ..Default::default()
    };
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &healer_provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add SNS alerts",
        selection: AiSelection::default(),
        request_id: "req-ext-b-healer",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    assert_eq!(outcome.cumulative_tokens, 200);

    // 2. Long-spec planner: synthesize_blueprint_pages on a single-page fallback blueprint.
    let prompt = "# Incident Alerts\nSend CloudWatch alarm events to Lambda and SNS.";
    let analysis = analyze_spec(prompt)?;
    let (source_sections, _) = build_blueprint_source_sections(prompt, &analysis);
    let blueprint = build_single_page_fallback_blueprint(
        prompt,
        &analysis,
        &source_sections,
        10,
        "Incident Alerts",
    )?;
    let page_id = blueprint
        .pages
        .first()
        .map(|p| p.page_id.clone())
        .ok_or("missing planned page")?;

    // Compute scratch doc fingerprint by creating empty page doc? Scratch doc uses default Topology::default(),
    // and apply_topology_patch checks fingerprint against scratch_doc; if omitted/mismatched it heals on pass 2,
    // or we can supply empty base_topology_fingerprint to verify retry/conflict recovery OR match scratch doc.
    let scratch_doc = p2a_schema::ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: p2a_schema::DocumentMeta {
            id: "doc-ext-b".to_string(),
            title: "Incident Alerts".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![p2a_schema::ArchitecturePage {
            id: page_id.clone(),
            name: blueprint.pages[0].page_name.clone(),
            direction: p2a_schema::FlowDirection::Lr,
            profiles: Vec::new(),
            topology: p2a_schema::Topology::default(),
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    };
    let scratch_fp = fingerprint_topology(&scratch_doc)?;

    let page_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": scratch_fp,
        "summary": "Synthesize incident page",
        "source": { "actor": "ai", "request_id": "planner-char-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_1", "kind": "region", "label": "us-east-1", "parent": "aws_cloud" } },
            {
                "op": "add_node",
                "node": {
                    "id": "ddb_state",
                    "kind": "database",
                    "label": "Amazon DynamoDB",
                    "parent": "region_1",
                    "catalog_ref": { "entry_id": "service:databases:amazon-dynamodb" }
                }
            }
        ]
    })
    .to_string();

    let planner_provider = ScriptedProvider::new(vec![page_patch]);
    let planner_cfg = SemanticHealConfig {
        spec_mode: LongSpecMode::SinglePage,
        clock: Some(Arc::new(FixedClock::zero())),
        ..Default::default()
    };
    let budget = compute_effective_long_spec_budget(
        SpecTier::Standard,
        planner_cfg.max_output_tokens,
        false,
        &planner_provider.capabilities(),
        &planner_cfg.egress_policy,
        &planner_cfg.admission_policy,
        None,
    );
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let clock = FixedClock::zero();
    let (synth_doc, warnings) = block_on_ready(synthesize_blueprint_pages(PlannerInput {
        provider: &planner_provider,
        registry: &registry,
        document_id: "doc-ext-b",
        document_title: "Incident Alerts",
        prompt,
        analysis: &analysis,
        blueprint: &blueprint,
        config: &planner_cfg,
        tracker: &mut tracker,
        clock: &clock,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert!(warnings.is_empty());
    assert_eq!(synth_doc.pages.len(), 1);
    assert_eq!(synth_doc.pages[0].topology.nodes.len(), 1);
    assert_eq!(synth_doc.pages[0].topology.nodes[0].id, "ddb_state");
    Ok(())
}
