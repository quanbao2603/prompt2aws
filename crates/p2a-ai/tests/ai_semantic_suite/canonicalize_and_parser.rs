use super::support::*;

#[test]
fn wave_b3_4b_seeds_96_non_aws_canonicalize_and_prompt_v4_work() {
    use p2a_ai::{
        canonicalize_patch_catalog_refs, select_catalog_hints_for_request, SYSTEM_PROMPT_VERSION,
    };
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, NodeKind, Topology};
    use p2a_schema::patch::TopologyOperation;
    use p2a_schema::{ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "b3_4b_seeds_doc".to_string(),
            title: "B3-4B Seeds".to_string(),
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
    };

    // 1. Hint cap raised to 96 includes extended benchmark services while preserving first 45 seeds.
    let hints_96 = select_catalog_hints_for_request(
        &registry,
        "Reconstruct",
        &empty_doc,
        "page_main",
        &AiSelection::default(),
        96,
        true,
    );
    assert!(
        hints_96.len() > 64,
        "expected > 64 vision hints at cap 96, got {}",
        hints_96.len()
    );
    for expected_slug in [
        "aws-organizations",
        "aws-backup",
        "amazon-guardduty",
        "aws-certificate-manager",
        "amazon-quick",
        "amazon-sagemaker",
        "aws-iot-core",
        "amazon-timestream",
        "amazon-gamelift",
        "aws-codepipeline",
        "aws-cloudtrail",
    ] {
        assert!(
            hints_96.iter().any(|h| h.slug == expected_slug),
            "missing expected extended vision seed slug '{expected_slug}'"
        );
    }

    // 2. Non-AWS external tools normalize to ExternalSystem (unless Actor) with catalog_ref = None,
    //    while AWS SES / AWS Chatbot resolve normally.
    let raw_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:test",
        "summary": "Non-AWS external tools + AWS SES",
        "source": { "actor": "ai", "request_id": "req-ext" },
        "operations": [
            { "op": "add_node", "node": { "id": "gh_actions", "kind": "service", "label": "GitHub Actions", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "", "kind": "service", "slug": "external" } } },
            { "op": "add_node", "node": { "id": "packer_tool", "kind": "service", "label": "Packer" } },
            { "op": "add_node", "node": { "id": "email_ext", "kind": "service", "label": "Email" } },
            { "op": "add_node", "node": { "id": "dev_actor", "kind": "actor", "label": "Developer Workstation" } },
            { "op": "add_node", "node": { "id": "aws_ses", "kind": "service", "label": "Amazon Simple Email Service" } },
            { "op": "update_node", "id": "existing_tool", "changes": { "label": "Chats", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "external:chats", "kind": "service", "slug": "chats" } } }
        ]
    })
    .to_string();

    let mut patch = extract_and_parse_wire_patch(&raw_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    canonicalize_patch_catalog_refs(&mut patch, &registry);

    match &patch.operations[0] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::ExternalSystem);
            assert!(node.catalog_ref.is_none());
        }
        _ => unreachable!(),
    }
    match &patch.operations[1] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::ExternalSystem);
            assert!(node.catalog_ref.is_none());
        }
        _ => unreachable!(),
    }
    match &patch.operations[2] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::ExternalSystem);
            assert!(node.catalog_ref.is_none());
        }
        _ => unreachable!(),
    }
    match &patch.operations[3] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::Actor);
            assert!(node.catalog_ref.is_none());
        }
        _ => unreachable!(),
    }
    match &patch.operations[4] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(
                node.catalog_ref.as_ref().map(|c| c.slug.as_str()),
                Some("amazon-simple-email-service")
            );
        }
        _ => unreachable!(),
    }
    match &patch.operations[5] {
        TopologyOperation::UpdateNode { changes, .. } => {
            assert_eq!(changes.kind, Some(NodeKind::ExternalSystem));
            assert_eq!(changes.catalog_ref, Some(None));
        }
        _ => unreachable!(),
    }

    // 3. SYSTEM_PROMPT_VERSION bumped to p2a-ai-prompt/8 and vision rules + conciseness preserved.
    assert_eq!(SYSTEM_PROMPT_VERSION, "p2a-ai-prompt/8");
    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let (vis_req, _) = p2a_ai::build_completion_request(p2a_ai::PromptBuildInput {
        request_id: "prompt-v4",
        model: None,
        user_prompt: "Reconstruct",
        document: &empty_doc,
        page_id: "page_main",
        selection: AiSelection::default(),
        catalog_hints: Vec::new(),
        validation_errors: Vec::new(),
        heal_round: 1,
        max_output_tokens: 16384,
        max_context_bytes: 128 * 1024,
        image_attachments: vec![valid_img],
        visual_edge_audit: false,
    })
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert!(vis_req.system_prompt.contains(SYSTEM_PROMPT_VERSION));
    assert!(vis_req.system_prompt.contains("aws_account"));
    assert!(vis_req.system_prompt.contains("external_system"));
    assert!(vis_req.system_prompt.contains("auto_scaling_group"));
    assert!(vis_req
        .system_prompt
        .contains("NEVER return `\"operations\": []` in Pass 1"));
    assert!(vis_req
        .system_prompt
        .contains("INSPECT BOTH ENDS OF EVERY LINE"));
    assert!(vis_req
        .system_prompt
        .contains("Direct border-crossing arrows"));
}

