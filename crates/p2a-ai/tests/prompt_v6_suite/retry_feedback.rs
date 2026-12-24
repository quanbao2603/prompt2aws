use super::support::*;

#[test]
fn retry_feedback_includes_high_signal_warnings_only_when_errors_trigger_retry(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    // Case A1: Low-signal-only warnings (even with `max_heal_rounds: 3`) NEVER trigger a retry round.
    let low_signal_only_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Low-signal warnings only",
        "source": { "actor": "ai", "request_id": "low-warn-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "empty_group", "kind": "component_group", "label": "Empty Placeholder Group", "parent": "region_east" } },
            { "op": "add_node", "node": { "id": "demo_lambda", "kind": "service", "label": "Demo Lambda With Excessively Verbose Display Label", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    let low_warn_stub = StubProvider::new(vec![low_signal_only_patch], false);
    let low_warn_outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &low_warn_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create a Demo Lambda in us-east-1",
        selection: AiSelection::default(),
        request_id: "low-warn-only-heal",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(
        low_warn_outcome.status,
        SemanticHealStatus::ReadyForApproval
    );
    assert_eq!(low_warn_outcome.rounds_used, 1);
    assert_eq!(low_warn_stub.captured().len(), 1);
    assert!(!low_warn_outcome.validation.has_errors());
    assert!(low_warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_EMPTY_CONTAINER));
    assert!(low_warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_VERBOSE_NODE_LABEL));

    // Case A2: Even with high-signal warnings, `max_heal_rounds: 1` completes in 1 call.
    let warnings_only_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Topology with non-blocking warnings only",
        "source": { "actor": "ai", "request_id": "warn-only-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "ext_mixed", "kind": "external_zone", "label": "External" } },
            { "op": "add_node", "node": { "id": "test_caller", "kind": "actor", "label": "Test Caller", "parent": "ext_mixed" } },
            { "op": "add_node", "node": { "id": "github_repo", "kind": "external_system", "label": "GitHub", "parent": "ext_mixed" } },
            { "op": "add_node", "node": { "id": "demo_lambda", "kind": "service", "label": "Demo Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "orch_lambda", "kind": "service", "label": "Orchestrator Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "cw_logs", "kind": "service", "label": "CloudWatch Logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "cw_alarm", "kind": "service", "label": "CloudWatch Alarm", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "iam_roles", "kind": "service", "label": "IAM Roles", "parent": "aws_cloud", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:security-identity:aws-identity-and-access-management", "kind": "service", "slug": "aws-identity-and-access-management" } } },
            { "op": "add_edge", "edge": { "id": "e_call", "from": "test_caller", "to": "demo_lambda", "label": "Invoke", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_logs_alarm", "from": "cw_logs", "to": "cw_alarm", "label": "Telemetry", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_orch", "from": "iam_roles", "to": "orch_lambda", "label": "Role", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh", "from": "orch_lambda", "to": "github_repo", "label": "Open PR", "direction": "one_way" } }
        ]
    })
    .to_string();

    let single_round_cfg = SemanticHealConfig {
        max_heal_rounds: 1,
        ..Default::default()
    };
    let warn_stub = StubProvider::new(vec![warnings_only_patch], false);
    let warn_outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &warn_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create serverless remediation flow in us-east-1",
        selection: AiSelection::default(),
        request_id: "warn-only-heal",
        config: &single_round_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(warn_outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(warn_outcome.rounds_used, 1);
    assert_eq!(warn_stub.captured().len(), 1);
    assert!(!warn_outcome.validation.has_errors());
    assert!(warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_MIXED_EXTERNAL_CONTAINER));
    assert!(warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER));
    assert!(warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_PLURAL_IAM_SINGLE_TARGET));
    assert!(warn_outcome
        .validation
        .warnings()
        .any(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ));

    // Case B: When a blocking validation error triggers round 2, high-signal warnings (max 4, total <= 12)
    // are appended to `validation_errors` in round 2's wire context while low-signal warnings stay excluded.
    let err_plus_warnings_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Defective patch with blocking error and high-signal warnings",
        "source": { "actor": "ai", "request_id": "err-warn-r1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "ext_mixed", "kind": "external_zone", "label": "External" } },
            { "op": "add_node", "node": { "id": "test_caller", "kind": "actor", "label": "Test Caller", "parent": "ext_mixed" } },
            { "op": "add_node", "node": { "id": "github_repo", "kind": "external_system", "label": "GitHub", "parent": "ext_mixed" } },
            { "op": "add_node", "node": { "id": "demo_lambda", "kind": "service", "label": "Demo Lambda With Excessively Verbose Display Label", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "orch_lambda", "kind": "service", "label": "Orchestrator Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "cw_logs", "kind": "service", "label": "CloudWatch Logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "cw_alarm", "kind": "service", "label": "CloudWatch Alarm", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "iam_roles", "kind": "service", "label": "IAM Roles", "parent": "aws_cloud", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:security-identity:aws-identity-and-access-management", "kind": "service", "slug": "aws-identity-and-access-management" } } },
            { "op": "add_node", "node": { "id": "typo_svc", "kind": "service", "label": "Typo Service", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda-typo-xyz", "kind": "service", "slug": "aws-lambda-typo-xyz" } } },
            { "op": "add_edge", "edge": { "id": "e_call", "from": "test_caller", "to": "demo_lambda", "label": "Invoke", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_logs_alarm", "from": "cw_logs", "to": "cw_alarm", "label": "Telemetry", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_orch", "from": "iam_roles", "to": "orch_lambda", "label": "Role", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh", "from": "orch_lambda", "to": "github_repo", "label": "Open PR", "direction": "one_way" } }
        ]
    })
    .to_string();

    let clean_r2_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Fixed topology",
        "source": { "actor": "ai", "request_id": "err-warn-r2" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "demo_lambda", "kind": "service", "label": "Demo Lambda", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } }
        ]
    })
    .to_string();

    let heal_stub = StubProvider::new(vec![err_plus_warnings_patch, clean_r2_patch.clone()], false);
    let heal_outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &heal_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create serverless remediation flow in us-east-1",
        selection: AiSelection::default(),
        request_id: "err-warn-heal",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(heal_outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(heal_outcome.rounds_used, 2);

    let captured = heal_stub.captured();
    assert_eq!(captured.len(), 2);
    let (_, r2_wire_str) = captured[1]
        .user_prompt
        .split_once("WIRE CONTEXT (JSON):\n")
        .ok_or("missing round 2 wire context")?;
    let r2_wire: serde_json::Value = serde_json::from_str(r2_wire_str)?;
    let feedback = r2_wire["validation_errors"]
        .as_array()
        .ok_or("missing validation_errors array in round 2 wire context")?;
    assert!(feedback.len() <= 12);

    let codes: Vec<&str> = feedback
        .iter()
        .filter_map(|item| item["code"].as_str())
        .collect();
    assert!(codes.contains(&validator_codes::UNKNOWN_CATALOG_ENTRY));
    assert!(codes.contains(&validator_codes::BP_MIXED_EXTERNAL_CONTAINER));
    assert!(codes.contains(&validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER));
    assert!(codes.contains(&validator_codes::BP_PLURAL_IAM_SINGLE_TARGET));
    assert!(codes.contains(&validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ));
    assert!(!codes.contains(&validator_codes::BP_VERBOSE_NODE_LABEL));
    assert!(!codes.contains(&validator_codes::BP_ISOLATED_NODE));

    let warn_feedback_count = feedback
        .iter()
        .filter(|item| item["severity"].as_str() == Some("warning"))
        .count();
    assert_eq!(warn_feedback_count, 4);

    // Case C: High-signal warnings injected into retry feedback are strictly capped at 4.
    let mut cap_ops = vec![
        serde_json::json!({ "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } }),
        serde_json::json!({ "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "US East", "subtitle": "us-east-1", "parent": "aws_cloud" } }),
        serde_json::json!({ "op": "add_node", "node": { "id": "cw_logs", "kind": "service", "label": "CloudWatch Logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } }),
        serde_json::json!({ "op": "add_node", "node": { "id": "cw_alarm", "kind": "service", "label": "CloudWatch Alarm", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } }),
        serde_json::json!({ "op": "add_node", "node": { "id": "typo_svc", "kind": "service", "label": "Typo Service", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda-typo-xyz", "kind": "service", "slug": "aws-lambda-typo-xyz" } } }),
    ];
    for i in 0..6 {
        cap_ops.push(serde_json::json!({
            "op": "add_edge",
            "edge": { "id": format!("e_la_{i}"), "from": "cw_logs", "to": "cw_alarm", "label": "Telemetry", "direction": "one_way" }
        }));
    }
    let cap_r1 = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Cap test round 1",
        "source": { "actor": "ai", "request_id": "cap-r1" },
        "operations": cap_ops
    })
    .to_string();
    let cap_stub = StubProvider::new(vec![cap_r1, clean_r2_patch], false);
    let cap_outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &cap_stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Check warning feedback cap",
        selection: AiSelection::default(),
        request_id: "err-warn-cap",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;
    assert_eq!(cap_outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(cap_outcome.rounds_used, 2);
    let cap_captured = cap_stub.captured();
    assert_eq!(cap_captured.len(), 2);
    let (_, cap_wire_str) = cap_captured[1]
        .user_prompt
        .split_once("WIRE CONTEXT (JSON):\n")
        .ok_or("missing cap round 2 wire context")?;
    let cap_wire: serde_json::Value = serde_json::from_str(cap_wire_str)?;
    let cap_feedback = cap_wire["validation_errors"]
        .as_array()
        .ok_or("missing cap validation_errors")?;
    let cap_warns = cap_feedback
        .iter()
        .filter(|item| item["severity"].as_str() == Some("warning"))
        .count();
    assert_eq!(cap_warns, 4);
    assert_eq!(cap_feedback.len(), 5);
    Ok(())
}
