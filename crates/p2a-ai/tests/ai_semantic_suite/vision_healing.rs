use super::support::*;

#[test]
fn vision_disconnected_group_triggers_bounded_heal_and_never_loops() {
    use p2a_ai::AI_VISION_DISCONNECTED_GROUP_CODE;
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{
        ArchitectureDocument, Severity, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
    };

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "vis_heal_doc".to_string(),
            title: "Vision Heal".to_string(),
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

    // Patch with TWO component_groups under aws_cloud:
    // - web_group has cloudfront -> s3_web (no cross-group edge)
    // - cost_group has athena -> cur_report (no cross-group edge)
    // Both are disconnected from each other!
    let disconnected_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision round 1 missing cross-group edge",
        "source": { "actor": "ai", "request_id": "vis-heal" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "web_group", "kind": "component_group", "label": "Web UI component", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "cost_group", "kind": "component_group", "label": "Cost component", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "appsync", "kind": "service", "label": "AWS AppSync", "parent": "web_group" } },
            { "op": "add_node", "node": { "id": "athena", "kind": "service", "label": "Amazon Athena", "parent": "cost_group" } },
            { "op": "add_node", "node": { "id": "cur", "kind": "service", "label": "AWS Cost & Usage Report (CUR)", "parent": "cost_group" } },
            { "op": "add_edge", "edge": { "id": "edge_internal", "from": "athena", "to": "cur", "direction": "one_way" } }
        ]
    })
    .to_string();

    // Round 2 adds the cross-group edge appsync -> athena.
    let connected_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision round 2 recovered cross-group edge",
        "source": { "actor": "ai", "request_id": "vis-heal" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "web_group", "kind": "component_group", "label": "Web UI component", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "cost_group", "kind": "component_group", "label": "Cost component", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "appsync", "kind": "service", "label": "AWS AppSync", "parent": "web_group" } },
            { "op": "add_node", "node": { "id": "athena", "kind": "service", "label": "Amazon Athena", "parent": "cost_group" } },
            { "op": "add_node", "node": { "id": "cur", "kind": "service", "label": "AWS Cost & Usage Report (CUR)", "parent": "cost_group" } },
            { "op": "add_edge", "edge": { "id": "edge_internal", "from": "athena", "to": "cur", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "edge_cross", "from": "appsync", "to": "athena", "direction": "bidirectional" } }
        ]
    })
    .to_string();

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        max_output_tokens: 4096,
        image_attachments: vec![valid_img],
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Case A: Round 1 triggers self-heal on disconnected group -> Round 2 recovers edge -> ReadyForApproval with 0 errors/warnings of AI_VISION_DISCONNECTED_GROUP.
    let events_a: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
    let sink_a = FnProgressSink(|ev: AiProgressEvent| {
        if let Ok(mut g) = events_a.lock() {
            g.push(ev);
        }
    });
    let provider_a = ScriptedProvider::new(vec![disconnected_patch.clone(), connected_patch]);
    let outcome_a = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_a,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct this AWS diagram",
        selection: AiSelection::default(),
        request_id: "vis-heal-a",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &sink_a,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_a.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_a.rounds_used, 2);
    assert_eq!(
        outcome_a.traces[0].outcome,
        HealRoundOutcome::ValidationFailed
    );
    assert_eq!(outcome_a.traces[1].outcome, HealRoundOutcome::Passed);
    assert!(!outcome_a
        .validation
        .issues
        .iter()
        .any(|i| i.code == AI_VISION_DISCONNECTED_GROUP_CODE));

    // Verify Vision bumped max_output_tokens >= 8192 and fed AI_VISION_DISCONNECTED_GROUP into round 2.
    assert!(provider_a.max_tokens().iter().all(|&t| t >= 8192));
    let prompts_a = provider_a.prompts();
    assert_eq!(prompts_a.len(), 2);
    assert!(prompts_a[1].contains(AI_VISION_DISCONNECTED_GROUP_CODE));
    assert!(prompts_a[1].contains("cost_group"));
    assert!(prompts_a[1].contains("athena"));

    // Verify SelfHealing progress event named the disconnected group.
    let recorded_a = events_a.lock().map(|g| g.clone()).unwrap_or_default();
    assert!(recorded_a
        .iter()
        .any(|e| e.stage == AiProgressStage::SelfHealing && e.message.contains("cost_group")));

    // Case B: If round 2 STILL leaves an intentional standalone group, NEVER loop to round 3;
    // return ReadyForApproval with non-blocking Severity::Warning(AI_VISION_DISCONNECTED_GROUP).
    let provider_b =
        ScriptedProvider::new(vec![disconnected_patch.clone(), disconnected_patch.clone()]);
    let outcome_b = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_b,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct this AWS diagram",
        selection: AiSelection::default(),
        request_id: "vis-heal-b",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_b.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_b.rounds_used, 2);
    assert_eq!(provider_b.prompts().len(), 2);
    assert!(!outcome_b.validation.has_errors());
    assert!(outcome_b.validation.issues.iter().any(|i| {
        i.code == AI_VISION_DISCONNECTED_GROUP_CODE && i.severity == Severity::Warning
    }));
}

