//! Bounded serverless IaC emit/import subset tests (`EXT-C` Slice C1 & C2).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_iac::{
    generate_iac_bundle, generate_terraform_bundle, import_cloudformation_template,
    import_terraform_hcl, infer_terraform_resource_by_slug, validate_hcl_files, IacError,
    IacTargetFormat,
};
use p2a_schema::parse_yaml;
use p2a_validator::ValidatorOptions;

const SERVERLESS_REMEDIATION_YAML: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

const EXPLICIT_SERVERLESS_YAML: &str = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: explicit_serverless_stack
  title: Explicit Serverless Subset
  default_region: us-east-1
pages:
  - id: page_main
    name: Main
    direction: LR
    profiles: [aws]
    topology:
      containers:
        - id: aws_cloud
          kind: aws_cloud
          label: AWS Cloud
        - id: region_us_east_1
          kind: region
          label: US East 1
          parent: aws_cloud
          aws_ref:
            region: us-east-1
            source: manual
      nodes:
        - id: domain_bus
          kind: service
          label: Domain EventBus
          subtitle: Custom event bus
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-eventbridge", kind: service, slug: "amazon-eventbridge" }
        - id: alarm_rule
          kind: service
          label: EventBridge Rule
          subtitle: Alarm state rule
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-eventbridge", kind: service, slug: "amazon-eventbridge" }
          metadata:
            event_bus_name: custom-ops-bus
            maximum_event_age_in_seconds: 3600
            maximum_retry_attempts: 2
            dlq_arn: "arn:aws:sqs:us-east-1:123456789012:eb-dlq"
            event_pattern:
              source: ["aws.cloudwatch"]
              detail-type: ["CloudWatch Alarm State Change"]
              detail:
                state:
                  value: ["ALARM"]
        - id: worker_lambda
          kind: service
          label: Worker Lambda
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: service, slug: "aws-lambda" }
        - id: worker_logs
          kind: service
          label: Worker Log Group
          subtitle: /aws/lambda/worker
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:amazon-cloudwatch", kind: service, slug: "amazon-cloudwatch" }
          metadata:
            retention_in_days: 90
            kms_key_id: "arn:aws:kms:us-east-1:123456789012:key/logs-cmk-1"
        - id: worker_alarm
          kind: service
          label: Worker Error Alarm
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:amazon-cloudwatch", kind: service, slug: "amazon-cloudwatch" }
          metadata:
            metric_name: Errors
            namespace: AWS/Lambda
            statistic: Sum
            period: 60
            evaluation_periods: 1
            threshold: 1
            comparison_operator: GreaterThanOrEqualToThreshold
            treat_missing_data: notBreaching
        - id: cfg_string
          kind: service
          label: Config Endpoint Parameter
          subtitle: String
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:aws-systems-manager", kind: service, slug: "aws-systems-manager" }
          metadata:
            parameter_type: String
            name: "/app/config/endpoint"
        - id: cfg_list
          kind: service
          label: Allowlist Parameter
          subtitle: StringList
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:aws-systems-manager", kind: service, slug: "aws-systems-manager" }
          metadata:
            parameter_type: StringList
            name: "/app/config/allowlist"
        - id: cfg_secret
          kind: service
          label: Token Parameter
          subtitle: SecureString
          parent: region_us_east_1
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:management-tools:aws-systems-manager", kind: service, slug: "aws-systems-manager" }
          metadata:
            parameter_type: SecureString
            name: "/app/secrets/github_token"
            key_id: "arn:aws:kms:us-east-1:123456789012:key/ssm-cmk-1"
        - id: bedrock_api
          kind: service
          label: Bedrock Converse API
          subtitle: Streaming ConverseStream
          parent: region_us_east_1
          icon_ref: { namespace: "aws-bedrock", icon_id: "bedrock-converse" }
          metadata:
            inference_profile_arn: "arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-3-5-sonnet"
      edges:
        - id: e_rule_lambda
          from: alarm_rule
          to: worker_lambda
          label: Trigger Worker
          direction: one_way
          relation: event_trigger
        - id: e_lambda_logs
          from: worker_lambda
          to: worker_logs
          label: Write Logs
          direction: one_way
          relation: monitoring
        - id: e_lambda_alarm
          from: worker_lambda
          to: worker_alarm
          label: Error Metric
          direction: one_way
          relation: monitoring
        - id: e_lambda_secret
          from: worker_lambda
          to: cfg_secret
          label: GetParameter
          direction: one_way
          relation: data_read
        - id: e_lambda_bedrock
          from: worker_lambda
          to: bedrock_api
          label: ConverseStream
          description: "Invoke Bedrock Converse and ConverseStream for remediation patch"
          direction: one_way
          relation: traffic
"#;

