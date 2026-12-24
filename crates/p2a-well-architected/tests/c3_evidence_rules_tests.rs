//! Evidence-gated rule and safe non-fabricating Auto-Fix tests (Wave EXT-C Slice C3).

use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyOperation};
use p2a_schema::{parse_yaml, validate_document, ArchitectureDocument};
use p2a_well_architected::{
    builtin_rule_catalog, is_autofix_supported, propose_finding_autofix, review_architecture,
    ruleset_hash, well_architected_error_codes, FindingStatus, ReviewOptions, RuleRegistry,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opts_with_na() -> ReviewOptions {
    ReviewOptions {
        include_not_applicable: true,
        ..Default::default()
    }
}

fn preview_cas_revalidate_rereview(
    doc: &ArchitectureDocument,
    rule_id: &str,
    opts: &ReviewOptions,
) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let before = review_architecture(doc, opts)?;
    let finding = before
        .findings
        .iter()
        .find(|f| f.rule_id == rule_id)
        .ok_or_else(|| format!("expected finding {rule_id}"))?;
    assert!(
        finding.autofix_available,
        "expected autofix_available=true for {rule_id}"
    );

    let plan = propose_finding_autofix(doc, &finding.finding_id, opts)?;
    assert!(plan.requires_approval);
    assert!(
        !plan
            .patch
            .operations
            .iter()
            .any(|op| matches!(op, TopologyOperation::AddNode { .. })),
        "evidence-gated C3 autofix for {rule_id} must never fabricate new nodes"
    );

    // Verify stale topology fingerprint (CAS/Edit Gate) is rejected before applying valid patch.
    let mut stale_patch = plan.patch.clone();
    stale_patch.base_topology_fingerprint = "sha256:stale_fingerprint".to_string();
    let stale_outcome = apply_topology_patch(doc, &stale_patch)?;
    assert!(
        matches!(stale_outcome, PatchApplyOutcome::Conflict { .. }),
        "stale base_topology_fingerprint must trigger CAS conflict"
    );

    let applied = match apply_topology_patch(doc, &plan.patch)? {
        PatchApplyOutcome::Applied {
            document,
            validation,
            ..
        } => {
            assert!(
                !validation.has_errors(),
                "patched doc failed schema validation"
            );
            assert_eq!(document.document_revision, doc.document_revision + 1);
            *document
        }
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected CAS conflict: {}", conflict.message).into());
        }
    };

    let reval = validate_document(&applied);
    assert!(
        !reval.has_errors(),
        "revalidated document must have no errors"
    );

    let after = review_architecture(&applied, opts)?;
    assert!(
        !after.findings.iter().any(|f| f.rule_id == rule_id
            && matches!(f.status, FindingStatus::Open | FindingStatus::Unknown)),
        "finding {rule_id} must resolve semantically after autofix"
    );
    Ok(applied)
}

#[test]
fn ruleset_hash_is_deterministic_and_reflects_38_rules() {
    let catalog = builtin_rule_catalog();
    assert_eq!(catalog.len(), 38);
    for expected_id in [
        "SEC-BEDROCK-GUARDRAILS-001",
        "OPS-BEDROCK-LOGGING-001",
        "COST-BEDROCK-TOKEN-BUDGET-001",
        "SEC-APIGW-AUTH-001",
        "REL-APIGW-THROTTLING-001",
        "SEC-CLOUDFRONT-OAC-001",
        "SEC-CLOUDFRONT-WAF-001",
        "REL-ECS-MULTIAZ-001",
        "REL-EKS-MULTIAZ-001",
        "PERF-VPC-ENDPOINT-001",
        "SUS-GRAVITON-RIGHTSIZE-001",
        "SUS-S3-LIFECYCLE-001",
        "REL-DYNAMODB-PITR-001",
        "SEC-EDGE-WAF-001",
        "SEC-KMS-ROTATION-001",
    ] {
        let def = catalog.iter().find(|r| r.rule_id == expected_id);
        assert!(def.is_some(), "missing expected rule {expected_id}");
        if let Some(d) = def {
            assert!(!d.title.trim().is_empty());
            assert!(!d.description.trim().is_empty());
        }
    }
    let h1 = ruleset_hash();
    let h2 = ruleset_hash();
    assert_eq!(h1, h2);
    assert!(h1.starts_with("sha256:"));
    assert_eq!(h1, RuleRegistry::default_aws_rules().ruleset_hash());

    let custom_empty = RuleRegistry::new().ruleset_hash();
    assert_ne!(h1, custom_empty);
}

