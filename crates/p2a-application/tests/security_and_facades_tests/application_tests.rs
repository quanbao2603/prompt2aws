use p2a_application::{
    ApplicationError, DrawioImportOptions, ExportArchitectureRequest, ExportArchitectureService,
    ExportFormat, ImportArchitectureService, LayoutService, NoIconAssets,
    RenderArchitectureRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_schema::parse_yaml;
use p2a_validator::ValidatorOptions;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn render_architecture_blocks_layout_when_aws_validation_fails() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let service = LayoutService::new(&registry);

    let doc = parse_yaml(
        r#"
schema_version: 1
meta:
  id: "invalid_aws_hierarchy"
  title: "Invalid Hierarchy"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "sub1", kind: "private_subnet", label: "Private Subnet" }
      nodes: []
      edges: []
"#,
    )?;

    let Err(err) = service.render_architecture(&doc, &RenderArchitectureRequest::default()) else {
        return Err("expected blocking AWS validation error before layout".into());
    };
    assert_eq!(err.error_code(), "APP_VALIDATION_BLOCKED");
    assert!(!err.is_retryable());
    match err {
        ApplicationError::ValidationBlocked { report } => {
            assert!(report.has_errors());
        }
        other => return Err(format!("unexpected error variant: {other}").into()),
    }
    Ok(())
}

#[test]
fn render_architecture_runs_validator_then_layout_on_golden_fixture() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let service = LayoutService::new(&registry);

    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let before = doc.clone();

    let res = service.render_architecture(&doc, &RenderArchitectureRequest::default())?;
    assert_eq!(
        doc, before,
        "render_architecture must never mutate document"
    );
    assert!(!res.validation.has_errors());
    assert_eq!(res.layouts.len(), 1);
    let layout = &res.layouts[0];
    assert_eq!(layout.page_id, "page_main");
    assert_eq!(layout.containers.len(), 9);
    assert_eq!(layout.nodes.len(), 27);
    assert_eq!(layout.edges.len(), 27);
    Ok(())
}

#[test]
fn export_architecture_blocks_on_validation_error_and_succeeds_across_formats() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let exporter = ExportArchitectureService::new(&registry);

    // Invalid hierarchy blocks export cleanly.
    let invalid_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "bad_export", title: "Bad" }
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers: [{ id: "sub", kind: "private_subnet", label: "Subnet" }]
"#,
    )?;
    let Err(err) = exporter.export(
        &invalid_doc,
        &ExportArchitectureRequest::default(),
        &NoIconAssets,
    ) else {
        return Err("expected export to be blocked by validator".into());
    };
    assert_eq!(err.error_code(), "APP_VALIDATION_BLOCKED");

    // Valid Golden #1 exports to SVG, Draw.io, and Mermaid (+ PNG when enabled).
    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;

    for fmt in [
        ExportFormat::Svg,
        ExportFormat::Drawio,
        ExportFormat::Mermaid,
    ] {
        let res = exporter.export(
            &doc,
            &ExportArchitectureRequest {
                format: fmt,
                ..ExportArchitectureRequest::default()
            },
            &NoIconAssets,
        )?;
        assert!(!res.output.bytes.is_empty());
        assert_eq!(res.output.format, fmt.as_str());
    }

    // Round-trip via ImportArchitectureService returns validated preview requiring approval.
    let drawio = exporter.export(
        &doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Drawio,
            ..ExportArchitectureRequest::default()
        },
        &NoIconAssets,
    )?;
    let importer = ImportArchitectureService::new(&registry);
    let imported = importer.import_drawio(
        &drawio.output.bytes,
        &DrawioImportOptions::default(),
        ValidatorOptions::default(),
    )?;
    assert!(imported.import.requires_approval);
    assert!(!imported.validation.has_errors());
    assert_eq!(imported.import.summary.nodes_mapped, 27);
    assert_eq!(imported.import.summary.edges_mapped, 27);
    Ok(())
}

