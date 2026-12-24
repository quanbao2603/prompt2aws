use super::quality_self_heal::OutcomeStubProvider;
use super::support::*;

fn iam_hygiene_round1_fanout_patch(summary: &str, request_id: &str) -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": summary,
        "source": { "actor": "ai", "request_id": request_id },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_container", "container": { "id": "aws_account", "kind": "aws_account", "label": "AWS Account", "parent": "aws_cloud" } },
            { "op": "add_container", "container": { "id": "region_east", "kind": "region", "label": "Primary Region", "subtitle": "us-east-1", "parent": "aws_account" } },
            { "op": "add_container", "container": { "id": "ext_zone", "kind": "external_zone", "label": "External Zone" } },
            { "op": "add_node", "node": { "id": "iam_role", "kind": "service", "label": "Lambda Execution Role", "subtitle": "Execution role", "parent": "aws_account", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:security-identity:aws-identity-and-access-management", "kind": "service", "slug": "aws-identity-and-access-management" } } },
            { "op": "add_node", "node": { "id": "demo_lambda", "kind": "service", "label": "Demo Lambda", "subtitle": "Intentional fault", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "orch_lambda", "kind": "service", "label": "Orchestrator Lambda", "subtitle": "Evidence + patch", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:compute:aws-lambda", "kind": "service", "slug": "aws-lambda" } } },
            { "op": "add_node", "node": { "id": "bedrock", "kind": "service", "label": "Amazon Bedrock", "subtitle": "Amazon Ergo", "parent": "region_east" } },
            { "op": "add_node", "node": { "id": "ssm_param", "kind": "service", "label": "SSM Parameter Store", "subtitle": "SecureString token", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:aws-systems-manager", "kind": "service", "slug": "aws-systems-manager" } } },
            { "op": "add_node", "node": { "id": "cw_logs_demo", "kind": "service", "label": "CloudWatch Logs (Demo)", "subtitle": "Demo logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "cw_logs_orch", "kind": "service", "label": "CloudWatch Logs (Orch)", "subtitle": "Audit logs", "parent": "region_east", "catalog_ref": { "catalog_id": "aws-icons", "entry_id": "service:management-tools:amazon-cloudwatch", "kind": "service", "slug": "amazon-cloudwatch" } } },
            { "op": "add_node", "node": { "id": "github_repo", "kind": "external_system", "label": "GitHub Repository", "subtitle": "No auto-merge", "parent": "ext_zone" } },
            { "op": "add_edge", "edge": { "id": "e_iam_demo", "from": "iam_role", "to": "demo_lambda", "label": "Execution role", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_orch", "from": "iam_role", "to": "orch_lambda", "label": "Execution role", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_bedrock", "from": "iam_role", "to": "bedrock", "label": "bedrock:InvokeModel", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_ssm", "from": "iam_role", "to": "ssm_param", "label": "ssm:GetParameter", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_logs_orch", "from": "iam_role", "to": "cw_logs_orch", "label": "logs:PutLogEvents", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_iam_logs_demo", "from": "iam_role", "to": "cw_logs_demo", "label": "logs:GetLogEvents", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_demo_logs", "from": "demo_lambda", "to": "cw_logs_demo", "label": "Logs", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_logs_read", "from": "cw_logs_demo", "to": "orch_lambda", "label": "Read incident logs", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_logs", "from": "orch_lambda", "to": "cw_logs_orch", "label": "Audit logs", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_ssm", "from": "orch_lambda", "to": "ssm_param", "label": "Read token / GetParameter", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_bedrock", "from": "orch_lambda", "to": "bedrock", "label": "Invoke model (Ergo)", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_orch_gh", "from": "orch_lambda", "to": "github_repo", "label": "Read allowlist + Branch + PR", "direction": "bidirectional" } }
        ]
    })
    .to_string()
}

#[test]
fn iam_hygiene_round2_removes_flagged_direct_service_edges_and_renames_singular_role(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    let r1 = iam_hygiene_round1_fanout_patch("Round 1 with IAM fanout", "iam-r1");
    let r2 = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Remove IAM->target edges and pluralize IAM role label",
        "source": { "actor": "ai", "request_id": "iam-r2" },
        "operations": [
            { "op": "update_node", "id": "iam_role", "changes": { "label": "IAM Roles", "subtitle": "2 Least-Privilege Roles" } },
            { "op": "delete_edge", "id": "e_iam_bedrock" },
            { "op": "delete_edge", "id": "e_iam_ssm" },
            { "op": "delete_edge", "id": "e_iam_logs_orch" },
            { "op": "delete_edge", "id": "e_iam_logs_demo" },
            { "op": "update_edge", "id": "e_orch_bedrock", "changes": { "description": "Converse API; IAM bedrock:InvokeModel" } },
            { "op": "update_edge", "id": "e_orch_ssm", "changes": { "description": "SecureString; IAM ssm:GetParameter" } },
            { "op": "update_edge", "id": "e_logs_read", "changes": { "description": "FilterLogEvents; IAM logs:FilterLogEvents" } },
            { "op": "update_edge", "id": "e_orch_logs", "changes": { "description": "Audit JSON; IAM logs:PutLogEvents" } }
        ]
    })
    .to_string();

    let stub = OutcomeStubProvider::new(vec![Ok(r1), Ok(r2)], false);
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create serverless Lambda remediation workflow in us-east-1",
        selection: AiSelection::default(),
        request_id: "iam-heal-clean",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    let sent_r2 = &stub.captured()[1].user_prompt;
    assert!(sent_r2.contains(validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE));
    assert!(sent_r2.contains(validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE));
    assert!(sent_r2.contains("VALIDATOR_BP_IAM_DIRECT_TO_TARGET_SERVICE"));

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    assert_eq!(outcome.traces[1].outcome, HealRoundOutcome::Passed);

    let final_doc = outcome
        .proposed_document
        .as_ref()
        .ok_or("missing final proposed_document")?;
    let page = &final_doc.pages[0];
    assert_eq!(page.topology.edges.len(), 8);
    assert!(!page.topology.edges.iter().any(|e| matches!(
        e.id.as_str(),
        "e_iam_bedrock" | "e_iam_ssm" | "e_iam_logs_orch" | "e_iam_logs_demo"
    )));
    assert_eq!(
        outcome
            .validation
            .warnings()
            .filter(|w| matches!(
                w.code.as_str(),
                validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE
                    | validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE
                    | validator_codes::BP_PLURAL_IAM_SINGLE_TARGET
            ))
            .count(),
        0,
        "unexpected remaining IAM warnings: {:?}",
        outcome.validation.issues
    );
    let iam_node = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "iam_role")
        .ok_or("missing iam_role")?;
    assert_eq!(iam_node.label, "IAM Roles");
    Ok(())
}

#[test]
fn iam_hygiene_surgical_guard_blocks_dropping_valid_runtime_edge_beyond_resolved_iam_warnings(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let starter = empty_doc("page_main");
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        ..Default::default()
    };

    let r1 =
        iam_hygiene_round1_fanout_patch("Round 1 kept when extra edge dropped", "iam-guard-r1");
    let r2_drops_extra = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "__COPY_FP__",
        "summary": "Drops IAM edges PLUS valid runtime edge",
        "source": { "actor": "ai", "request_id": "iam-guard-r2" },
        "operations": [
            { "op": "update_node", "id": "iam_role", "changes": { "label": "IAM Roles" } },
            { "op": "delete_edge", "id": "e_iam_bedrock" },
            { "op": "delete_edge", "id": "e_iam_ssm" },
            { "op": "delete_edge", "id": "e_iam_logs_orch" },
            { "op": "delete_edge", "id": "e_iam_logs_demo" },
            { "op": "delete_edge", "id": "e_orch_bedrock" }
        ]
    })
    .to_string();

    let stub = OutcomeStubProvider::new(vec![Ok(r1), Ok(r2_drops_extra)], false);
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &stub,
        registry: &registry,
        base_doc: &starter,
        page_id: "page_main",
        user_prompt: "Create serverless Lambda remediation workflow in us-east-1",
        selection: AiSelection::default(),
        request_id: "iam-heal-guard",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 1);
    assert_eq!(
        outcome.traces[1].outcome,
        HealRoundOutcome::ValidationFailed
    );
    let kept_doc = outcome
        .proposed_document
        .as_ref()
        .ok_or("missing fallback Round 1 document")?;
    assert_eq!(kept_doc.pages[0].topology.edges.len(), 12);
    assert!(kept_doc.pages[0]
        .topology
        .edges
        .iter()
        .any(|e| e.id == "e_orch_bedrock"));
    Ok(())
}