#[test]
fn wave_b3_4b_parser_prose_extraction_and_empty_patch_trap_work() {
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

    // 1. Parser extracts JSON cleanly despite prose before/after ```json``` fence or bare `{ ... }`.
    let base_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Uses } brace inside string",
        "source": { "actor": "ai", "request_id": "r-prose" },
        "operations": []
    })
    .to_string();

    let fenced_with_prose =
        format!("Sure! Here is the topology patch:\n```json\n{base_json}\n```\nHope this helps!");
    let parsed_fenced = extract_and_parse_wire_patch(&fenced_with_prose);
    assert!(
        parsed_fenced.is_ok(),
        "fenced prose parse failed: {:?}",
        parsed_fenced.err()
    );

    let bare_with_prose = format!("Analysis complete. Output:\n{base_json}\nEnd of response.");
    let parsed_bare = extract_and_parse_wire_patch(&bare_with_prose);
    assert!(
        parsed_bare.is_ok(),
        "bare prose parse failed: {:?}",
        parsed_bare.err()
    );

    // Still rejects <mxCell> / <mxfile> / <mxGraphModel> even alongside a JSON object, and forbidden keys.
    let smuggled_xml = format!("Here is <mxCell id=\"0\"/> and {base_json}");
    assert!(extract_and_parse_wire_patch(&smuggled_xml).is_err());
    let smuggled_coords = "Intro text {\"patch_kind\":\"topology\",\"patch_version\":1,\"target_page_id\":\"page_main\",\"base_topology_fingerprint\":\"sha256:a\",\"summary\":\"s\",\"source\":{\"actor\":\"ai\",\"request_id\":\"r\"},\"operations\":[{\"op\":\"add_node\",\"node\":{\"id\":\"n1\",\"kind\":\"service\",\"label\":\"S3\",\"x\":10}}]}";
    assert!(extract_and_parse_wire_patch(smuggled_coords).is_err());

    // 2. Empty-Patch Trap + VISION_MIN_OUTPUT_TOKENS (16384 capped by provider capabilities).
    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "empty_trap_doc".to_string(),
            title: "Empty Trap".to_string(),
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
    };
    let base_fp = fingerprint_topology(&empty_doc).ok().unwrap_or_default();
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_ops_reply = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Empty ops",
        "source": { "actor": "ai", "request_id": "trap-1" },
        "operations": []
    })
    .to_string();

    let real_ops_reply = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Recovered full topology",
        "source": { "actor": "ai", "request_id": "trap-2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "s3_web", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e1", "from": "users", "to": "s3_web", "direction": "one_way" } }
        ]
    })
    .to_string();

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let vis_cfg = SemanticHealConfig {
        max_heal_rounds: 2,
        max_output_tokens: 4096,
        image_attachments: vec![valid_img.clone()],
        ..Default::default()
    };

    // Round 1 returns empty -> triggers AI_VISION_EMPTY_EXTRACTION retry -> Round 2 succeeds!
    let provider_recover = ScriptedProvider::new(vec![empty_ops_reply.clone(), real_ops_reply]);
    let outcome_recover = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_recover,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "trap-recover",
        config: &vis_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(outcome_recover.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_recover.rounds_used, 2);
    assert_eq!(
        outcome_recover.traces[0].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert!(provider_recover.prompts()[1].contains("AI_VISION_EMPTY_EXTRACTION"));
    assert_eq!(provider_recover.max_tokens(), vec![16_384, 16_384]);

    // If all rounds return empty with images -> ValidationFailed (never ReadyForApproval!).
    let provider_always_empty =
        ScriptedProvider::new(vec![empty_ops_reply.clone(), empty_ops_reply.clone()]);
    let outcome_empty_fail = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_always_empty,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "trap-fail",
        config: &vis_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(
        outcome_empty_fail.status,
        SemanticHealStatus::ValidationFailed
    );
    assert!(outcome_empty_fail.proposed_document.is_none());
    assert!(outcome_empty_fail
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_VISION_EMPTY_EXTRACTION"));

    // Non-image empty ops on empty page triggers AI_EMPTY_PAGE_SYNTHESIS retry and fails ValidationFailed.
    let non_vis_cfg = SemanticHealConfig {
        max_heal_rounds: 2,
        image_attachments: Vec::new(),
        ..Default::default()
    };
    let provider_non_img = ScriptedProvider::new(vec![empty_ops_reply.clone(), empty_ops_reply]);
    let outcome_non_img = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_non_img,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Create a serverless S3 bucket",
        selection: AiSelection::default(),
        request_id: "non-vis-empty",
        config: &non_vis_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(outcome_non_img.status, SemanticHealStatus::ValidationFailed);
    assert_eq!(outcome_non_img.rounds_used, 2);
    assert!(outcome_non_img.proposed_document.is_none());
    assert!(outcome_non_img.applied_patch.is_none());
    assert!(outcome_non_img
        .validation
        .issues
        .iter()
        .any(|i| i.code == "AI_EMPTY_PAGE_SYNTHESIS"));

    // Provider max_output_tokens cap (e.g. 8192) clamps VISION_MIN_OUTPUT_TOKENS (16384 -> 8192).
    struct CappedVisionProvider(Mutex<Vec<u32>>);
    impl AiProviderPort for CappedVisionProvider {
        fn provider_id(&self) -> &str {
            "capped-8k"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "capped-8k".to_string(),
                model_id: "cap-1".to_string(),
                supports_structured_json: true,
                supports_vision: true,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 128 * 1024,
                max_output_tokens: 8192,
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
                if let Ok(mut g) = self.0.lock() {
                    g.push(request.max_output_tokens);
                }
                Err(PortError::not_supported("inspect max_output_tokens only"))
            })
        }
    }
    let capped_provider = CappedVisionProvider(Mutex::new(Vec::new()));
    let _ = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &capped_provider,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct",
        selection: AiSelection::default(),
        request_id: "cap-check",
        config: &vis_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }));
    let seen = capped_provider
        .0
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    assert_eq!(seen, vec![8192]);
}