#[test]
fn lambda_failure_handling_covers_sync_async_sqs_unknown_na_and_safe_autofix() -> TestResult {
    // 1. NotApplicable when no Lambda exists
    let no_lambda = parse_yaml(
        r#"
schema_version: 1
meta: { id: "no_lambda", title: "No Lambda" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "s3_1"
          label: "Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service" }
"#,
    )?;
    let rep_na = review_architecture(&no_lambda, &opts_with_na())?;
    assert!(rep_na.findings.iter().any(|f| {
        f.rule_id == "REL-LAMBDA-FAILURE-001" && f.status == FindingStatus::NotApplicable
    }));

    // 2. Sync & Async with on_failure_destination & SQS with redrive -> Pass; Unknown -> Unknown; Async missing both -> Open
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "lambda_cases", title: "Lambda Cases" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_sync"
          label: "Sync Fn"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "sync" }
        - id: "fn_async_dest"
          label: "Async With Dest"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", on_failure_destination: "arn:aws:sqs:us-east-1:123456789012:fail-q" }
        - id: "fn_async_dlq"
          label: "Async With DLQ"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", dlq_arn: "arn:aws:sqs:us-east-1:123456789012:dlq" }
        - id: "sqs_src"
          label: "Source Queue"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
          metadata: { redrive_policy: { deadLetterTargetArn: "arn:aws:sqs:us-east-1:123456789012:q-dlq", maxReceiveCount: 3 } }
        - id: "fn_sqs"
          label: "SQS Fn"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "fn_unknown"
          label: "Unknown Fn"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "fn_async_bare"
          label: "Async Bare"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", owner: "incident-team" }
      edges:
        - { id: "e1", from: "sqs_src", to: "fn_sqs", relation: "event_trigger" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;
    let lambda_findings: Vec<_> = rep
        .findings
        .iter()
        .filter(|f| f.rule_id == "REL-LAMBDA-FAILURE-001")
        .collect();
    assert!(!lambda_findings
        .iter()
        .any(|f| f.affected_ids.contains(&"fn_sync".to_string())));
    assert!(!lambda_findings
        .iter()
        .any(|f| f.affected_ids.contains(&"fn_async_dest".to_string())));
    assert!(!lambda_findings
        .iter()
        .any(|f| f.affected_ids.contains(&"fn_async_dlq".to_string())));
    assert!(!lambda_findings
        .iter()
        .any(|f| f.affected_ids.contains(&"fn_sqs".to_string())));

    let f_unk = lambda_findings
        .iter()
        .find(|f| f.affected_ids.contains(&"fn_unknown".to_string()))
        .ok_or("expected Unknown on fn_unknown")?;
    assert_eq!(f_unk.status, FindingStatus::Unknown);
    assert!(!f_unk.autofix_available);
    assert!(propose_finding_autofix(&doc, &f_unk.finding_id, &ReviewOptions::default()).is_err());

    // Async missing BOTH without selected destination -> Open, autofix_available=false (never fabricates SQS/SNS!)
    let f_bare = lambda_findings
        .iter()
        .find(|f| f.affected_ids.contains(&"fn_async_bare".to_string()))
        .ok_or("expected Open on fn_async_bare")?;
    assert_eq!(f_bare.status, FindingStatus::Open);
    assert!(!f_bare.autofix_available);
    let err_no_dest = propose_finding_autofix(&doc, &f_bare.finding_id, &ReviewOptions::default())
        .err()
        .ok_or("must refuse to fabricate SQS/SNS")?;
    assert_eq!(
        err_no_dest.code(),
        well_architected_error_codes::INVALID_INPUT
    );

    // 3. With an existing selected destination node -> autofix connects it without adding new nodes
    let fixable = parse_yaml(
        r#"
schema_version: 1
meta: { id: "lambda_fixable", title: "Lambda Fixable" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_async"
          label: "Async Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata:
            invocation_type: "async"
            selected_failure_destination_id: "existing_dlq"
            keep_key: "preserved"
        - id: "existing_dlq"
          label: "Existing Failure Queue"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
          metadata: { encrypted: true }
"#,
    )?;
    let before_nodes = fixable.pages[0].topology.nodes.len();
    let patched = preview_cas_revalidate_rereview(
        &fixable,
        "REL-LAMBDA-FAILURE-001",
        &ReviewOptions::default(),
    )?;
    assert_eq!(patched.pages[0].topology.nodes.len(), before_nodes);
    let fn_node = patched.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "fn_async")
        .ok_or("missing fn_async")?;
    assert_eq!(
        fn_node.metadata.get("keep_key"),
        Some(&serde_json::json!("preserved"))
    );
    assert!(patched.pages[0]
        .topology
        .edges
        .iter()
        .any(|e| e.from == "fn_async" && e.to == "existing_dlq"));

    Ok(())
}