#[test]
fn vision_isolated_node_edge_sanity_and_subtitle_canonicalization_work() {
    use p2a_ai::{
        canonicalize_patch_catalog_refs, find_isolated_vision_nodes,
        find_suspicious_aws_edge_anomalies, AI_VISION_EDGE_SANITY_CODE,
    };
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, NodeKind, Topology};
    use p2a_schema::patch::TopologyOperation;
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
            id: "vis_audit_unit_doc".to_string(),
            title: "Vision Audit Unit".to_string(),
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

    // Build a topology exhibiting all 3 Vision failure modes:
    // 1. Subtitle "Container image" on ECR node -> must canonicalize to resource + NodeKind::Resource,
    //    and "Users" -> NodeKind::Actor.
    // 2. `ecr_isolated` stands alone with 0 incident edges inside `discovery_component`.
    // 3. `dynamodb_settings` fans out 3 OneWay edges to compute/API nodes (plus 1 S3 backup excluded),
    //    AND `aws_config` sits between `users` and `cloudfront`.
    let raw_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision pass 1 with isolated ECR and edge anomalies",
        "source": { "actor": "ai", "request_id": "vis-audit-unit" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "discovery_component", "kind": "component_group", "label": "Discovery component", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "service", "label": "Users" } },
            { "op": "add_node", "node": { "id": "aws_config", "kind": "service", "label": "AWS Config", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "cloudfront", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "dynamodb_settings", "kind": "service", "label": "Amazon DynamoDB", "subtitle": "Settings table", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "appsync", "kind": "service", "label": "AWS AppSync", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "gremlin_lambda", "kind": "service", "label": "AWS Lambda", "subtitle": "Gremlin Resolver", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "fargate", "kind": "service", "label": "AWS Fargate", "parent": "discovery_component" } },
            { "op": "add_node", "node": { "id": "s3_backup", "kind": "service", "label": "Amazon S3", "subtitle": "Backup", "parent": "aws_cloud" } },
            { "op": "add_node", "node": {
                "id": "ecr_isolated",
                "kind": "service",
                "label": "Amazon Elastic Container Registry",
                "subtitle": "Container image",
                "parent": "discovery_component",
                "catalog_ref": {
                    "catalog_id": "aws-icons",
                    "entry_id": "service:containers:amazon-elastic-container-registry",
                    "kind": "service",
                    "slug": "amazon-elastic-container-registry"
                }
            }},
            { "op": "add_edge", "edge": { "id": "e_users_config", "from": "users", "to": "aws_config", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_config_cf", "from": "aws_config", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_db_1", "from": "dynamodb_settings", "to": "appsync", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_db_2", "from": "dynamodb_settings", "to": "gremlin_lambda", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_db_3", "from": "dynamodb_settings", "to": "fargate", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_db_s3", "from": "dynamodb_settings", "to": "s3_backup", "direction": "one_way" } }
        ]
    })
    .to_string();

    let mut patch = extract_and_parse_wire_patch(&raw_patch)
        .ok()
        .unwrap_or_else(|| unreachable!());
    canonicalize_patch_catalog_refs(&mut patch, &registry);

    // Check subtitle-aware canonicalization + NodeKind upgrades.
    let ecr_op = patch
        .operations
        .iter()
        .find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == "ecr_isolated" => Some(node),
            _ => None,
        })
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ecr_op.kind, NodeKind::Resource);
    assert_eq!(
        ecr_op.catalog_ref.as_ref().map(|c| c.entry_id.as_str()),
        Some("resource:containers:amazon-elastic-container-registry-image")
    );

    let users_op = patch
        .operations
        .iter()
        .find_map(|op| match op {
            TopologyOperation::AddNode { node } if node.id == "users" => Some(node),
            _ => None,
        })
        .unwrap_or_else(|| unreachable!());
    assert_eq!(users_op.kind, NodeKind::Actor);

    let doc = match apply_topology_patch(&empty_doc, &patch)
        .ok()
        .unwrap_or_else(|| unreachable!())
    {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { .. } => unreachable!(),
    };

    // 1. Isolated node detection catches `ecr_isolated` inside `discovery_component`.
    let isolated = find_isolated_vision_nodes(&doc, "page_main");
    assert_eq!(isolated.len(), 1);
    assert_eq!(isolated[0].0, "ecr_isolated");
    assert_eq!(isolated[0].1, "Amazon Elastic Container Registry");
    assert_eq!(isolated[0].2.as_deref(), Some("discovery_component"));

    // 2. Suspicious AWS edge sanity catches DynamoDB 3-target fan-out, AWS Config -> CloudFront, and Users -> AWS Config.
    let anomalies = find_suspicious_aws_edge_anomalies(&doc, "page_main");
    assert!(
        anomalies.iter().any(|i| {
            i.code == AI_VISION_EDGE_SANITY_CODE
                && i.path == "topology.nodes.dynamodb_settings"
                && i.message.contains("3 outgoing one_way edges")
                && !i.message.contains("s3_backup")
        }),
        "expected DynamoDB 3-target fan-out anomaly (excluding s3_backup): {anomalies:?}"
    );
    assert!(
        anomalies.iter().any(|i| {
            i.code == AI_VISION_EDGE_SANITY_CODE && i.path == "topology.edges.e_config_cf"
        }),
        "expected AWS Config -> CloudFront anomaly: {anomalies:?}"
    );
    assert!(
        anomalies.iter().any(|i| {
            i.code == AI_VISION_EDGE_SANITY_CODE && i.path == "topology.edges.e_users_config"
        }),
        "expected Users -> AWS Config anomaly: {anomalies:?}"
    );
}

