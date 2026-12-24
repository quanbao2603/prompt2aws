use super::support::*;

pub(super) struct OutcomeStubProvider {
    pub(super) steps: Mutex<VecDeque<Result<String, PortError>>>,
    seen_requests: Mutex<Vec<AiCompletionRequest>>,
    supports_vision: bool,
    cancel_after_call_1: Option<std::sync::Arc<AtomicBool>>,
}

impl OutcomeStubProvider {
    pub(super) fn new(steps: Vec<Result<String, PortError>>, supports_vision: bool) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            seen_requests: Mutex::new(Vec::new()),
            supports_vision,
            cancel_after_call_1: None,
        }
    }

    pub(super) fn captured(&self) -> Vec<AiCompletionRequest> {
        self.seen_requests
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for OutcomeStubProvider {
    fn provider_id(&self) -> &str {
        "u7-outcome-stub"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "u7-outcome-stub".to_string(),
            model_id: "u7-model".to_string(),
            supports_structured_json: true,
            supports_vision: self.supports_vision,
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
            let call_num = {
                let mut guard = self.seen_requests.lock().map_err(|_| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        "mutex poisoned",
                        false,
                    )
                })?;
                guard.push(request.clone());
                guard.len()
            };
            if call_num == 1 {
                if let Some(flag) = &self.cancel_after_call_1 {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            let raw = self
                .steps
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
                        "no scripted step remaining",
                        false,
                    )
                })??;
            let content = if raw.contains("__COPY_FP__") {
                let fp = request
                    .user_prompt
                    .split("\"base_topology_fingerprint\":\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("sha256:missing");
                raw.replace("__COPY_FP__", fp)
            } else {
                raw
            };
            Ok(AiCompletionResponse {
                provider_id: "u7-outcome-stub".to_string(),
                model_id: "u7-model".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(180),
                    total_tokens: Some(300),
                },
            })
        })
    }
}

pub(super) struct AtomicFlagCancel(std::sync::Arc<AtomicBool>);

impl CancellationCheck for AtomicFlagCancel {
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub(super) fn u7_write_only_orchestrator_patch(summary: &str, request_id: &str) -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": summary,
        "source": { "actor": "ai", "request_id": request_id },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "orch_lambda", "kind": "service", "label": "Orchestrator Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "cw_logs", "kind": "service", "label": "CloudWatch Logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "github_repo", "kind": "external_system", "label": "GitHub Repository" } },
            { "op": "add_node", "node": { "id": "bedrock", "kind": "service", "label": "Amazon Bedrock", "parent": "region_east" } },
            { "op": "add_edge", "edge": { "id": "e_orch_logs", "from": "orch_lambda", "to": "cw_logs", "label": "Audit logs", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh", "from": "orch_lambda", "to": "github_repo", "label": "Branch + commit + PR", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_bedrock", "from": "orch_lambda", "to": "bedrock", "label": "Converse API", "direction": "one_way" } }
        ]
    })
    .to_string()
}

pub(super) fn u7_surgical_evidence_read_patch(summary: &str, request_id: &str) -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": summary,
        "source": { "actor": "ai", "request_id": request_id },
        "operations": [
            { "op": "add_edge", "edge": { "id": "e_orch_logs_read", "from": "cw_logs", "to": "orch_lambda", "label": "Read incident logs", "direction": "one_way" } },
            { "op": "update_edge", "id": "e_orch_gh", "changes": { "label": "Read allowlist + Branch/PR", "direction": "bidirectional" } }
        ]
    })
    .to_string()
}