#[test]
fn eventbridge_delivery_distinguishes_lambda_failure_and_requires_known_target() -> TestResult {
    // 1. Unknown target -> Unknown and no fabricated patch
    let unknown_target = parse_yaml(
        r#"
schema_version: 1
meta: { id: "eb_unknown", title: "EB Unknown" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "eb_rule"
          label: "Incident Rule"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eb", kind: "service", slug: "amazon-eventbridge" }
          iac: { resource_type: "aws_cloudwatch_event_rule" }
"#,
    )?;
    let rep_u = review_architecture(&unknown_target, &ReviewOptions::default())?;
    let f_u = rep_u
        .findings
        .iter()
        .find(|f| f.rule_id == "REL-EVENTBRIDGE-DELIVERY-001")
        .ok_or("expected REL-EVENTBRIDGE-DELIVERY-001")?;
    assert_eq!(f_u.status, FindingStatus::Unknown);
    assert!(!f_u.autofix_available);
    assert!(
        propose_finding_autofix(&unknown_target, &f_u.finding_id, &ReviewOptions::default())
            .is_err()
    );

    // 2. Known target (Lambda WITH its own DLQ) does NOT satisfy EventBridge delivery DLQ;
    //    attaching selected_delivery_dlq_id resolves EventBridge delivery finding without fabricating nodes.
    let eb_with_lambda = parse_yaml(
        r#"
schema_version: 1
meta: { id: "eb_known", title: "EB Known Target" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "eb_rule"
          label: "Alarm Rule"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eb", kind: "service", slug: "amazon-eventbridge" }
          iac: { resource_type: "aws_cloudwatch_event_rule" }
          metadata:
            has_delivery_dlq: false
            selected_delivery_dlq_id: "eb_dlq"
        - id: "fn_target"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", dlq_arn: "arn:aws:sqs:us-east-1:111122223333:lambda-dlq" }
        - id: "eb_dlq"
          label: "EB Delivery DLQ"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
          metadata: { encrypted: true }
      edges:
        - { id: "e1", from: "eb_rule", to: "fn_target", relation: "event_trigger" }
"#,
    )?;
    let patched = preview_cas_revalidate_rereview(
        &eb_with_lambda,
        "REL-EVENTBRIDGE-DELIVERY-001",
        &ReviewOptions::default(),
    )?;
    assert_eq!(patched.pages[0].topology.nodes.len(), 3);
    assert!(patched.pages[0]
        .topology
        .edges
        .iter()
        .any(|e| e.from == "eb_rule" && e.to == "eb_dlq"));

    Ok(())
}

#[test]
fn log_retention_enforces_valid_aws_values_and_never_shortens_retention() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "logs", title: "Log Groups" }
extensions:
  x-p2a-policy:
    log_retention_policy_days: 90
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "lg_long"
          label: "Audit Log Group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch" }
          iac: { resource_type: "aws_cloudwatch_log_group" }
          metadata: { log_group_name: "/aws/lambda/audit", retention_in_days: 365 }
        - id: "lg_short"
          label: "App Log Group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch" }
          iac: { resource_type: "aws_cloudwatch_log_group" }
          metadata: { log_group_name: "/aws/lambda/app", retention_in_days: 7, owner: "sec" }
        - id: "alarm_only"
          label: "Error Alarm"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cwa", kind: "service", slug: "cloudwatch-alarm" }
          iac: { resource_type: "aws_cloudwatch_metric_alarm" }