#[test]
fn vision_two_pass_edge_audit_applies_surgical_patch_and_falls_back_gracefully() {
    use p2a_ai::{
        AI_VISION_EDGE_SANITY_CODE, AI_VISION_ISOLATED_NODE_CODE,
        FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE,
    };
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{
        apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, Severity,
        CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
    };

    // Verify FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE passes strict wire firewall.
    assert!(extract_and_parse_wire_patch(FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE).is_ok());

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "vis_pass2_doc".to_string(),
            title: "Vision Pass 2".to_string(),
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

    let pass1_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision pass 1 initial reconstruction",
        "source": { "actor": "ai", "request_id": "vis-p2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "vpc_main", "kind": "vpc", "label": "VPC", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "private_subnet", "kind": "private_subnet", "label": "Private Subnet", "parent": "vpc_main" } },
            { "op": "add_container", "container": { "id": "discovery_group", "kind": "component_group", "label": "Discovery component", "parent": "private_subnet" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "aws_config", "kind": "service", "label": "AWS Config", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "cloudfront", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "fargate", "kind": "service", "label": "AWS Fargate", "parent": "discovery_group" } },
            { "op": "add_node", "node": { "id": "ecr_image", "kind": "service", "label": "Amazon Elastic Container Registry", "subtitle": "Container image", "parent": "discovery_group" } },
            { "op": "add_edge", "edge": { "id": "e_wrong_config_cf", "from": "aws_config", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_users_cf", "from": "users", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_cf_fargate", "from": "cloudfront", "to": "fargate", "direction": "one_way" } }
        ]
    })
    .to_string();

    // Dynamic provider that inspects Pass 2's wire context fingerprint and returns a surgical
    // `delete_edge` + `add_edge` patch targeting `candidate` (not `base_doc`).
    struct TwoPassAuditProvider {
        pass1_reply: String,
        pass2_mode: Pass2Mode,
        seen_system_prompts: Mutex<Vec<String>>,
        seen_user_prompts: Mutex<Vec<String>>,
        call_count: Mutex<usize>,
    }

    enum Pass2Mode {
        SurgicalFix,
        InvalidJson,
    }

    impl AiProviderPort for TwoPassAuditProvider {
        fn provider_id(&self) -> &str {
            "two-pass-mock"
        }

        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "two-pass-mock".to_string(),
                model_id: "vision-mock-1".to_string(),
                supports_structured_json: true,
                supports_vision: true,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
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
                let idx = {
                    let mut c = self.call_count.lock().unwrap_or_else(|e| e.into_inner());
                    let curr = *c;
                    *c += 1;
                    curr
                };
                if let Ok(mut g) = self.seen_system_prompts.lock() {
                    g.push(request.system_prompt.clone());
                }
                if let Ok(mut g) = self.seen_user_prompts.lock() {
                    g.push(request.user_prompt.clone());
                }

                let content = if idx == 0 {
                    self.pass1_reply.clone()
                } else {
                    match self.pass2_mode {
                        Pass2Mode::InvalidJson => "NOT VALID JSON {{{".to_string(),
                        Pass2Mode::SurgicalFix => {
                            // Extract candidate's `base_topology_fingerprint` from WIRE CONTEXT JSON.
                            let marker = "WIRE CONTEXT (JSON):\n";
                            let wire_str = request.user_prompt.split(marker).nth(1).unwrap_or("{}");
                            let wire_val: serde_json::Value =
                                serde_json::from_str(wire_str).unwrap_or_default();
                            let cand_fp = wire_val["base_topology_fingerprint"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            serde_json::json!({
                                "patch_kind": "topology",
                                "patch_version": 1,
                                "target_page_id": "page_main",
                                "base_topology_fingerprint": cand_fp,
                                "summary": "Replace AWS Config->CloudFront and connect Fargate->ECR image",
                                "source": { "actor": "ai", "request_id": "vis-p2-audit" },
                                "operations": [
                                    { "op": "delete_edge", "id": "e_wrong_config_cf" },
                                    { "op": "add_edge", "edge": { "id": "e_fargate_config", "from": "fargate", "to": "aws_config", "label": "Query resources", "direction": "one_way" } },
                                    { "op": "add_edge", "edge": { "id": "e_fargate_ecr", "from": "fargate", "to": "ecr_image", "label": "Pull container", "direction": "one_way" } }
                                ]
                            })
                            .to_string()
                        }
                    }
                };

                Ok(AiCompletionResponse {
                    provider_id: "two-pass-mock".to_string(),
                    model_id: "vision-mock-1".to_string(),
                    request_id: request.request_id,
                    content,
                    usage: TokenUsage {
                        input_tokens: Some(120),
                        output_tokens: Some(60),
                        total_tokens: Some(180),
                    },
                })
            })
        }
    }

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Case 1: Pass 2 applies surgical delete_edge + add_edge onto Pass 1 and yields a merged
    // `applied_patch` that applies cleanly directly to `empty_doc` (`base_doc`)!
    let provider_fix = TwoPassAuditProvider {
        pass1_reply: pass1_patch.clone(),
        pass2_mode: Pass2Mode::SurgicalFix,
        seen_system_prompts: Mutex::new(Vec::new()),
        seen_user_prompts: Mutex::new(Vec::new()),
        call_count: Mutex::new(0),
    };
    let events: Mutex<Vec<AiProgressEvent>> = Mutex::new(Vec::new());
    let sink = FnProgressSink(|ev: AiProgressEvent| {
        if let Ok(mut g) = events.lock() {
            g.push(ev);
        }
    });
    let outcome_fix = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_fix,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-p2-fix",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &sink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_fix.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_fix.rounds_used, 2);
    assert!(!outcome_fix.validation.has_errors());
    assert!(!outcome_fix
        .validation
        .issues
        .iter()
        .any(|i| i.code == AI_VISION_ISOLATED_NODE_CODE || i.code == AI_VISION_EDGE_SANITY_CODE));

    // Verify Pass 2 received the dedicated Visual Edge Audit system prompt + structured findings.
    let sys_prompts = provider_fix
        .seen_system_prompts
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    assert_eq!(sys_prompts.len(), 2);
    assert!(sys_prompts[1].contains("Pass-2 Visual Edge Auditor"));
    let user_prompts = provider_fix
        .seen_user_prompts
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    assert!(user_prompts[1].contains(AI_VISION_ISOLATED_NODE_CODE));
    assert!(user_prompts[1].contains(AI_VISION_EDGE_SANITY_CODE));
    assert!(user_prompts[1].contains("ecr_image"));

    // Verify SSE progress emitted Pass 2 Visual Edge Audit message.
    let recorded = events.lock().map(|g| g.clone()).unwrap_or_default();
    assert!(recorded.iter().any(|e| {
        e.stage == AiProgressStage::SelfHealing && e.message.contains("Pass 2 Visual Edge Audit")
    }));

    // Verify `proposed_document` has corrected edges and `applied_patch` applies cleanly to `base_doc`!
    let proposed = outcome_fix
        .proposed_document
        .as_ref()
        .unwrap_or_else(|| unreachable!());
    let edges = &proposed.pages[0].topology.edges;
    assert!(!edges.iter().any(|e| e.id == "e_wrong_config_cf"));
    assert!(edges
        .iter()
        .any(|e| e.id == "e_fargate_ecr" && e.from == "fargate" && e.to == "ecr_image"));
    assert!(edges
        .iter()
        .any(|e| e.id == "e_fargate_config" && e.from == "fargate" && e.to == "aws_config"));

    let merged_patch = outcome_fix
        .applied_patch
        .as_ref()
        .unwrap_or_else(|| unreachable!());
    let replayed = match apply_topology_patch(&empty_doc, merged_patch)
        .ok()
        .unwrap_or_else(|| unreachable!())
    {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { .. } => unreachable!(),
    };
    assert_eq!(
        fingerprint_topology(&replayed).ok(),
        fingerprint_topology(proposed).ok()
    );

    // Case 2: Graceful Fallback Safety — if Pass 2 returns invalid JSON, NEVER discard valid Pass 1!
    let provider_bad_p2 = TwoPassAuditProvider {
        pass1_reply: pass1_patch,
        pass2_mode: Pass2Mode::InvalidJson,
        seen_system_prompts: Mutex::new(Vec::new()),
        seen_user_prompts: Mutex::new(Vec::new()),
        call_count: Mutex::new(0),
    };
    let outcome_fb = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_bad_p2,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-p2-fallback",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_fb.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_fb.rounds_used, 2);
    assert_eq!(
        outcome_fb.traces[1].outcome,
        HealRoundOutcome::WireParseFailed
    );
    assert!(!outcome_fb.validation.has_errors());
    assert!(outcome_fb
        .validation
        .issues
        .iter()
        .any(|i| i.code == AI_VISION_ISOLATED_NODE_CODE && i.severity == Severity::Warning));
    assert!(outcome_fb
        .validation
        .issues
        .iter()
        .any(|i| i.code == AI_VISION_EDGE_SANITY_CODE && i.severity == Severity::Warning));
    let fb_doc = outcome_fb
        .proposed_document
        .as_ref()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fb_doc.pages[0].topology.nodes.len(), 5);
}