#[test]
fn serverless_slugs_distinguish_eventbridge_bus_vs_rule_and_lambda_permission() {
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-eventbridge"),
        Some("aws_cloudwatch_event_bus")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("eventbridge-rule"),
        Some("aws_cloudwatch_event_rule")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("lambda-permission"),
        Some("aws_lambda_permission")
    );
}

#[test]
fn terraform_emits_all_six_serverless_components_with_bounded_evidence_and_valid_hcl() {
    let doc = parse_yaml(EXPLICIT_SERVERLESS_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    let main_tf = bundle
        .files
        .get("main.tf")
        .map(String::as_str)
        .unwrap_or("");
    let vars_tf = bundle
        .files
        .get("variables.tf")
        .map(String::as_str)
        .unwrap_or("");
    let sec_tf = bundle
        .files
        .get("security.tf")
        .map(String::as_str)
        .unwrap_or("");

    // 1. EventBus vs EventBridge Rule/Target distinction
    assert!(main_tf.contains("resource \"aws_cloudwatch_event_bus\" \"domain_bus\""));
    assert!(main_tf.contains("resource \"aws_cloudwatch_event_rule\" \"alarm_rule\""));
    assert!(main_tf.contains("event_bus_name = \"custom-ops-bus\""));
    assert!(main_tf
        .contains("resource \"aws_cloudwatch_event_target\" \"alarm_rule_to_worker_lambda\""));
    assert!(main_tf.contains("maximum_event_age_in_seconds = 3600"));
    assert!(main_tf.contains("maximum_retry_attempts       = 2"));
    assert!(main_tf.contains("arn = \"arn:aws:sqs:us-east-1:123456789012:eb-dlq\""));

    // 2. Lambda Metric Alarm preserves input fields & function identity
    assert!(main_tf.contains("resource \"aws_cloudwatch_metric_alarm\" \"worker_alarm\""));
    assert!(main_tf.contains("metric_name = \"Errors\""));
    assert!(main_tf.contains("namespace = \"AWS/Lambda\""));
    assert!(main_tf.contains("statistic = \"Sum\""));
    assert!(main_tf.contains("period = 60"));
    assert!(main_tf.contains("threshold = 1"));
    assert!(main_tf.contains("treat_missing_data = \"notBreaching\""));
    assert!(main_tf.contains("FunctionName = aws_lambda_function.worker_lambda.function_name"));

    // 3. Log Group preserves explicit name, retention (90, never shortened to 30!), and KMS
    assert!(main_tf.contains("resource \"aws_cloudwatch_log_group\" \"worker_logs\""));
    assert!(main_tf.contains("name = \"/aws/lambda/worker\""));
    assert!(main_tf.contains("retention_in_days = 90"));
    assert!(!main_tf.contains("retention_in_days = 30"));
    assert!(main_tf.contains("kms_key_id = \"arn:aws:kms:us-east-1:123456789012:key/logs-cmk-1\""));

    // 4 & 5. SSM Parameter String / StringList / SecureString
    assert!(main_tf.contains("resource \"aws_ssm_parameter\" \"cfg_string\""));
    assert!(main_tf.contains("type  = \"String\""));
    assert!(main_tf.contains("resource \"aws_ssm_parameter\" \"cfg_list\""));
    assert!(main_tf.contains("type  = \"StringList\""));
    assert!(main_tf.contains("resource \"aws_ssm_parameter\" \"cfg_secret\""));
    assert!(main_tf.contains("type  = \"SecureString\""));
    assert!(main_tf.contains("key_id = \"arn:aws:kms:us-east-1:123456789012:key/ssm-cmk-1\""));
    assert!(main_tf.contains("value = var.cfg_secret_value"));
    assert!(vars_tf.contains("variable \"cfg_secret_value\""));
    assert!(vars_tf.contains("sensitive   = true"));
    assert!(bundle
        .warnings
        .iter()
        .any(|w| w.code == "IAC_TF_SSM_SECURESTRING_STATE_RISK"));

    // 6. Resource-based aws_lambda_permission separate from Bedrock execution-role IAM
    assert!(
        sec_tf.contains("resource \"aws_lambda_permission\" \"alarm_rule_invoke_worker_lambda\"")
    );
    assert!(sec_tf.contains("principal     = \"events.amazonaws.com\""));
    assert!(sec_tf.contains("action        = \"lambda:InvokeFunction\""));
    assert!(sec_tf.contains("source_arn    = aws_cloudwatch_event_rule.alarm_rule.arn"));
    assert!(sec_tf.contains("\"bedrock:InvokeModel\""));
    assert!(sec_tf.contains("\"bedrock:InvokeModelWithResponseStream\""));
    assert!(sec_tf.contains(
        "arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-3-5-sonnet"
    ));
    assert!(sec_tf.contains("kms:Decrypt"));
    assert!(!sec_tf.contains('*'));

    // Generated HCL passes offline static validation cleanly
    let report = validate_hcl_files(&bundle.files);
    assert!(report.valid, "HCL diagnostics: {:?}", report.diagnostics);
}

#[test]
fn serverless_remediation_golden_never_fabricates_alarm_numbers_retention_or_bedrock_arns() {
    let doc = parse_yaml(SERVERLESS_REMEDIATION_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let tf = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    let main_tf = tf.files.get("main.tf").map(String::as_str).unwrap_or("");
    let sec_tf = tf
        .files
        .get("security.tf")
        .map(String::as_str)
        .unwrap_or("");

    // Alarm and Rule distinguished accurately from catalog_ref amazon-cloudwatch / amazon-eventbridge
    assert!(main_tf.contains("resource \"aws_cloudwatch_metric_alarm\" \"cloudwatch_alarm\""));
    assert!(main_tf.contains("resource \"aws_cloudwatch_event_rule\" \"eventbridge_rule\""));
    assert!(main_tf.contains("resource \"aws_cloudwatch_log_group\" \"log_group_demo\""));
    assert!(main_tf.contains("resource \"aws_cloudwatch_log_group\" \"log_group_orchestrator\""));
    assert!(main_tf.contains("name = \"/aws/lambda/demo\""));
    assert!(main_tf.contains("name = \"/aws/lambda/orchestrator\""));

    // Must NOT fabricate threshold/period/retention numbers when omitted in fixture
    assert!(!main_tf.contains("retention_in_days = 30"));
    assert!(!main_tf.contains("threshold = "));
    assert!(tf
        .warnings
        .iter()
        .any(|w| w.code == "IAC_MISSING_ALARM_CONFIG"));
    assert!(tf
        .warnings
        .iter()
        .any(|w| w.code == "IAC_LOG_RETENTION_UNSPECIFIED"));
    assert!(tf
        .warnings
        .iter()
        .any(|w| w.code == "IAC_IAM_EVIDENCE_INCOMPLETE"));

    // Bedrock Converse API emits typed placeholder instead of inventing ARN or '*'
    assert!(sec_tf.contains("<attach-bedrock-model-or-inference-profile-arn>"));
    assert!(sec_tf.contains("bedrock:InvokeModel"));
    assert!(!sec_tf.contains('*'));

    // Does NOT fabricate custom model resource for Bedrock API node
    assert!(!main_tf.contains("aws_bedrock_custom_model"));

    let report = validate_hcl_files(&tf.files);
    assert!(report.valid, "HCL diagnostics: {:?}", report.diagnostics);
}

#[test]
fn cloudformation_emits_serverless_subset_and_refuses_securestring_downgrade() {
    let doc = parse_yaml(EXPLICIT_SERVERLESS_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let cfn = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let yaml = cfn
        .files
        .get("template.yaml")
        .map(String::as_str)
        .unwrap_or("");

    // SecureString MUST NOT be created via AWS::SSM::Parameter or downgraded to String or Lambda custom resource
    assert!(cfn
        .warnings
        .iter()
        .any(|w| w.code == "IAC_CFN_SECURESTRING_UNSUPPORTED" && w.element_id == "cfg_secret"));
    assert!(cfn.unmapped_ids.contains(&"cfg_secret".to_string()));
    assert!(!yaml.contains("/app/secrets/github_token"));
    assert!(!yaml.contains("AWS::CloudFormation::CustomResource"));
    assert!(!yaml.contains("Type: SecureString"));

    // String & StringList ARE emitted cleanly
    assert!(yaml.contains("/app/config/endpoint"));
    assert!(yaml.contains("Type: StringList"));

    // EventBridge Rule + Targets, Alarm, LogGroup, Lambda Permission, Bedrock IAM Policy
    assert!(yaml.contains("Type: AWS::Events::EventBus"));
    assert!(yaml.contains("Type: AWS::Events::Rule"));
    assert!(yaml.contains("MaximumRetryAttempts: 2"));
    assert!(yaml.contains("DeadLetterConfig:"));
    assert!(yaml.contains("Type: AWS::CloudWatch::Alarm"));
    assert!(yaml.contains("TreatMissingData: notBreaching"));
    assert!(yaml.contains("Type: AWS::Logs::LogGroup"));
    assert!(yaml.contains("RetentionInDays: 90"));
    assert!(yaml.contains("Type: AWS::Lambda::Permission"));
    assert!(yaml.contains("Principal: events.amazonaws.com"));
    assert!(yaml.contains("bedrock:InvokeModelWithResponseStream"));

    // Round-trip CFN import preserves resources, opaque properties, and cross-resource edges
    let imported = import_cloudformation_template("serverless-cfn", yaml)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(imported.unknown_resources.is_empty());
    assert!(!imported.document.pages[0].topology.edges.is_empty());
}

#[test]
fn terraform_and_cfn_importers_round_trip_serverless_and_preserve_unknown_properties() {
    let mut tf_files = BTreeMap::new();
    tf_files.insert(
        "serverless.tf".to_string(),
        r#"
resource "aws_cloudwatch_event_rule" "alarm_rule" {
  name = "ops-alarm-rule"
}
resource "aws_cloudwatch_event_target" "to_orch" {
  rule      = aws_cloudwatch_event_rule.alarm_rule.name
  target_id = "orch"
  arn       = aws_lambda_function.orch.arn
  retry_policy {
    maximum_event_age_in_seconds = 1800
    maximum_retry_attempts       = 3
  }
  dead_letter_config {
    arn = "arn:aws:sqs:us-east-1:123456789012:dlq"
  }
}
resource "aws_lambda_function" "orch" {
  function_name = "orch"
}
resource "aws_lambda_permission" "eb_perm" {
  statement_id  = "AllowEB"
  action        = "lambda:InvokeFunction"
  function_name = aws_lambda_function.orch.function_name
  principal     = "events.amazonaws.com"
  source_arn    = aws_cloudwatch_event_rule.alarm_rule.arn
}
resource "aws_cloudwatch_log_group" "orch_logs" {
  name              = "/aws/lambda/orch"
  retention_in_days = 180
}
resource "aws_cloudwatch_metric_alarm" "orch_err" {
  alarm_name = "orch-errors"
  period     = 300
  threshold  = 5
}
resource "aws_ssm_parameter" "api_key" {
  name  = "/ops/api_key"
  type  = "SecureString"
  value = "plain-secret-literal"
}
"#
        .to_string(),
    );

    let tf_prev = import_terraform_hcl("serverless-tf", &tf_files);
    assert!(tf_prev.unknown_resources.is_empty());
    assert_eq!(tf_prev.mapped_count, 5);
    assert!(tf_prev
        .warnings
        .iter()
        .any(|w| w.code == "IAC_TF_SSM_SECURESTRING_STATE_RISK"));
    let dumped_tf = serde_json::to_string(&tf_prev.document).unwrap_or_default();
    assert!(!dumped_tf.contains("plain-secret-literal"));
    assert!(dumped_tf.contains("REDACTED_SSM_VALUE"));
    assert!(dumped_tf.contains("180"));
    assert!(dumped_tf.contains("lambda_permissions"));

    // CFN import with SecureString + extra custom property preserves opaque_properties & flags SecureString
    let cfn_raw = r#"
AWSTemplateFormatVersion: "2010-09-09"
Resources:
  BadSecretParam:
    Type: AWS::SSM::Parameter
    Properties:
      Name: /ops/token
      Type: SecureString
      Value: AKIAIOSFODNN7EXAMPLE
      CustomOrgTag: ops-team
"#;
    let cfn_prev = import_cloudformation_template("bad-cfn", cfn_raw)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(cfn_prev
        .warnings
        .iter()
        .any(|w| w.code == "IAC_CFN_SECURESTRING_UNSUPPORTED"));
    let dumped_cfn = serde_json::to_string(&cfn_prev.document).unwrap_or_default();
    assert!(!dumped_cfn.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(dumped_cfn.contains("opaque_properties"));
    assert!(dumped_cfn.contains("CustomOrgTag"));
}

#[test]
fn secret_sentinel_akia_never_leaks_into_generated_terraform_or_cloudformation() {
    let mut doc = parse_yaml(EXPLICIT_SERVERLESS_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Sentinel inside metadata blocks generation with IacError::SecretDetected
    if let Some(ssm) = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|n| n.id == "cfg_secret")
    {
        ssm.metadata.insert(
            "value".to_string(),
            serde_json::json!("AKIAIOSFODNN7EXAMPLE"),
        );
    }
    let err_tf = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default());
    assert!(matches!(err_tf, Err(IacError::SecretDetected { .. })));

    let err_cfn = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    );
    assert!(matches!(err_cfn, Err(IacError::SecretDetected { .. })));

    // 2. Sentinel inside a node label is redacted before emitting HCL / CFN
    let mut doc_label = parse_yaml(EXPLICIT_SERVERLESS_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    doc_label.pages[0].topology.nodes[0].label = "Bus AKIAIOSFODNN7EXAMPLE".to_string();

    let ok_tf = generate_terraform_bundle(&doc_label, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    for content in ok_tf.files.values() {
        assert!(!content.contains("AKIAIOSFODNN7EXAMPLE"));
    }

    let ok_cfn = generate_iac_bundle(
        &doc_label,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    for content in ok_cfn.files.values() {
        assert!(!content.contains("AKIAIOSFODNN7EXAMPLE"));
    }
}