#[test]
fn u7_prompt_v8_byte_budget_and_evidence_read_rules_across_all_branches(
) -> Result<(), Box<dyn Error>> {
    const V5_SYSTEM_PROMPT_BYTES: usize = 4770;
    let empty = empty_doc("page_main");
    let mut non_empty = empty_doc("page_main");
    non_empty.pages[0]
        .topology
        .nodes
        .push(sample_node("fn_a", "Demo Lambda", None, "aws-lambda"));
    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };

    let (empty_req, _) = build_completion_request(PromptBuildInput {
        request_id: "u7-empty",
        model: None,
        user_prompt: "Generate remediation flow",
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
    let (patch_req, _) = build_completion_request(PromptBuildInput {
        request_id: "u7-patch",
        model: None,
        user_prompt: "Add evidence read edge",
        document: &non_empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: vec![ValidationIssue::warning(
            validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ,
            "pages[0].topology.nodes[0]",
            "missing evidence read",
        )],
        heal_round: 2,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: Vec::new(),
        visual_edge_audit: false,
    })?;
    let (audit_req, _) = build_completion_request(PromptBuildInput {
        request_id: "u7-audit",
        model: None,
        user_prompt: "Audit edges",
        document: &non_empty,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: Vec::new(),
        heal_round: 2,
        max_output_tokens: 8192,
        max_context_bytes: 128 * 1024,
        image_attachments: vec![valid_img],
        visual_edge_audit: true,
    })?;

    for (name, req) in [
        ("empty_generate", &empty_req),
        ("semantic_patch", &patch_req),
        ("visual_edge_audit", &audit_req),
    ] {
        assert!(req.system_prompt.contains("p2a-ai-prompt/8"));
        assert!(
            req.system_prompt.len() <= V5_SYSTEM_PROMPT_BYTES,
            "{name} system prompt ({} B) exceeded {V5_SYSTEM_PROMPT_BYTES} B",
            req.system_prompt.len()
        );
        assert!(req.system_prompt.contains("outside `aws_cloud`"));
        assert!(req.system_prompt.contains("aws_account"));
        assert!(req.system_prompt.contains("secret/token"));
        assert!(req.system_prompt.contains("source-read + write/change"));
    }
    for text in [
        empty_req.system_prompt.as_str(),
        patch_req.system_prompt.as_str(),
        SCOPED_PAGE_SYNTHESIS_NOTE,
    ] {
        assert!(text.contains("Orchestrator"));
        assert!(text.contains("telemetry"));
        assert!(text.contains("audit-write"));
        assert!(text.contains("repo-read"));
        assert!(text.contains("write/change"));
    }
    assert!(SCOPED_PAGE_SYNTHESIS_NOTE.contains("NEVER draw edges from IAM directly"));
    assert!(empty_req.system_prompt.contains("NEVER IAM->service edges"));
    assert!(patch_req
        .system_prompt
        .contains("NEVER draw edges from IAM directly"));
    assert!(audit_req
        .system_prompt
        .contains("NEVER draw IAM->target service edges"));
    assert!(patch_req
        .user_prompt
        .contains("SEMANTIC QUALITY REFINEMENT"));
    assert!(!patch_req.user_prompt.contains("complete replacement"));
    Ok(())
}

#[test]
fn u7_quality_self_heal_fixes_missing_evidence_read_on_round_2() -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    let r1 = u7_write_only_orchestrator_patch("Round 1 write-only", "u7-r1");
    let r2 = u7_surgical_evidence_read_patch("Round 2 surgical evidence reads", "u7-r2");
    let stub = OutcomeStubProvider::new(vec![Ok(r1), Ok(r2)], false);

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-fix-r2",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    assert_eq!(outcome.traces.len(), 2);
    assert_eq!(outcome.traces[0].outcome, HealRoundOutcome::Passed);
    assert_eq!(outcome.traces[1].outcome, HealRoundOutcome::Passed);
    assert_eq!(
        outcome
            .validation
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0
    );
    let captured = stub.captured();
    assert_eq!(captured.len(), 2);
    assert!(captured[1]
        .user_prompt
        .contains("SEMANTIC QUALITY REFINEMENT"));
    assert!(captured[1].user_prompt.contains("orch_lambda"));
    assert!(captured[1].user_prompt.contains("e_orch_gh"));
    assert!(!captured[1].system_prompt.contains("Empty page:"));
    assert!(captured[1]
        .user_prompt
        .contains(validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ));
    assert!(!captured[1].user_prompt.contains("SELF-HEALING ROUND 2:"));
    Ok(())
}