#[test]
fn ai_architecture_service_enforces_preview_edit_gate_and_approval_token() -> TestResult {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};

    use p2a_ai::{SemanticHealConfig, SemanticHealStatus};
    use p2a_application::{
        AiArchitectureService, CommitProposalRequest, DefaultApprovalPolicy,
        GenerateTopologyRequest, PatchTopologyRequest,
    };
    use p2a_layout::LayoutOptions;
    use p2a_ports::{
        AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
        AiProviderPort, ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled,
        PortError, TokenUsage,
    };
    use p2a_schema::{fingerprint_topology, AiSelection};

    fn poll_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => Ok(out),
            Poll::Pending => Err("inline mock future must complete immediately".into()),
        }
    }

    struct InlineProvider {
        response: String,
    }
    impl AiProviderPort for InlineProvider {
        fn provider_id(&self) -> &str {
            "inline-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "inline-mock".to_string(),
                model_id: "mock-v1".to_string(),
                supports_structured_json: true,
                supports_streaming: false,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 65536,
                max_output_tokens: 2048,
                network_state: NetworkState::LocalOnly,
                data_residency: "in-memory".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            let content = self.response.clone();
            Box::pin(async move {
                Ok(AiCompletionResponse {
                    provider_id: "inline-mock".to_string(),
                    model_id: "mock-v1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);

    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let base_fp = fingerprint_topology(&doc)?;

    let valid_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Add SQS queue",
        "source": { "actor": "ai", "provider": "inline-mock", "request_id": "req-app-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "sqs_ingest",
                "kind": "service",
                "label": "Ingest Queue",
                "parent": "aws_cloud",
                "catalog_ref": {
                    "catalog_id": "aws-official",
                    "entry_id": "service:app-integration:amazon-simple-queue-service",
                    "kind": "service",
                    "category": "app-integration",
                    "slug": "amazon-simple-queue-service"
                }
            }
        }]
    })
    .to_string();

    let provider = InlineProvider {
        response: valid_patch,
    };

    // 1. Preview returns ReadyForApproval + layout_preview and requires explicit approval.
    let preview = poll_ready(svc.patch_topology(
        &provider,
        &doc,
        &PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Add SQS queue".to_string(),
            selection: AiSelection::default(),
            request_id: "req-app-1".to_string(),
            actor: ApprovalActor::CliUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: SemanticHealConfig::default(),
            layout_options: LayoutOptions::default(),
            history_context: Vec::new(),
        },
        &NeverCancelled,
    ))??;
    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    assert!(preview.requires_approval);
    assert!(preview.layout_preview.is_some());

    let verifier = p2a_security_core::ApprovalTokenGuard::from_key_bytes([0x33u8; 32]);

    // 2. Commit without ApprovalToken MUST fail.
    let no_tok = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp.clone(),
            actor: ApprovalActor::CliUser,
            approval_token: None,
            now_epoch_secs: 1_700_000_100,
        },
        &verifier,
    );
    assert!(no_tok.is_err());

    // 3. Edit Gate conflict when live document moved to a newer revision.
    let mut mutated_doc = doc.clone();
    mutated_doc.document_revision += 1;
    let tok = AiArchitectureService::issue_signed_approval_token(
        &preview,
        ApprovalActor::CliUser,
        &verifier,
    )?;
    let stale_commit = svc.commit_proposal(
        &mutated_doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp.clone(),
            actor: ApprovalActor::CliUser,
            approval_token: Some(tok.clone()),
            now_epoch_secs: 1_700_000_100,
        },
        &verifier,
    );
    assert_eq!(
        stale_commit.err().map(|e| e.error_code()),
        Some("APP_EDIT_GATE_CONFLICT")
    );

    // 4. Valid signed bound token + matching base revision/fingerprint commits and bumps revision.
    let committed = svc.commit_proposal(
        &doc,
        &preview,
        &CommitProposalRequest {
            expected_document_revision: doc.document_revision,
            expected_topology_fingerprint: base_fp,
            actor: ApprovalActor::CliUser,
            approval_token: Some(tok),
            now_epoch_secs: 1_700_000_100,
        },
        &verifier,
    )?;
    assert_eq!(
        committed.document.document_revision,
        doc.document_revision + 1
    );
    assert_eq!(committed.audit_event.actor, "cli-user");

    // 5. Failed generate_topology preview can never obtain a token or commit.
    let broken_provider = InlineProvider {
        response: r#"{"x": 100}"#.to_string(),
    };
    let failed_preview = poll_ready(svc.generate_topology(
        &broken_provider,
        &GenerateTopologyRequest {
            document_id: "gen-fail".to_string(),
            document_title: "Gen Fail".to_string(),
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            user_prompt: "Create serverless API".to_string(),
            request_id: "req-fail-1".to_string(),
            actor: ApprovalActor::CliUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: SemanticHealConfig {
                max_heal_rounds: 1,
                ..Default::default()
            },
            layout_options: LayoutOptions::default(),
            ..Default::default()
        },
        &NeverCancelled,
    ))??;
    assert_eq!(failed_preview.status, SemanticHealStatus::ValidationFailed);
    assert!(
        AiArchitectureService::issue_approval_token(&failed_preview, ApprovalActor::CliUser)
            .is_err()
    );
    Ok(())
}