"#,
    )?;
    let rep = review_architecture(&doc, &ReviewOptions::default())?;
    let log_findings: Vec<_> = rep
        .findings
        .iter()
        .filter(|f| f.rule_id == "OPS-LOG-RETENTION-001")
        .collect();
    assert_eq!(log_findings.len(), 1);
    assert_eq!(log_findings[0].affected_ids, vec!["lg_short"]);

    let patched =
        preview_cas_revalidate_rereview(&doc, "OPS-LOG-RETENTION-001", &ReviewOptions::default())?;
    let lg_short = patched.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "lg_short")
        .ok_or("missing lg_short")?;
    assert_eq!(
        lg_short.metadata.get("retention_in_days"),
        Some(&serde_json::json!(90))
    );
    assert_eq!(
        lg_short.metadata.get("log_group_name"),
        Some(&serde_json::json!("/aws/lambda/app"))
    );
    assert_eq!(
        lg_short.metadata.get("owner"),
        Some(&serde_json::json!("sec"))
    );
    // Long retention preserved untouched
    let lg_long = patched.pages[0]
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "lg_long")
        .ok_or("missing lg_long")?;
    assert_eq!(
        lg_long.metadata.get("retention_in_days"),
        Some(&serde_json::json!(365))
    );

    // Missing retention without policy -> Unknown and unfixable (no fabricated retention)
    let no_policy = parse_yaml(
        r#"
schema_version: 1
meta: { id: "logs_nopol", title: "Logs No Policy" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "lg_unspec"
          label: "Lambda Log Group"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cw", kind: "service", slug: "amazon-cloudwatch" }
          iac: { resource_type: "aws_cloudwatch_log_group" }
"#,
    )?;
    let rep_np = review_architecture(&no_policy, &ReviewOptions::default())?;
    let f_np = rep_np
        .findings
        .iter()
        .find(|f| f.rule_id == "OPS-LOG-RETENTION-001")
        .ok_or("expected Unknown OPS-LOG-RETENTION-001")?;
    assert_eq!(f_np.status, FindingStatus::Unknown);
    assert!(!f_np.autofix_available);
    assert!(
        propose_finding_autofix(&no_policy, &f_np.finding_id, &ReviewOptions::default()).is_err()
    );

    Ok(())
}

#[test]
fn ssm_securestring_kms_treats_default_alias_as_encrypted_and_only_flags_cmk_when_required(
) -> TestResult {
    // 1. SecureString WITHOUT key_id and NO CMK policy -> PASS (default alias/aws/ssm encryption)
    let default_kms_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_default", title: "SSM Default KMS" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ssm_tok"
          label: "GitHub Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-systems-manager" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString" }
"#,
    )?;
    let rep_def = review_architecture(&default_kms_doc, &opts_with_na())?;
    assert!(!rep_def
        .findings
        .iter()
        .any(|f| f.rule_id == "SEC-SSM-SECURESTRING-KMS-001"));

    // 2. Policy requires CMK + selected CMK provided -> Open -> Auto-Fix sets key_id cleanly
    let cmk_policy_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_cmk", title: "SSM CMK Policy" }
extensions:
  x-p2a-policy:
    require_cmk_for_ssm: true
    ssm_cmk_key_id: "arn:aws:kms:us-east-1:111122223333:key/1234abcd"
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ssm_tok"
          label: "GitHub Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-systems-manager" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString" }