#[test]
fn u7_quality_self_heal_round_2_provider_error_falls_back_to_round_1() -> Result<(), Box<dyn Error>>
{
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };
    let r1 = u7_write_only_orchestrator_patch("Round 1 canonical fallback", "u7-prov-r1");
    let r2_err = PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        "transient provider outage",
        true,
    );
    let stub = OutcomeStubProvider::new(vec![Ok(r1), Err(r2_err)], false);

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-r2-provider-err",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 1);
    assert_eq!(stub.captured().len(), 2);
    assert!(outcome.proposed_document.is_some());
    assert_eq!(
        outcome.applied_patch.as_ref().map(|p| p.summary.as_str()),
        Some("Round 1 canonical fallback")
    );
    assert_eq!(
        outcome
            .validation
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        2
    );
    Ok(())
}

#[test]
fn u7_quality_self_heal_round_2_parse_or_validation_error_falls_back_to_round_1(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    // Subcase A: Round 2 unparseable output -> falls back to Round 1 (max 2 calls, never Round 3).
    let r1 = u7_write_only_orchestrator_patch("Round 1 parse fallback", "u7-parse-r1");
    let parse_stub =
        OutcomeStubProvider::new(vec![Ok(r1.clone()), Ok("NOT JSON {{{".to_string())], false);
    let parse_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &parse_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-r2-parse-err",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(parse_out.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(parse_out.rounds_used, 1);
    assert_eq!(parse_stub.captured().len(), 2);
    assert_eq!(parse_out.traces.len(), 2);
    assert_eq!(
        parse_out.traces[1].outcome,
        HealRoundOutcome::WireParseFailed
    );
    assert_eq!(parse_out.cumulative_tokens, 600);
    assert_eq!(
        parse_out.applied_patch.as_ref().map(|p| p.summary.as_str()),
        Some("Round 1 parse fallback")
    );

    // Subcase B: Round 2 validation error -> falls back to Round 1 (max 2 calls, never Round 3).
    let r2_bad_val = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Round 2 typo service",
        "source": { "actor": "ai", "request_id": "u7-val-r2" },
        "operations": [
            { "op": "add_node", "node": { "id": "bad_svc", "kind": "service", "label": "Bad", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-typo-nonexistent", "kind": "service", "slug": "aws-typo-nonexistent" } } }
        ]
    })
    .to_string();
    let val_stub = OutcomeStubProvider::new(vec![Ok(r1), Ok(r2_bad_val)], false);
    let val_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &val_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-r2-val-err",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(val_out.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(val_out.rounds_used, 1);
    assert_eq!(val_stub.captured().len(), 2);
    assert_eq!(val_out.traces.len(), 2);
    assert_eq!(
        val_out.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    Ok(())
}

#[test]
fn u7_quality_self_heal_round_2_without_strict_warning_reduction_falls_back_to_round_1(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    let r1 = u7_write_only_orchestrator_patch("Round 1 kept on tie", "u7-tie-r1");
    let r2_still_warns = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Round 2 unimproved",
        "source": { "actor": "ai", "request_id": "u7-tie-r2" },
        "operations": [
            { "op": "update_edge", "id": "e_orch_bedrock", "changes": { "label": "Invoke Bedrock" } }
        ]
    })
    .to_string();
    let stub = OutcomeStubProvider::new(vec![Ok(r1), Ok(r2_still_warns)], false);

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-no-improve",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 1);
    assert_eq!(stub.captured().len(), 2);
    assert_eq!(outcome.traces.len(), 2);
    assert_eq!(outcome.cumulative_tokens, 600);
    assert_eq!(
        outcome.applied_patch.as_ref().map(|p| p.summary.as_str()),
        Some("Round 1 kept on tie")
    );
    Ok(())
}