#[test]
fn vision_pass2_cancellation_aborts_immediately_and_never_falls_back() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use p2a_ai::AiError;
    use p2a_ports::AtomicCancelFlag;
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "vis_cancel_doc".to_string(),
            title: "Vision Cancel".to_string(),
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

    // Pass-1 produces a valid topology with an isolated ECR node so Pass 2 is triggered.
    let pass1_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision pass 1 with isolated ECR",
        "source": { "actor": "ai", "request_id": "vis-cancel" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "cloudfront", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3_web", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "ecr_isolated", "kind": "service", "label": "Amazon Elastic Container Registry", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e_users_cf", "from": "users", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_cf_s3", "from": "cloudfront", "to": "s3_web", "direction": "one_way" } }
        ]
    })
    .to_string();

    enum CancelPass2Behavior {
        /// Returns `Err(PortError::cancelled())` during Pass-2 call (even if cancel flag is false).
        ReturnPortCancelled,
        /// Flips external cancel flag during Pass-2 call and returns `Err(PortError::cancelled())`.
        FlipFlagOnPass2,
        /// Flips external cancel flag at end of Pass-1 so Pass-2 must abort before calling provider.
        FlipFlagAfterPass1,
    }

    struct CancelPass2Provider<'c> {
        pass1_reply: String,
        behavior: CancelPass2Behavior,
        flag: &'c AtomicCancelFlag,
        calls: Mutex<usize>,
    }

    impl AiProviderPort for CancelPass2Provider<'_> {
        fn provider_id(&self) -> &str {
            "cancel-pass2-mock"
        }

        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "cancel-pass2-mock".to_string(),
                model_id: "vision-cancel-1".to_string(),
                supports_structured_json: true,
                supports_vision: true,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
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
                let idx = {
                    let mut c = self.calls.lock().unwrap_or_else(|e| e.into_inner());
                    let curr = *c;
                    *c += 1;
                    curr
                };
                if idx == 0 {
                    if matches!(self.behavior, CancelPass2Behavior::FlipFlagAfterPass1) {
                        self.flag.cancel();
                    }
                    Ok(AiCompletionResponse {
                        provider_id: "cancel-pass2-mock".to_string(),
                        model_id: "vision-cancel-1".to_string(),
                        request_id: request.request_id,
                        content: self.pass1_reply.clone(),
                        usage: TokenUsage {
                            input_tokens: Some(100),
                            output_tokens: Some(50),
                            total_tokens: Some(150),
                        },
                    })
                } else {
                    if matches!(self.behavior, CancelPass2Behavior::FlipFlagOnPass2) {
                        self.flag.cancel();
                    }
                    Err(PortError::cancelled())
                }
            })
        }
    }

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Subcase A: Pass-2 provider returns `PortError::cancelled()` -> MUST return `Err(AiError::Cancelled)`.
    let flag_a = AtomicCancelFlag::new();
    let provider_a = CancelPass2Provider {
        pass1_reply: pass1_patch.clone(),
        behavior: CancelPass2Behavior::ReturnPortCancelled,
        flag: &flag_a,
        calls: Mutex::new(0),
    };
    let res_a = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_a,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-cancel-a",
        config: &cfg,
        cancel: &flag_a,
        progress: &NoopProgressSink,
    }))
    .unwrap_or_else(|| unreachable!());
    assert_eq!(res_a.err(), Some(AiError::Cancelled));
    assert_eq!(
        *provider_a.calls.lock().unwrap_or_else(|e| e.into_inner()),
        2
    );

    // Subcase B: Cancel flag flips during Pass-2 call -> MUST return `Err(AiError::Cancelled)`.
    let flag_b = AtomicCancelFlag::new();
    let provider_b = CancelPass2Provider {
        pass1_reply: pass1_patch.clone(),
        behavior: CancelPass2Behavior::FlipFlagOnPass2,
        flag: &flag_b,
        calls: Mutex::new(0),
    };
    let res_b = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_b,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-cancel-b",
        config: &cfg,
        cancel: &flag_b,
        progress: &NoopProgressSink,
    }))
    .unwrap_or_else(|| unreachable!());
    assert_eq!(res_b.err(), Some(AiError::Cancelled));
    assert_eq!(
        *provider_b.calls.lock().unwrap_or_else(|e| e.into_inner()),
        2
    );

    // Subcase C: Cancel flag flips after Pass-1 -> MUST abort immediately without calling Pass-2!
    let flag_c = AtomicCancelFlag::new();
    let provider_c = CancelPass2Provider {
        pass1_reply: pass1_patch,
        behavior: CancelPass2Behavior::FlipFlagAfterPass1,
        flag: &flag_c,
        calls: Mutex::new(0),
    };
    let saw_failed = AtomicBool::new(false);
    let sink_c = FnProgressSink(|ev: AiProgressEvent| {
        if ev.stage == AiProgressStage::Failed && ev.message.contains("cancelled") {
            saw_failed.store(true, Ordering::SeqCst);
        }
    });
    let res_c = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_c,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-cancel-c",
        config: &cfg,
        cancel: &flag_c,
        progress: &sink_c,
    }))
    .unwrap_or_else(|| unreachable!());
    assert_eq!(res_c.err(), Some(AiError::Cancelled));
    assert_eq!(
        *provider_c.calls.lock().unwrap_or_else(|e| e.into_inner()),
        1
    );
    assert!(saw_failed.load(Ordering::SeqCst));
}