#[test]
fn offline_pricing_estimates_golden_aws_without_mutating_document() -> TestResult {
    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let before_fp = p2a_schema::fingerprint_full(&doc)?;
    let report = p2a_application::estimate_architecture_cost_offline(&doc, Some("us-east-1"))?;
    assert!(report.total_monthly_usd_est > 0.0);
    assert!(report.price_source.starts_with("offline_snapshot:"));
    assert!(!report.line_items.is_empty());
    assert_eq!(p2a_schema::fingerprint_full(&doc)?, before_fp);
    Ok(())
}

#[test]
fn patch_topology_formats_six_recent_redacted_bounded_history_turns() -> TestResult {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    use p2a_ai::{SemanticHealConfig, SemanticHealStatus};
    use p2a_application::{
        AiArchitectureService, ChatHistoryTurn, DefaultApprovalPolicy, PatchTopologyRequest,
    };
    use p2a_layout::LayoutOptions;
    use p2a_ports::{
        AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
        AiProviderPort, ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled,
        PortError, TokenUsage,
    };
    use p2a_schema::{fingerprint_topology, AiSelection};

    fn poll_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => Ok(out),
            Poll::Pending => Err("inline mock future must complete immediately".into()),
        }
    }

    struct CapturingProvider {
        response: String,
        captured_prompts: Mutex<Vec<String>>,
    }
    impl AiProviderPort for CapturingProvider {
        fn provider_id(&self) -> &str {
            "capturing-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "capturing-mock".to_string(),
                model_id: "mock-v1".to_string(),
                supports_structured_json: true,
                supports_streaming: false,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 65536,
                max_output_tokens: 2048,
                network_state: NetworkState::LocalOnly,
                data_residency: "in-memory".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            if let Ok(mut guard) = self.captured_prompts.lock() {
                guard.push(request.user_prompt.clone());
            }
            let content = self.response.clone();
            Box::pin(async move {
                Ok(AiCompletionResponse {
                    provider_id: "capturing-mock".to_string(),
                    model_id: "mock-v1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let base_fp = fingerprint_topology(&doc)?;

    let valid_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Add SQS queue",
        "source": { "actor": "ai", "provider": "capturing-mock", "request_id": "req-hist-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "sqs_hist",
                "kind": "service",
                "label": "History Queue",
                "parent": "aws_cloud",
                "catalog_ref": {
                    "catalog_id": "aws-official",
                    "entry_id": "service:app-integration:amazon-simple-queue-service",
                    "kind": "service",
                    "category": "app-integration",
                    "slug": "amazon-simple-queue-service"
                }
            }
        }]
    })
    .to_string();

    let provider = CapturingProvider {
        response: valid_patch,
        captured_prompts: Mutex::new(Vec::new()),
    };

    let long_tail = "X".repeat(600);
    let history = vec![
        ChatHistoryTurn {
            role: "user".to_string(),
            content: "TURN_0_OLDEST_DROP".to_string(),
        },
        ChatHistoryTurn {
            role: "assistant".to_string(),
            content: "TURN_1_DROP".to_string(),
        },
        ChatHistoryTurn {
            role: "user".to_string(),
            content: "TURN_2_KEEP with AKIAIOSFODNN7EXAMPLE".to_string(),
        },
        ChatHistoryTurn {
            role: "assistant".to_string(),
            content: "TURN_3_KEEP sk-proj-1234567890abcdef123456".to_string(),
        },
        ChatHistoryTurn {
            role: "user".to_string(),
            content: format!("TURN_4_LONG_{long_tail}"),
        },
        ChatHistoryTurn {
            role: "assistant".to_string(),
            content: "TURN_5_KEEP".to_string(),
        },
        ChatHistoryTurn {
            role: "user".to_string(),
            content: "TURN_6_KEEP".to_string(),
        },
        ChatHistoryTurn {
            role: "assistant".to_string(),
            content: "TURN_7_LATEST".to_string(),
        },
    ];

    let preview = poll_ready(svc.patch_topology(
        &provider,
        &doc,
        &PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Add SQS queue".to_string(),
            selection: AiSelection::default(),
            request_id: "req-hist-1".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: SemanticHealConfig::default(),
            layout_options: LayoutOptions::default(),
            history_context: history,
        },
        &NeverCancelled,
    ))??;
    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);

    let prompts = provider
        .captured_prompts
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    assert_eq!(prompts.len(), 1);
    let sent = &prompts[0];
    assert!(sent.contains("RECENT CONVERSATION CONTEXT:"));
    assert!(!sent.contains("TURN_0_OLDEST_DROP"));
    assert!(!sent.contains("TURN_1_DROP"));
    assert!(sent.contains("TURN_2_KEEP"));
    assert!(sent.contains("TURN_7_LATEST"));
    assert!(!sent.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!sent.contains("sk-proj-1234567890"));
    assert!(sent.contains("[REDACTED]"));
    let turn4_line = sent
        .lines()
        .find(|l| l.contains("TURN_4_LONG_"))
        .ok_or("missing turn 4 line")?;
    // `- user: ` is 8 chars; content is strictly < 400 chars
    let content_part = turn4_line
        .strip_prefix("- user: ")
        .ok_or("missing role prefix")?;
    assert!(content_part.chars().count() < 400);
    Ok(())
}