#[test]
fn u7_quality_self_heal_round_2_cancelled_always_propagates() -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    // Subcase A: CancellationCheck becomes true after Round 1 before Round 2 call.
    let cancel_flag = std::sync::Arc::new(AtomicBool::new(false));
    let mut stub_a = OutcomeStubProvider::new(
        vec![
            Ok(u7_write_only_orchestrator_patch("Round 1", "u7-c1")),
            Ok(u7_surgical_evidence_read_patch("Round 2", "u7-c2")),
        ],
        false,
    );
    stub_a.cancel_after_call_1 = Some(std::sync::Arc::clone(&cancel_flag));
    let res_a = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_a,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-cancel-flag",
        config: &cfg,
        cancel: &AtomicFlagCancel(cancel_flag),
        progress: &NoopProgressSink,
    }))?;
    assert!(matches!(res_a, Err(AiError::Cancelled)));

    // Subcase B: Provider returns PortError::cancelled() on Round 2 -> never falls back to Round 1.
    let stub_b = OutcomeStubProvider::new(
        vec![
            Ok(u7_write_only_orchestrator_patch("Round 1", "u7-cb1")),
            Err(PortError::cancelled()),
        ],
        false,
    );
    let res_b = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_b,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-cancel-port",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))?;
    assert!(matches!(res_b, Err(AiError::Cancelled)));
    Ok(())
}

#[test]
fn u7_quality_self_heal_skips_when_max_heal_rounds_is_one_or_has_images(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let r1 = u7_write_only_orchestrator_patch("Round 1 write-only", "u7-skip-r1");

    // Case 1: `max_heal_rounds == 1` skips quality refinement.
    let cfg_one = SemanticHealConfig {
        max_heal_rounds: 1,
        ..Default::default()
    };
    let stub_one = OutcomeStubProvider::new(vec![Ok(r1.clone())], false);
    let out_one = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_one,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "u7-skip-1",
        config: &cfg_one,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(out_one.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(out_one.rounds_used, 1);
    assert_eq!(stub_one.captured().len(), 1);

    // Case 2: `has_images == true` skips text quality refinement (even with `max_heal_rounds == 3`).
    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let cfg_img = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        ..Default::default()
    };
    let stub_img = OutcomeStubProvider::new(vec![Ok(r1)], true);
    let out_img = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub_img,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Reconstruct incident orchestrator diagram",
        selection: AiSelection::default(),
        request_id: "u7-skip-img",
        config: &cfg_img,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(out_img.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(out_img.rounds_used, 1);
    assert_eq!(stub_img.captured().len(), 1);
    assert!(out_img
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ));
    Ok(())
}