#[test]
fn wave_b3_4b_isolated_exemptions_vision_sanity_and_pass2_non_regression_work() {
    use p2a_ai::{
        canonicalize_patch_catalog_refs, find_isolated_vision_nodes,
        find_suspicious_aws_edge_anomalies, AI_VISION_EDGE_SANITY_CODE,
    };
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{
        apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, CURRENT_SCHEMA_VERSION,
        CURRENT_SPEC_REVISION,
    };

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "b3_4b_sanity_doc".to_string(),
            title: "B3-4B Sanity".to_string(),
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
    };
    let base_fp = fingerprint_topology(&empty_doc).ok().unwrap_or_default();

    // 1. Isolated node exemptions vs strict compute/data/storage/registry/API nodes + sanity checks.
    let patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Test exemptions and sanity rules",
        "source": { "actor": "ai", "request_id": "vis-sanity-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "vpc_main", "kind": "vpc", "label": "Main VPC", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "sec_bar", "kind": "component_group", "label": "Security & Governance", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "legend_box", "kind": "component_group", "label": "Legend", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "vpc_icon", "kind": "service", "label": "Amazon VPC", "parent": "vpc_main" } },
            { "op": "add_node", "node": { "id": "iam_sec", "kind": "service", "label": "AWS IAM", "parent": "sec_bar" } },
            { "op": "add_node", "node": { "id": "cw_mon", "kind": "service", "label": "Amazon CloudWatch", "parent": "sec_bar" } },
            { "op": "add_node", "node": { "id": "lambda_legend", "kind": "service", "label": "AWS Lambda", "parent": "legend_box" } },
            { "op": "add_node", "node": { "id": "lambda_strict", "kind": "service", "label": "AWS Lambda", "parent": "sec_bar" } },
            { "op": "add_node", "node": { "id": "badge_1", "kind": "service", "label": "1" } },
            { "op": "add_node", "node": { "id": "err_loop", "kind": "service", "label": "Er" } },
            { "op": "add_node", "node": { "id": "async_legend", "kind": "service", "label": "Asynchronous trigger" } },
            { "op": "add_node", "node": { "id": "ddb", "kind": "service", "label": "Amazon DynamoDB", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "worker_lambda", "kind": "service", "label": "AWS Lambda", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "cognito", "kind": "service", "label": "Amazon Cognito", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "apigw", "kind": "service", "label": "Amazon API Gateway", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "kms", "kind": "service", "label": "AWS KMS", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3_data", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e_ddb_lambda", "from": "ddb", "to": "worker_lambda", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_cog_apigw", "from": "cognito", "to": "apigw", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_kms_s3", "from": "kms", "to": "s3_data", "direction": "one_way" } }
        ]
    })
    .to_string();

    let mut patch = extract_and_parse_wire_patch(&patch_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    canonicalize_patch_catalog_refs(&mut patch, &registry);
    let doc = match apply_topology_patch(&empty_doc, &patch)
        .ok()
        .unwrap_or_else(|| unreachable!())
    {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { .. } => unreachable!(),
    };

    // Exempted: vpc_icon, iam_sec, cw_mon, lambda_legend (inside legend_box).
    // Strict: lambda_strict (compute outside legend box), plus unparented fake nodes without cross-cutting ancestor.
    let isolated = find_isolated_vision_nodes(&doc, "page_main");
    let isolated_ids: Vec<&str> = isolated.iter().map(|(id, _, _)| id.as_str()).collect();
    assert!(!isolated_ids.contains(&"vpc_icon"));
    assert!(!isolated_ids.contains(&"iam_sec"));
    assert!(!isolated_ids.contains(&"cw_mon"));
    assert!(!isolated_ids.contains(&"lambda_legend"));
    assert!(isolated_ids.contains(&"lambda_strict"));

    let anomalies = find_suspicious_aws_edge_anomalies(&doc, "page_main");
    for expected_path in [
        "topology.nodes.badge_1",
        "topology.nodes.err_loop",
        "topology.nodes.async_legend",
        "topology.edges.e_ddb_lambda",
        "topology.edges.e_cog_apigw",
        "topology.edges.e_kms_s3",
    ] {
        assert!(
            anomalies
                .iter()
                .any(|i| i.code == AI_VISION_EDGE_SANITY_CODE && i.path == expected_path),
            "missing expected sanity anomaly at '{expected_path}': {anomalies:?}"
        );
    }

    // 2. Pass-2 structural non-regression guard:
    //    If Pass 2 deletes a node or increases heuristic issue count, fall back cleanly to Pass 1!
    let pass1_valid = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Pass 1 valid 8-node diagram",
        "source": { "actor": "ai", "request_id": "p2-guard-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "cf", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "apigw", "kind": "service", "label": "Amazon API Gateway", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "l1", "kind": "service", "label": "AWS Lambda", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "l2", "kind": "service", "label": "AWS Lambda", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "ddb", "kind": "service", "label": "Amazon DynamoDB", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "sqs", "kind": "service", "label": "Amazon SQS", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e1", "from": "users", "to": "cf", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e2", "from": "cf", "to": "apigw", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e3", "from": "apigw", "to": "l1", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e4", "from": "l1", "to": "sqs", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e5", "from": "sqs", "to": "l2", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e6", "from": "l2", "to": "ddb", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e7", "from": "l1", "to": "s3", "direction": "one_way" } }
        ]
    })
    .to_string();

    #[derive(Clone, Copy)]
    enum Pass2RegressMode {
        DeleteNode,
        AddBadReversedEdge,
        DeleteValidEdgeWhenZeroIssues,
    }
    struct RegressingPass2Provider {
        pass1_reply: String,
        mode: Pass2RegressMode,
    }
    impl AiProviderPort for RegressingPass2Provider {
        fn provider_id(&self) -> &str {
            "regress-p2-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "regress-p2-mock".to_string(),
                model_id: "regress-1".to_string(),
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
                let is_pass2 = request.system_prompt.contains("Pass-2 Visual Edge Auditor");
                let content = if !is_pass2 {
                    self.pass1_reply.clone()
                } else {
                    let marker = "WIRE CONTEXT (JSON):\n";
                    let wire_str = request.user_prompt.split(marker).nth(1).unwrap_or("{}");
                    let wire_val: serde_json::Value =
                        serde_json::from_str(wire_str).unwrap_or_default();
                    let cand_fp = wire_val["base_topology_fingerprint"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let ops = match self.mode {
                        Pass2RegressMode::DeleteNode => serde_json::json!([
                            { "op": "delete_edge", "id": "e7" },
                            { "op": "delete_node", "id": "s3" }
                        ]),
                        Pass2RegressMode::AddBadReversedEdge => serde_json::json!([
                            { "op": "add_edge", "edge": { "id": "e_bad_rev", "from": "ddb", "to": "l2", "direction": "one_way" } }
                        ]),
                        Pass2RegressMode::DeleteValidEdgeWhenZeroIssues => serde_json::json!([
                            { "op": "delete_edge", "id": "e7" }
                        ]),
                    };
                    serde_json::json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": "page_main",
                        "base_topology_fingerprint": cand_fp,
                        "summary": "Regressing Pass-2 patch",
                        "source": { "actor": "ai", "request_id": "p2-regress" },
                        "operations": ops
                    })
                    .to_string()
                };
                Ok(AiCompletionResponse {
                    provider_id: "regress-p2-mock".to_string(),
                    model_id: "regress-1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage {
                        input_tokens: Some(100),
                        output_tokens: Some(50),
                        total_tokens: Some(150),
                    },
                })
            })
        }
    }

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let p2_cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Subcase A: Pass 2 deletes a node -> falls back cleanly to Pass 1 (8 nodes preserved, pass1_document == None).
    let out_del = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &RegressingPass2Provider {
            pass1_reply: pass1_valid.clone(),
            mode: Pass2RegressMode::DeleteNode,
        },
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct",
        selection: AiSelection::default(),
        request_id: "p2-guard-del",
        config: &p2_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(out_del.status, SemanticHealStatus::ReadyForApproval);
    assert!(out_del.pass1_document.is_none());
    assert_eq!(
        out_del.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(
        out_del
            .proposed_document
            .as_ref()
            .map(|d| d.pages[0].topology.nodes.len()),
        Some(8)
    );

    // Subcase B: Pass 2 adds reversed DynamoDB -> Lambda edge (heuristic issue count 0 -> 1) -> falls back to Pass 1!
    let out_heur = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &RegressingPass2Provider {
            pass1_reply: pass1_valid.clone(),
            mode: Pass2RegressMode::AddBadReversedEdge,
        },
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct",
        selection: AiSelection::default(),
        request_id: "p2-guard-heur",
        config: &p2_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(out_heur.status, SemanticHealStatus::ReadyForApproval);
    assert!(out_heur.pass1_document.is_none());
    assert_eq!(
        out_heur.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert!(!out_heur
        .proposed_document
        .as_ref()
        .is_some_and(|d| d.pages[0]
            .topology
            .edges
            .iter()
            .any(|e| e.id == "e_bad_rev")));

    // Subcase C: When Pass 1 had 0 heuristic issues, Pass 2 deleting a valid edge (7 -> 6) falls back to Pass 1!
    let out_shrink = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &RegressingPass2Provider {
            pass1_reply: pass1_valid,
            mode: Pass2RegressMode::DeleteValidEdgeWhenZeroIssues,
        },
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct",
        selection: AiSelection::default(),
        request_id: "p2-guard-shrink",
        config: &p2_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());
    assert_eq!(out_shrink.status, SemanticHealStatus::ReadyForApproval);
    assert!(out_shrink.pass1_document.is_none());
    assert_eq!(
        out_shrink.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(
        out_shrink
            .proposed_document
            .as_ref()
            .map(|d| d.pages[0].topology.edges.len()),
        Some(7)
    );
}

#[test]
fn wire_parser_normalizes_enum_aliases_and_preserves_strict_rejections() {
    use p2a_ai::parser::normalize_enum_key;
    use p2a_schema::{
        AnnotationKind, BorderStyle, CatalogEntryKind, ContainerKind, EdgeDirection, EdgeEmphasis,
        EdgeRelation, EdgeSimActionType, NodeKind, PatchActor, TopologyOperation,
    };

    assert_eq!(normalize_enum_key("OneWay"), "one_way");
    assert_eq!(normalize_enum_key("TwoWay"), "two_way");
    assert_eq!(normalize_enum_key("AddNode"), "add_node");
    assert_eq!(normalize_enum_key("DataRead"), "data_read");
    assert_eq!(normalize_enum_key("AwsCloud"), "aws_cloud");
    assert_eq!(normalize_enum_key("AWSCloud"), "aws_cloud");
    assert_eq!(normalize_enum_key("ExternalSystem"), "external_system");
    assert_eq!(normalize_enum_key("  Bi-Directional  "), "bi_directional");
    assert_eq!(normalize_enum_key("two__way"), "two_way");

    let patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Normalize LLM enum aliases cleanly",
        "source": { "actor": "Assistant", "request_id": "alias-1" },
        "operations": [
            {
                "op": "AddContainer",
                "container": {
                    "id": "aws_c",
                    "kind": "AwsCloud",
                    "label": "AWS Cloud",
                    "border_style": "Dashed"
                }
            },
            {
                "op": "AddContainer",
                "container": {
                    "id": "custom_box",
                    "kind": "MyCustomZone",
                    "label": "Custom",
                    "parent": "aws_c"
                }
            },
            {
                "op": "AddNode",
                "node": {
                    "id": "ext_user",
                    "kind": "ExternalSystem",
                    "label": "Partner API",
                    "catalog_ref": {
                        "catalog_id": "aws-icons",
                        "entry_id": "service:storage:amazon-simple-storage-service",
                        "kind": "aws_service",
                        "slug": "amazon-simple-storage-service"
                    }
                }
            },
            {
                "op": "AddNode",
                "node": {
                    "id": "custom_n",
                    "kind": "MyCustomNode",
                    "label": "Custom Node",
                    "parent": "aws_c"
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_two_way",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "two_way",
                    "relation": "https",
                    "style": { "emphasis": "Primary" },
                    "simulation_action": { "action_type": "Read" }
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_bi_dir",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "bi_directional",
                    "relation": "event"
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_both",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "both",
                    "relation": "monitoring"
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_unidir",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "unidirectional",
                    "relation": "write"
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_oneway",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "oneway",
                    "relation": "authorization"
                }
            },
            {
                "op": "AddEdge",
                "edge": {
                    "id": "e_undir",
                    "from": "ext_user",
                    "to": "custom_n",
                    "direction": "undirected",
                    "relation": "deployment"
                }
            },
            {
                "op": "UpdateEdge",
                "id": "e_two_way",
                "changes": { "direction": "TwoWay", "relation": "read" }
            },
            {
                "op": "AddAnnotation",
                "annotation": { "id": "note_1", "kind": "Callout", "text": "Boundary note" }
            }
        ]
    })
    .to_string();

    let parsed = extract_and_parse_wire_patch(&patch_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(parsed.source.actor, PatchActor::Ai);
    assert_eq!(parsed.operations.len(), 12);

    match &parsed.operations[0] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(container.kind, ContainerKind::AwsCloud);
            assert_eq!(container.border_style, Some(BorderStyle::Dashed));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[1] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(
                container.kind,
                ContainerKind::Custom("MyCustomZone".to_string())
            );
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[2] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::ExternalSystem);
            assert_eq!(
                node.catalog_ref.as_ref().map(|c| c.kind),
                Some(CatalogEntryKind::Service)
            );
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[3] {
        TopologyOperation::AddNode { node } => {
            assert_eq!(node.kind, NodeKind::Custom("MyCustomNode".to_string()));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[4] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::Bidirectional);
            assert_eq!(edge.relation, Some(EdgeRelation::Traffic));
            assert_eq!(
                edge.style.as_ref().and_then(|s| s.emphasis),
                Some(EdgeEmphasis::Primary)
            );
            assert_eq!(
                edge.simulation_action.as_ref().map(|a| a.action_type),
                Some(EdgeSimActionType::Read)
            );
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[5] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::Bidirectional);
            assert_eq!(edge.relation, Some(EdgeRelation::EventTrigger));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[6] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::Bidirectional);
            assert_eq!(edge.relation, Some(EdgeRelation::Monitoring));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[7] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::OneWay);
            assert_eq!(edge.relation, Some(EdgeRelation::DataWrite));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[8] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::OneWay);
            assert_eq!(edge.relation, Some(EdgeRelation::Auth));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[9] {
        TopologyOperation::AddEdge { edge } => {
            assert_eq!(edge.direction, EdgeDirection::None);
            assert_eq!(edge.relation, Some(EdgeRelation::Deploy));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[10] {
        TopologyOperation::UpdateEdge { changes, .. } => {
            assert_eq!(changes.direction, Some(EdgeDirection::Bidirectional));
            assert_eq!(changes.relation, Some(Some(EdgeRelation::DataRead)));
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed.operations[11] {
        TopologyOperation::AddAnnotation { annotation } => {
            assert_eq!(annotation.kind, AnnotationKind::Callout);
        }
        other => unreachable!("unexpected op: {other:?}"),
    }

    // Object form `{"mcp_agent": "..."}` must remain untouched.
    let mcp_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "MCP actor preserved",
        "source": { "actor": { "mcp_agent": "claude-desktop" }, "request_id": "mcp-1" },
        "operations": []
    })
    .to_string();
    let mcp_parsed = extract_and_parse_wire_patch(&mcp_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        mcp_parsed.source.actor,
        PatchActor::McpAgent("claude-desktop".to_string())
    );

    // Unknown direction `"diagonal"` MUST still be rejected.
    let bad_dir = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Bad direction",
        "source": { "actor": "ai", "request_id": "r-bad" },
        "operations": [{
            "op": "AddEdge",
            "edge": { "id": "e1", "from": "a", "to": "b", "direction": "diagonal" }
        }]
    })
    .to_string();
    assert!(extract_and_parse_wire_patch(&bad_dir).is_err());

    // Forbidden coordinates/layout/XML MUST still be rejected even with normalized enums.
    let with_coords = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Coords rejected",
        "source": { "actor": "Assistant", "request_id": "r-coords" },
        "operations": [{
            "op": "AddNode",
            "node": { "id": "n1", "kind": "Service", "label": "S3", "x": 100, "y": 200 }
        }]
    })
    .to_string();
    assert!(extract_and_parse_wire_patch(&with_coords).is_err());

    let with_layout = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Layout rejected",
        "source": { "actor": "ai", "request_id": "r-layout" },
        "layout_overrides": {},
        "operations": []
    })
    .to_string();
    assert!(extract_and_parse_wire_patch(&with_layout).is_err());

    // Missing `kind` on catalog_ref / annotation / container is safely inferred without weakening firewall.
    let missing_kind_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Infer missing kind fields",
        "source": { "actor": "ai", "request_id": "r-infer-kind" },
        "operations": [
            {
                "op": "add_container",
                "container": { "id": "vpc_edge", "label": "Edge VPC" }
            },
            {
                "op": "add_node",
                "node": {
                    "id": "iot_core",
                    "label": "AWS IoT Core",
                    "parent": "vpc_edge",
                    "catalog_ref": { "entry_id": "service:internet-of-things:aws-iot-core" }
                }
            },
            {
                "op": "add_annotation",
                "annotation": { "id": "b_note", "text": "Cross-page link" }
            }
        ]
    })
    .to_string();
    let inferred = extract_and_parse_wire_patch(&missing_kind_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    match &inferred.operations[0] {
        TopologyOperation::AddContainer { container } => {
            assert_eq!(container.kind, ContainerKind::Vpc);
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &inferred.operations[1] {
        TopologyOperation::AddNode { node } => {
            let cref = node.catalog_ref.as_ref().unwrap_or_else(|| unreachable!());
            assert_eq!(cref.kind, CatalogEntryKind::Service);
            assert_eq!(cref.catalog_id, "aws-icons");
            assert_eq!(cref.slug, "aws-iot-core");
        }
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &inferred.operations[2] {
        TopologyOperation::AddAnnotation { annotation } => {
            assert_eq!(annotation.kind, AnnotationKind::Note);
        }
        other => unreachable!("unexpected op: {other:?}"),
    }

    // Missing `source` / `source.actor` / `summary` defaults safely while missing `target_page_id` still fails.
    let missing_actor_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "source": {},
        "operations": []
    })
    .to_string();
    let defaulted_actor = extract_and_parse_wire_patch(&missing_actor_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(defaulted_actor.source.actor, PatchActor::Ai);
    assert_eq!(defaulted_actor.summary, "AI topology patch");

    // `update_node` with `"kind": null` and `update_edge` with `"direction": null` MUST preserve
    // `None` (leave unchanged) instead of coercing to `"service"` / `"one_way"`.
    use p2a_schema::{apply_topology_patch, ArchitectureDocument, PatchApplyOutcome};
    let mut base_doc: ArchitectureDocument = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    base_doc.pages[0].topology.nodes.push(p2a_schema::Node {
        id: "db_main".to_string(),
        kind: NodeKind::Database,
        label: "Ledger DB".to_string(),
        subtitle: None,
        parent: None,
        catalog_ref: None,
        icon_ref: None,
        metadata: Default::default(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: Default::default(),
    });
    base_doc.pages[0].topology.edges.push(p2a_schema::Edge {
        id: "e_bi".to_string(),
        from: "cloudfront".to_string(),
        to: "db_main".to_string(),
        label: Some("Sync".to_string()),
        description: None,
        direction: EdgeDirection::Bidirectional,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    });
    let base_fp = fingerprint_topology(&base_doc).ok().unwrap_or_default();
    let null_update_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Preserve null kind/direction on updates",
        "source": { "actor": "ai", "request_id": "null-upd-1" },
        "operations": [
            { "op": "update_node", "id": "db_main", "changes": { "kind": null, "label": "Ledger DB v2" } },
            { "op": "update_edge", "id": "e_bi", "changes": { "direction": null, "label": "Sync v2" } }
        ]
    })
    .to_string();
    let parsed_null_upd = extract_and_parse_wire_patch(&null_update_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    match &parsed_null_upd.operations[0] {
        TopologyOperation::UpdateNode { changes, .. } => assert_eq!(changes.kind, None),
        other => unreachable!("unexpected op: {other:?}"),
    }
    match &parsed_null_upd.operations[1] {
        TopologyOperation::UpdateEdge { changes, .. } => assert_eq!(changes.direction, None),
        other => unreachable!("unexpected op: {other:?}"),
    }
    let applied_doc = match apply_topology_patch(&base_doc, &parsed_null_upd)
        .ok()
        .unwrap_or_else(|| unreachable!())
    {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { .. } => unreachable!(),
    };
    let updated_node = applied_doc.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "db_main")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(updated_node.kind, NodeKind::Database);
    assert_eq!(updated_node.label, "Ledger DB v2");
    let updated_edge = applied_doc.pages[0]
        .topology
        .edges
        .iter()
        .find(|e| e.id == "e_bi")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(updated_edge.direction, EdgeDirection::Bidirectional);
    assert_eq!(updated_edge.label.as_deref(), Some("Sync v2"));
}

#[test]
fn self_healing_forwards_schema_validation_failed_details_in_loop_engine() {
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base_fp = fingerprint_topology(&doc).ok().unwrap_or_default();
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Round 1 triggers SchemaError::ValidationFailed inside apply_topology_patch
    // (missing parent + missing edge endpoint).
    let round1_schema_err = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Broken parent and edge endpoint",
        "source": { "actor": "ai", "request_id": "schema-fb-1" },
        "operations": [
            { "op": "add_node", "node": { "id": "bad_n", "kind": "service", "label": "S3", "parent": "missing_parent_vpc" } },
            { "op": "add_edge", "edge": { "id": "bad_e", "from": "bad_n", "to": "ghost_endpoint", "direction": "two_way" } }
        ]
    })
    .to_string();

    let round2_valid = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Fixed parent and edge",
        "source": { "actor": "ai", "request_id": "schema-fb-1" },
        "operations": [
            { "op": "add_node", "node": { "id": "good_s3", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } }
        ]
    })
    .to_string();

    let provider = ScriptedProvider::new(vec![round1_schema_err, round2_valid]);
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add S3 bucket",
        selection: AiSelection::default(),
        request_id: "req-schema-fb",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    let prompts = provider.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("SCHEMA_MISSING_PARENT"));
    assert!(prompts[1].contains("SCHEMA_MISSING_EDGE_ENDPOINT"));
    assert!(prompts[1].contains("missing_parent_vpc"));
    assert!(prompts[1].contains("ghost_endpoint"));
}

