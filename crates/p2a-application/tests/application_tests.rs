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

    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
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
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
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
        AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
        ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled, PortError,
        TokenUsage,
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
                supports_vision: false,
                supports_tool_calls: false,
                max_context_bytes: 65536,
                max_output_tokens: 2048,
                network_state: NetworkState::LocalOnly,
                data_residency: "in-memory".to_string(),
            }
        }
        fn complete_structured<'a>(
            &'a self,
            request: AiCompletionRequest,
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

    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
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
        },
        &NeverCancelled,
    ))??;
    assert_eq!(preview.status, SemanticHealStatus::ReadyForApproval);
    assert!(preview.requires_approval);
    assert!(preview.layout_preview.is_some());

    let verifier =
        p2a_security_core::ApprovalTokenGuard::new_random().map_err(std::io::Error::other)?;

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
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let doc = parse_yaml(raw)?;
    let before_fp = p2a_schema::fingerprint_full(&doc)?;
    let report = p2a_application::estimate_architecture_cost_offline(&doc, Some("us-east-1"))?;
    assert!(report.total_monthly_usd_est > 0.0);
    assert!(report.price_source.starts_with("offline_snapshot:"));
    assert!(!report.line_items.is_empty());
    assert_eq!(p2a_schema::fingerprint_full(&doc)?, before_fp);
    Ok(())
}