#[test]
fn text_empty_operations_triggers_retry_then_succeeds_or_fails_validation(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 2,
        ..Default::default()
    };
    let empty_reply = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "No operations",
        "source": { "actor": "ai", "request_id": "empty-r" },
        "operations": []
    })
    .to_string();
    let valid_gen_reply = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Serverless S3 + Lambda",
        "source": { "actor": "ai", "request_id": "gen-r2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "fn_api", "kind": "service", "label": "AWS Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    // 1. Empty starter page: Round 1 returns `operations: []` -> AI_EMPTY_PAGE_SYNTHESIS retry -> Round 2 succeeds.
    let gen_recover_stub = StubProvider::new(vec![empty_reply.clone(), valid_gen_reply], false);
    let gen_recover = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &gen_recover_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create an AWS Lambda function in us-east-1",
        selection: AiSelection::default(),
        request_id: "txt-empty-gen-recover",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(gen_recover.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(gen_recover.rounds_used, 2);
    assert_eq!(
        gen_recover.traces[0].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(gen_recover.traces[1].outcome, HealRoundOutcome::Passed);
    let gen_proposed = gen_recover
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document on Round 2 recovery")?;
    assert!(!gen_proposed.pages[0].topology.nodes.is_empty());
    let gen_reqs = gen_recover_stub.captured();
    assert_eq!(gen_reqs.len(), 2);
    assert!(gen_reqs[0]
        .system_prompt
        .contains("Non-empty operations (NEVER `operations: []`)"));
    assert!(gen_reqs[1].user_prompt.contains("AI_EMPTY_PAGE_SYNTHESIS"));

    // 2. Empty starter page: all rounds return `operations: []` -> ValidationFailed (NEVER ReadyForApproval).
    let gen_fail_stub = StubProvider::new(vec![empty_reply.clone(), empty_reply.clone()], false);
    let gen_fail = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &gen_fail_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create an AWS Lambda function in us-east-1",
        selection: AiSelection::default(),
        request_id: "txt-empty-gen-fail",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(gen_fail.status, SemanticHealStatus::ValidationFailed);
    assert_eq!(gen_fail.rounds_used, 2);
    assert!(gen_fail.proposed_document.is_none());
    assert!(gen_fail.applied_patch.is_none());
    assert!(gen_fail
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_EMPTY_PAGE_SYNTHESIS"));

    // 3. Non-empty page Patch: Round 1 returns `operations: []` -> AI_EMPTY_TOPOLOGY_PATCH retry -> Round 2 succeeds.
    let mut non_empty = empty_doc("page_main");
    non_empty.pages[0].topology.containers.push(Container {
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
    });
    non_empty.pages[0].topology.containers.push(Container {
        id: "region_east".to_string(),
        kind: ContainerKind::Region,
        label: "US East".to_string(),
        subtitle: Some("us-east-1".to_string()),
        parent: Some("aws_cloud".to_string()),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    });
    non_empty.pages[0].topology.nodes.push(sample_node(
        "fn_existing",
        "Existing Lambda",
        Some("region_east"),
        "aws-lambda",
    ));
    let valid_patch_reply = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Add S3 audit bucket",
        "source": { "actor": "ai", "request_id": "patch-r2" },
        "operations": [
            {
                "op": "add_node",
                "node": {
                    "id": "s3_audit",
                    "kind": "service",
                    "label": "Audit Bucket",
                    "parent": "region_east",
                    "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:storage:amazon-simple-storage-service", "kind": "service", "slug": "amazon-simple-storage-service" }
                }
            }
        ]
    })
    .to_string();

    let patch_recover_stub = StubProvider::new(vec![empty_reply.clone(), valid_patch_reply], false);
    let patch_recover = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &patch_recover_stub,
        registry: &registry,
        base_doc: &non_empty,
        page_id: "page_main",
        user_prompt: "Add an S3 audit bucket in region_east",
        selection: AiSelection::default(),
        request_id: "txt-empty-patch-recover",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(patch_recover.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(patch_recover.rounds_used, 2);
    assert_eq!(
        patch_recover.traces[0].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(patch_recover.traces[1].outcome, HealRoundOutcome::Passed);
    assert!(patch_recover_stub.captured()[1]
        .user_prompt
        .contains("AI_EMPTY_TOPOLOGY_PATCH"));
    let patched_doc = patch_recover
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document on Round 2 patch recovery")?;
    assert_eq!(patched_doc.pages[0].topology.nodes.len(), 2);

    // 4. Non-empty page Patch: all rounds return `operations: []` -> ValidationFailed (AI_EMPTY_TOPOLOGY_PATCH).
    let patch_fail_stub = StubProvider::new(vec![empty_reply.clone(), empty_reply.clone()], false);
    let patch_fail = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &patch_fail_stub,
        registry: &registry,
        base_doc: &non_empty,
        page_id: "page_main",
        user_prompt: "Add an S3 audit bucket in region_east",
        selection: AiSelection::default(),
        request_id: "txt-empty-patch-fail",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(patch_fail.status, SemanticHealStatus::ValidationFailed);
    assert_eq!(patch_fail.rounds_used, 2);
    assert!(patch_fail.proposed_document.is_none());
    assert!(patch_fail.applied_patch.is_none());
    assert!(patch_fail
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_EMPTY_TOPOLOGY_PATCH"));

    // 5. Quality refinement Round 2 returning `operations: []` falls back cleanly to validated Round 1.
    let r1_warn = u7_write_only_orchestrator_patch("Round 1 kept on empty r2", "q-r1");
    let q_stub = StubProvider::new(vec![r1_warn, empty_reply], false);
    let q_out = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &q_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create incident orchestrator in us-east-1",
        selection: AiSelection::default(),
        request_id: "txt-q-empty-fallback",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(q_out.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(q_out.rounds_used, 1);
    assert_eq!(q_out.traces.len(), 2);
    assert_eq!(q_out.traces[0].outcome, HealRoundOutcome::Passed);
    assert_eq!(q_out.traces[1].outcome, HealRoundOutcome::ValidationFailed);
    assert_eq!(
        q_out.applied_patch.as_ref().map(|p| p.summary.as_str()),
        Some("Round 1 kept on empty r2")
    );
    Ok(())
}