#[test]
fn canonicalize_never_hijacks_actor_or_external_nodes_via_subtitle() {
    use p2a_ai::canonicalize_patch_catalog_refs;
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, NodeKind, Topology};
    use p2a_schema::patch::TopologyOperation;
    use p2a_schema::{
        apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, CURRENT_SCHEMA_VERSION,
        CURRENT_SPEC_REVISION,
    };
    use p2a_validator::ArchitectureValidator;

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "actor_canon_doc".to_string(),
            title: "Actor Canon".to_string(),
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
    };
    let base_fp = fingerprint_topology(&empty_doc).ok().unwrap_or_default();

    let raw_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Actor and external nodes with AWS-mentioning subtitles",
        "source": { "actor": "ai", "request_id": "actor-canon-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "ext", "kind": "external_zone", "label": "External" } },
            { "op": "add_node", "node": { "id": "test_caller", "kind": "actor", "label": "Test Caller", "subtitle": "Invokes Demo Lambda", "parent": "ext", "catalog_ref": null } },
            { "op": "add_node", "node": { "id": "hallucinated_actor", "kind": "actor", "label": "Ops Reviewer", "subtitle": "Lambda & Bedrock", "parent": "ext", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "hallucinated_ext", "kind": "external_system", "label": "Webhook Sink", "subtitle": "S3 bucket events", "parent": "ext", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:storage:amazon-simple-storage-service", "kind": "service", "slug": "amazon-simple-storage-service" } } },
            { "op": "add_node", "node": { "id": "users_actor", "kind": "actor", "label": "Users", "subtitle": "Invokes Demo Lambda", "parent": "ext" } },
            { "op": "add_node", "node": { "id": "svc_labeled_caller", "kind": "service", "label": "Test Caller", "subtitle": "Invokes Demo Lambda", "parent": "ext" } },
            { "op": "update_node", "id": "test_caller", "changes": { "kind": "actor", "label": "Ops Reviewer", "subtitle": "Invokes Demo Lambda" } },
            { "op": "update_node", "id": "test_caller", "changes": { "kind": "actor", "label": "Test Caller", "subtitle": "Invokes Demo Lambda" } },
            { "op": "update_node", "id": "test_caller", "changes": { "kind": "actor", "label": "Test Caller", "subtitle": "Invokes Demo Lambda", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    let mut patch = extract_and_parse_wire_patch(&raw_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    canonicalize_patch_catalog_refs(&mut patch, &registry);

    let find_add = |id: &str| {
        patch
            .operations
            .iter()
            .find_map(|op| match op {
                TopologyOperation::AddNode { node } if node.id == id => Some(node),
                _ => None,
            })
            .unwrap_or_else(|| unreachable!())
    };

    let tc = find_add("test_caller");
    assert_eq!(tc.kind, NodeKind::Actor);
    assert!(tc.catalog_ref.is_none());

    let ha = find_add("hallucinated_actor");
    assert_eq!(ha.kind, NodeKind::Actor);
    assert!(ha.catalog_ref.is_none());

    let he = find_add("hallucinated_ext");
    assert_eq!(he.kind, NodeKind::ExternalSystem);
    assert!(he.catalog_ref.is_none());

    let ua = find_add("users_actor");
    assert_eq!(ua.kind, NodeKind::Actor);
    assert_eq!(
        ua.catalog_ref.as_ref().map(|c| c.entry_id.as_str()),
        Some("resource:general-icons:users")
    );

    let slc = find_add("svc_labeled_caller");
    assert_eq!(slc.kind, NodeKind::ExternalSystem);
    assert!(slc.catalog_ref.is_none());

    let op_len = patch.operations.len();
    match patch.operations.get(op_len.saturating_sub(3)) {
        Some(TopologyOperation::UpdateNode { changes, .. }) => {
            assert_eq!(changes.catalog_ref, None);
        }
        _ => unreachable!(),
    }
    match patch.operations.get(op_len.saturating_sub(2)) {
        Some(TopologyOperation::UpdateNode { changes, .. }) => {
            assert_eq!(changes.catalog_ref, Some(None));
        }
        _ => unreachable!(),
    }
    match patch.operations.last() {
        Some(TopologyOperation::UpdateNode { changes, .. }) => {
            assert_eq!(changes.catalog_ref, Some(None));
        }
        _ => unreachable!(),
    }

    // Remove update_node operations before applying onto empty_doc so add_node operations validate cleanly inside external_zone.
    patch.operations.pop();
    patch.operations.pop();
    patch.operations.pop();
    let doc = match apply_topology_patch(&empty_doc, &patch)
        .ok()
        .unwrap_or_else(|| unreachable!())
    {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { .. } => unreachable!(),
    };
    let report = ArchitectureValidator::new(&registry).validate(&doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "expected 0 validation errors for actor/external nodes inside external_zone, got: {:?}",
        report.issues
    );
}