"#,
    )?;
    let patched = preview_cas_revalidate_rereview(
        &cmk_policy_doc,
        "SEC-SSM-SECURESTRING-KMS-001",
        &ReviewOptions::default(),
    )?;
    let pnode = &patched.pages[0].topology.nodes[0];
    assert_eq!(
        pnode.metadata.get("key_id"),
        Some(&serde_json::json!(
            "arn:aws:kms:us-east-1:111122223333:key/1234abcd"
        ))
    );

    // 3. Policy requires CMK WITHOUT identified CMK -> Open, autofix_available=false (no fabricated KMS key)
    let cmk_missing_id = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_cmk_none", title: "SSM CMK Unspecified" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ssm_tok"
          label: "API Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-systems-manager" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString", require_cmk: true }
"#,
    )?;
    let rep_no_cmk = review_architecture(&cmk_missing_id, &ReviewOptions::default())?;
    let f_no_cmk = rep_no_cmk
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-SSM-SECURESTRING-KMS-001")
        .ok_or("expected SEC-SSM-SECURESTRING-KMS-001")?;
    assert_eq!(f_no_cmk.status, FindingStatus::Open);
    assert!(!f_no_cmk.autofix_available);
    assert!(propose_finding_autofix(
        &cmk_missing_id,
        &f_no_cmk.finding_id,
        &ReviewOptions::default()
    )
    .is_err());

    Ok(())
}

#[test]
fn ssm_runtime_decrypt_is_manual_only_and_never_modifies_iam() -> TestResult {
    assert!(!is_autofix_supported("SEC-SSM-RUNTIME-DECRYPT-001"));

    // 1. Call evidence missing -> Unknown, manual only
    let unknown_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_rt_unk", title: "SSM Runtime Unknown" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_orch"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
        - id: "ssm_secret"
          label: "GitHub Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-ssm" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString" }
      edges:
        - { id: "e1", from: "fn_orch", to: "ssm_secret", relation: "data_read" }
"#,
    )?;
    let rep_unk = review_architecture(&unknown_doc, &ReviewOptions::default())?;
    let f_unk = rep_unk
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-SSM-RUNTIME-DECRYPT-001")
        .ok_or("expected SEC-SSM-RUNTIME-DECRYPT-001")?;
    assert_eq!(f_unk.status, FindingStatus::Unknown);
    assert!(!f_unk.autofix_available);
    assert!(
        propose_finding_autofix(&unknown_doc, &f_unk.finding_id, &ReviewOptions::default())
            .is_err()
    );

    // 2. with_decryption: false -> Open, autofix_available=false (never patches IAM!)
    let false_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_rt_false", title: "SSM Runtime False" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_orch"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { with_decryption: false }
        - id: "ssm_secret"
          label: "GitHub Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-ssm" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString" }
      edges:
        - { id: "e1", from: "fn_orch", to: "ssm_secret", relation: "data_read" }
"#,
    )?;
    let rep_f = review_architecture(&false_doc, &ReviewOptions::default())?;
    let f_open = rep_f
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-SSM-RUNTIME-DECRYPT-001")
        .ok_or("expected Open SEC-SSM-RUNTIME-DECRYPT-001")?;
    assert_eq!(f_open.status, FindingStatus::Open);
    assert!(!f_open.autofix_available);
    assert!(
        propose_finding_autofix(&false_doc, &f_open.finding_id, &ReviewOptions::default()).is_err()
    );

    // 3. with_decryption: true -> Pass
    let ok_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "ssm_rt_ok", title: "SSM Runtime OK" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "fn_orch"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { with_decryption: true }
        - id: "ssm_secret"
          label: "GitHub Token"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ssm", kind: "service", slug: "aws-ssm" }
          iac: { resource_type: "aws_ssm_parameter" }
          metadata: { parameter_type: "SecureString" }
      edges:
        - { id: "e1", from: "fn_orch", to: "ssm_secret", relation: "data_read" }
"#,
    )?;
    let rep_ok = review_architecture(&ok_doc, &opts_with_na())?;
    assert!(!rep_ok
        .findings
        .iter()
        .any(|f| f.rule_id == "SEC-SSM-RUNTIME-DECRYPT-001"));

    Ok(())
}