#[test]
fn ai_architecture_service_rejects_empty_text_operations_without_blank_preview() -> TestResult {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    use p2a_ai::{
        AiProgressEvent, AiProgressStage, FnProgressSink, SemanticHealConfig, SemanticHealStatus,
    };
    use p2a_application::{
        AiArchitectureService, DefaultApprovalPolicy, GenerateTopologyRequest, PatchTopologyRequest,
    };
    use p2a_layout::LayoutOptions;
    use p2a_ports::{
        AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
        AiProviderPort, ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled,
        PortError, TokenUsage,
    };
    use p2a_schema::AiSelection;

    fn poll_ready<F: Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => Ok(out),
            Poll::Pending => Err("inline mock future must complete immediately".into()),
        }
    }

    struct AlwaysEmptyOpsProvider;
    impl AiProviderPort for AlwaysEmptyOpsProvider {
        fn provider_id(&self) -> &str {
            "empty-ops-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "empty-ops-mock".to_string(),
                model_id: "mock-v1".to_string(),
                supports_structured_json: true,
                supports_streaming: false,
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 65536,
                max_output_tokens: 4096,
                network_state: NetworkState::LocalOnly,
                data_residency: "in-memory".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            let fp = request
                .user_prompt
                .split("\"base_topology_fingerprint\":\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("sha256:missing")
                .to_string();
            let content = serde_json::json!({
                "patch_kind": "topology",
                "patch_version": 1,
                "target_page_id": "page_main",
                "base_topology_fingerprint": fp,
                "summary": "Empty ops response",
                "source": { "actor": "ai", "request_id": request.request_id },
                "operations": []
            })
            .to_string();
            Box::pin(async move {
                Ok(AiCompletionResponse {
                    provider_id: "empty-ops-mock".to_string(),
                    model_id: "mock-v1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let cfg = SemanticHealConfig {
        max_heal_rounds: 2,
        ..Default::default()
    };

    // 1. generate_topology with all-empty text output -> ValidationFailed + layout_preview: None.
    let gen_events: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
    let gen_sink = FnProgressSink(|ev| {
        if let Ok(mut g) = gen_events.lock() {
            g.push(ev);
        }
    });
    let gen_preview = poll_ready(svc.generate_topology_with_progress(
        &AlwaysEmptyOpsProvider,
        &GenerateTopologyRequest {
            document_id: "gen-empty-text".to_string(),
            document_title: "Gen Empty Text".to_string(),
            page_id: "page_main".to_string(),
            page_name: "Main".to_string(),
            user_prompt: "Design serverless API with Lambda and DynamoDB".to_string(),
            request_id: "req-gen-empty-text".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: cfg.clone(),
            layout_options: LayoutOptions::default(),
            ..Default::default()
        },
        &NeverCancelled,
        &gen_sink,
    ))??;
    assert_eq!(gen_preview.status, SemanticHealStatus::ValidationFailed);
    assert!(gen_preview.layout_preview.is_none());
    assert!(gen_preview.proposed_document.is_none());
    assert!(gen_preview.patch.is_none());
    assert!(gen_preview
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_EMPTY_PAGE_SYNTHESIS"));
    let gen_emitted = gen_events.lock().map_err(|_| "lock poisoned")?;
    assert!(!gen_emitted.iter().any(
        |ev| ev.stage == AiProgressStage::Ready || ev.message.contains("Visual preview ready")
    ));

    // 2. patch_topology_with_progress on non-empty doc with all-empty output -> ValidationFailed + layout_preview: None.
    let raw = include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let non_empty_doc = parse_yaml(raw)?;
    let patch_events: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
    let patch_sink = FnProgressSink(|ev| {
        if let Ok(mut g) = patch_events.lock() {
            g.push(ev);
        }
    });
    let patch_preview = poll_ready(svc.patch_topology_with_progress(
        &AlwaysEmptyOpsProvider,
        &non_empty_doc,
        &PatchTopologyRequest {
            page_id: "page_main".to_string(),
            user_prompt: "Add SQS dead-letter queue".to_string(),
            selection: AiSelection::default(),
            request_id: "req-patch-empty-text".to_string(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 1_700_000_000,
            ttl_secs: 600,
            heal_config: cfg,
            layout_options: LayoutOptions::default(),
            history_context: Vec::new(),
        },
        &NeverCancelled,
        &patch_sink,
    ))??;
    assert_eq!(patch_preview.status, SemanticHealStatus::ValidationFailed);
    assert!(patch_preview.layout_preview.is_none());
    assert!(patch_preview.proposed_document.is_none());
    assert!(patch_preview.patch.is_none());
    assert!(patch_preview
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_EMPTY_TOPOLOGY_PATCH"));
    let patch_emitted = patch_events.lock().map_err(|_| "lock poisoned")?;
    assert!(!patch_emitted.iter().any(
        |ev| ev.stage == AiProgressStage::Ready || ev.message.contains("Visual preview ready")
    ));
    Ok(())
}