#[test]
fn vision_pass2_accumulates_tokens_and_respects_max_total_tokens_budget() {
    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
    use p2a_schema::{ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "vis_tokens_doc".to_string(),
            title: "Vision Tokens".to_string(),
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

    let pass1_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision pass 1 with isolated ECR",
        "source": { "actor": "ai", "request_id": "vis-tokens" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "cloudfront", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3_web", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "ecr_isolated", "kind": "service", "label": "Amazon Elastic Container Registry", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e_users_cf", "from": "users", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_cf_s3", "from": "cloudfront", "to": "s3_web", "direction": "one_way" } }
        ]
    })
    .to_string();

    struct TokenAccountingProvider {
        pass1_reply: String,
        pass1_usage: TokenUsage,
        pass2_usage: TokenUsage,
        calls: Mutex<usize>,
    }

    impl AiProviderPort for TokenAccountingProvider {
        fn provider_id(&self) -> &str {
            "token-pass2-mock"
        }

        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "token-pass2-mock".to_string(),
                model_id: "vision-tok-1".to_string(),
                supports_structured_json: true,
                supports_vision: true,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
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
                let idx = {
                    let mut c = self.calls.lock().unwrap_or_else(|e| e.into_inner());
                    let curr = *c;
                    *c += 1;
                    curr
                };
                if idx == 0 {
                    Ok(AiCompletionResponse {
                        provider_id: "token-pass2-mock".to_string(),
                        model_id: "vision-tok-1".to_string(),
                        request_id: request.request_id,
                        content: self.pass1_reply.clone(),
                        usage: self.pass1_usage.clone(),
                    })
                } else {
                    let marker = "WIRE CONTEXT (JSON):\n";
                    let wire_str = request.user_prompt.split(marker).nth(1).unwrap_or("{}");
                    let wire_val: serde_json::Value =
                        serde_json::from_str(wire_str).unwrap_or_default();
                    let cand_fp = wire_val["base_topology_fingerprint"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let content = serde_json::json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": "page_main",
                        "base_topology_fingerprint": cand_fp,
                        "summary": "Connect CloudFront to ECR",
                        "source": { "actor": "ai", "request_id": "vis-tokens-p2" },
                        "operations": [
                            { "op": "add_edge", "edge": { "id": "e_cf_ecr", "from": "cloudfront", "to": "ecr_isolated", "direction": "one_way" } }
                        ]
                    })
                    .to_string();
                    Ok(AiCompletionResponse {
                        provider_id: "token-pass2-mock".to_string(),
                        model_id: "vision-tok-1".to_string(),
                        request_id: request.request_id,
                        content,
                        usage: self.pass2_usage.clone(),
                    })
                }
            })
        }
    }

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };

    // Case 1: Within `max_total_tokens` -> Pass-2 executes, and BOTH Pass-1 and Pass-2 token
    // usage are accumulated into `outcome.cumulative_tokens` and recorded in `traces`.
    let provider_within = TokenAccountingProvider {
        pass1_reply: pass1_patch.clone(),
        pass1_usage: TokenUsage {
            input_tokens: Some(120),
            output_tokens: Some(60),
            total_tokens: Some(180),
        },
        pass2_usage: TokenUsage {
            input_tokens: Some(140),
            output_tokens: Some(70),
            total_tokens: Some(210),
        },
        calls: Mutex::new(0),
    };
    let cfg_within = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img.clone()],
        egress_policy: p2a_ai::AiEgressPolicy {
            max_total_tokens: 500,
            ..Default::default()
        },
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let outcome_within = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_within,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-tok-within",
        config: &cfg_within,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_within.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_within.rounds_used, 2);
    assert_eq!(
        *provider_within
            .calls
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
        2
    );
    assert_eq!(outcome_within.traces.len(), 2);
    assert_eq!(outcome_within.traces[0].usage.input_tokens, Some(120));
    assert_eq!(outcome_within.traces[0].usage.output_tokens, Some(60));
    assert_eq!(outcome_within.traces[1].usage.input_tokens, Some(140));
    assert_eq!(outcome_within.traces[1].usage.output_tokens, Some(70));
    assert_eq!(outcome_within.cumulative_tokens, 390);

    // Case 2: Pass-1 exhausts `max_total_tokens` (180 >= 180) -> Pass-2 MUST NOT launch!
    let provider_capped = TokenAccountingProvider {
        pass1_reply: pass1_patch,
        pass1_usage: TokenUsage {
            input_tokens: Some(120),
            output_tokens: Some(60),
            total_tokens: Some(180),
        },
        pass2_usage: TokenUsage {
            input_tokens: Some(140),
            output_tokens: Some(70),
            total_tokens: Some(210),
        },
        calls: Mutex::new(0),
    };
    let cfg_capped = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![valid_img],
        egress_policy: p2a_ai::AiEgressPolicy {
            max_total_tokens: 180,
            ..Default::default()
        },
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let outcome_capped = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_capped,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-tok-capped",
        config: &cfg_capped,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .and_then(Result::ok)
    .unwrap_or_else(|| unreachable!());

    assert_eq!(outcome_capped.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome_capped.rounds_used, 1);
    assert_eq!(
        *provider_capped
            .calls
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
        1,
        "Pass 2 must NOT launch when cumulative_tokens already reached max_total_tokens"
    );
    assert_eq!(outcome_capped.traces.len(), 1);
    assert_eq!(outcome_capped.cumulative_tokens, 180);
}