#[test]
fn iam_wildcard_respects_non_resource_scoped_actions_and_narrows_only_with_evidence() -> TestResult
{
    // 1. Non-resource-scoped actions with Resource: "*" -> PASS!
    let valid_star = parse_yaml(
        r#"
schema_version: 1
meta: { id: "iam_non_res", title: "Non-resource-scoped IAM" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "role_readonly"
          label: "ReadOnly Role"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "iam", kind: "service", slug: "aws-identity-and-access-management" }
          metadata:
            policy:
              Statement:
                - Effect: "Allow"
                  Action: ["ec2:DescribeInstances", "bedrock:ListFoundationModels", "sts:GetCallerIdentity"]
                  Resource: "*"
"#,
    )?;
    let rep_valid = review_architecture(&valid_star, &opts_with_na())?;
    assert!(!rep_valid
        .findings
        .iter()
        .any(|f| f.rule_id == "SEC-IAM-WILDCARD-001"));

    // 2. bedrock:* WITHOUT narrowing evidence -> Open, autofix_available=false (never blindly rewrites to InvokeModel!)
    let no_evidence = parse_yaml(
        r#"
schema_version: 1
meta: { id: "iam_no_ev", title: "Broad Bedrock IAM" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "role_bedrock"
          label: "Bedrock Role"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "iam", kind: "service", slug: "aws-identity-and-access-management" }
          metadata:
            policy:
              Statement:
                - Effect: "Allow"
                  Action: "bedrock:*"
                  Resource: "*"
"#,
    )?;
    let rep_ne = review_architecture(&no_evidence, &ReviewOptions::default())?;
    let f_ne = rep_ne
        .findings
        .iter()
        .find(|f| f.rule_id == "SEC-IAM-WILDCARD-001")
        .ok_or("expected SEC-IAM-WILDCARD-001")?;
    assert_eq!(f_ne.status, FindingStatus::Open);
    assert!(!f_ne.autofix_available);
    assert!(
        propose_finding_autofix(&no_evidence, &f_ne.finding_id, &ReviewOptions::default()).is_err()
    );

    // 3. Mixed policy WITH narrowing_evidence -> narrows ONLY broad statement while preserving non-resource-scoped statement!
    let with_evidence = parse_yaml(
        r#"
schema_version: 1
meta: { id: "iam_with_ev", title: "Narrowable Bedrock IAM" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "role_bedrock"
          label: "Orchestrator Role"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "iam", kind: "service", slug: "aws-identity-and-access-management" }
          metadata:
            policy:
              Statement:
                - Sid: "ListModels"
                  Effect: "Allow"
                  Action: ["bedrock:ListFoundationModels"]
                  Resource: "*"
                - Sid: "InvokeBroad"
                  Effect: "Allow"
                  Action: ["bedrock:*"]
                  Resource: "*"
            narrowing_evidence:
              actions: ["bedrock:Converse"]
              resources: ["arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-3-sonnet-20240229-v1:0"]
"#,
    )?;
    let patched = preview_cas_revalidate_rereview(
        &with_evidence,
        "SEC-IAM-WILDCARD-001",
        &ReviewOptions::default(),
    )?;
    let role = &patched.pages[0].topology.nodes[0];
    let stmts = role
        .metadata
        .get("policy")
        .and_then(|p| p.get("Statement"))
        .and_then(|s| s.as_array())
        .ok_or("expected Statement array")?;
    assert_eq!(stmts.len(), 2);
    // Statement 0 preserved untouched
    assert_eq!(
        stmts[0].get("Action"),
        Some(&serde_json::json!(["bedrock:ListFoundationModels"]))
    );
    assert_eq!(stmts[0].get("Resource"), Some(&serde_json::json!("*")));
    // Statement 1 narrowed to exact evidenced Converse action & model ARN
    assert_eq!(
        stmts[1].get("Action"),
        Some(&serde_json::json!(["bedrock:Converse"]))
    );
    assert_eq!(
        stmts[1].get("Resource"),
        Some(&serde_json::json!([
            "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-3-sonnet-20240229-v1:0"
        ]))
    );

    Ok(())
}

#[test]
fn flat_iam_principal_wildcard_narrows_with_evidence_and_eventbridge_preserves_retry_policy(
) -> TestResult {
    // 1. Flat IAM metadata (no `policy` wrapper) with `principal: "*"` -> narrows principal too
    let flat_iam = parse_yaml(
        r#"
schema_version: 1
meta: { id: "iam_flat", title: "Flat IAM Principal" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "role_flat"
          label: "Flat Trust Role"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "iam", kind: "service", slug: "aws-identity-and-access-management" }
          metadata:
            actions: ["lambda:InvokeFunction"]
            resources: ["arn:aws:lambda:us-east-1:111122223333:function:orch"]
            principal: "*"
            narrowing_evidence:
              actions: ["lambda:InvokeFunction"]
              resources: ["arn:aws:lambda:us-east-1:111122223333:function:orch"]
              principal: { Service: "events.amazonaws.com" }
"#,
    )?;
    let patched_iam = preview_cas_revalidate_rereview(
        &flat_iam,
        "SEC-IAM-WILDCARD-001",
        &ReviewOptions::default(),
    )?;
    let role = &patched_iam.pages[0].topology.nodes[0];
    assert_eq!(
        role.metadata.get("principal"),
        Some(&serde_json::json!({ "Service": "events.amazonaws.com" }))
    );

    // 2. EventBridge with `dlq_arn` already present (missing `retry_policy`) -> autofix adds `retry_policy` without failing
    let eb_dlq_only = parse_yaml(
        r#"
schema_version: 1
meta: { id: "eb_dlq_only", title: "EB DLQ Only" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "eb_rule"
          label: "Alarm Rule"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eb", kind: "service", slug: "amazon-eventbridge" }
          iac: { resource_type: "aws_cloudwatch_event_rule" }
          metadata:
            target_id: "fn_target"
            dlq_arn: "arn:aws:sqs:us-east-1:111122223333:eb-dlq"
        - id: "fn_target"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", dlq_arn: "arn:aws:sqs:us-east-1:111122223333:lambda-dlq" }
"#,
    )?;
    let patched_eb_dlq = preview_cas_revalidate_rereview(
        &eb_dlq_only,
        "REL-EVENTBRIDGE-DELIVERY-001",
        &ReviewOptions::default(),
    )?;
    let rule1 = &patched_eb_dlq.pages[0].topology.nodes[0];
    assert_eq!(
        rule1.metadata.get("dlq_arn"),
        Some(&serde_json::json!(
            "arn:aws:sqs:us-east-1:111122223333:eb-dlq"
        ))
    );
    assert!(rule1.metadata.contains_key("retry_policy"));

    // 3. EventBridge with custom `maximum_retry_attempts: 5` and missing DLQ -> attaches selected DLQ WITHOUT clobbering `maximum_retry_attempts: 5`
    let eb_retry_keep = parse_yaml(
        r#"
schema_version: 1
meta: { id: "eb_retry_keep", title: "EB Keep Retry" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "eb_rule"
          label: "Alarm Rule"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "eb", kind: "service", slug: "amazon-eventbridge" }
          iac: { resource_type: "aws_cloudwatch_event_rule" }
          metadata:
            target_id: "fn_target"
            maximum_retry_attempts: 5
            selected_delivery_dlq_id: "eb_dlq"
        - id: "fn_target"
          label: "Orchestrator"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda" }
          metadata: { invocation_type: "async", dlq_arn: "arn:aws:sqs:us-east-1:111122223333:lambda-dlq" }
        - id: "eb_dlq"
          label: "EB Delivery DLQ"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "sqs", kind: "service", slug: "amazon-simple-queue-service" }
          metadata: { encrypted: true }
"#,
    )?;
    let patched_eb_keep = preview_cas_revalidate_rereview(
        &eb_retry_keep,
        "REL-EVENTBRIDGE-DELIVERY-001",
        &ReviewOptions::default(),
    )?;
    let rule2 = &patched_eb_keep.pages[0].topology.nodes[0];
    assert_eq!(
        rule2.metadata.get("maximum_retry_attempts"),
        Some(&serde_json::json!(5))
    );
    assert!(
        !rule2.metadata.contains_key("retry_policy"),
        "existing maximum_retry_attempts: 5 must not be clobbered with retry_policy"
    );

    Ok(())
}
