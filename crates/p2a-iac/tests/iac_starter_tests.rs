//! Starter IaC integration tests for Wave U2 (`u2-iac-starter`):
//! - 45+ catalog-to-Terraform slug mappings
//! - VPC networking starter (`network.tf`), edge-driven SG & least-privilege IAM (`security.tf`),
//!   deduplication against `hcl_emit.rs`, and 0-error `validate_hcl_files`
//! - CloudFormation YAML generation & `import_cloudformation_template` round-trip
//! - AWS CDK TypeScript 5-file bundle generation

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_iac::{
    generate_iac_bundle, generate_iac_bundle_with_overrides, generate_terraform_bundle,
    import_cloudformation_template, infer_terraform_resource_by_slug, validate_hcl_files,
    HclSeverity, IacEmitOverrides, IacTargetFormat,
};
use p2a_schema::parse_yaml;
use p2a_validator::ValidatorOptions;

const MULTI_TIER_STACK_YAML: &str = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: u2_starter_stack
  title: Multi-Tier AWS Starter Architecture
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
        - id: vpc_main
          kind: vpc
          label: Production VPC
          parent: aws_cloud
        - id: pub_sub
          kind: public_subnet
          label: Public Subnet A
          parent: vpc_main
        - id: priv_sub
          kind: private_subnet
          label: Private Subnet A
          parent: vpc_main
      nodes:
        - id: users
          kind: actor
          label: Users
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:users", kind: resource, slug: "users" }
        - id: alb
          kind: service
          label: Public ALB
          parent: pub_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:elastic-load-balancing-application-load-balancer", kind: resource, slug: "elastic-load-balancing-application-load-balancer" }
        - id: ecs_api
          kind: service
          label: ECS API Service
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-service", kind: service, slug: "amazon-elastic-container-service" }
        - id: lambda_worker
          kind: service
          label: Async Lambda Worker
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: service, slug: "aws-lambda" }
        - id: rds_db
          kind: database
          label: Orders Postgres RDS
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: service, slug: "amazon-rds" }
        - id: redis_cache
          kind: database
          label: Session ElastiCache Redis
          parent: priv_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-elasticache", kind: service, slug: "amazon-elasticache" }
        - id: ddb_table
          kind: database
          label: Orders DynamoDB
          parent: aws_cloud
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-dynamodb", kind: service, slug: "amazon-dynamodb" }
        - id: s3_artifacts
          kind: service
          label: Artifacts S3
          parent: aws_cloud
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: service, slug: "amazon-simple-storage-service" }
        - id: sqs_jobs
          kind: queue
          label: Jobs SQS
          parent: aws_cloud
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-simple-queue-service", kind: service, slug: "amazon-simple-queue-service" }
      edges:
        - id: e_users_alb
          from: users
          to: alb
          direction: one_way
          relation: traffic
        - id: e_alb_ecs
          from: alb
          to: ecs_api
          direction: one_way
          relation: traffic
        - id: e_ecs_rds
          from: ecs_api
          to: rds_db
          direction: one_way
          relation: data_write
        - id: e_ecs_redis
          from: ecs_api
          to: redis_cache
          direction: one_way
          relation: data_read
        - id: e_ecs_ddb
          from: ecs_api
          to: ddb_table
          direction: one_way
          relation: data_write
        - id: e_lambda_s3
          from: lambda_worker
          to: s3_artifacts
          direction: one_way
          relation: data_write
        - id: e_lambda_sqs
          from: lambda_worker
          to: sqs_jobs
          direction: one_way
          relation: event_trigger
"#;

#[test]
fn infer_terraform_resource_covers_at_least_45_aws_services() {
    let cases = [
        ("aws-appsync", "aws_appsync_graphql_api"),
        ("amazon-cognito", "aws_cognito_user_pool"),
        ("aws-amplify", "aws_amplify_app"),
        ("aws-codebuild", "aws_codebuild_project"),
        ("amazon-opensearch-service", "aws_opensearch_domain"),
        ("amazon-neptune", "aws_neptune_cluster"),
        ("aws-config", "aws_config_configuration_recorder"),
        ("aws-cloudtrail", "aws_cloudtrail"),
        ("aws-msk", "aws_msk_cluster"),
        ("amazon-redshift", "aws_redshift_cluster"),
        ("aws-batch", "aws_batch_compute_environment"),
        ("aws-backup", "aws_backup_vault"),
        ("amazon-elastic-container-registry", "aws_ecr_repository"),
        ("amazon-elastic-container-service", "aws_ecs_cluster"),
        ("amazon-ecs-service", "aws_ecs_service"),
        ("aws-fargate", "aws_ecs_task_definition"),
        ("aws-ssm", "aws_ssm_parameter"),
        ("amazon-cloudwatch-alarm", "aws_cloudwatch_metric_alarm"),
        ("amazon-cloudwatch", "aws_cloudwatch_log_group"),
        ("amazon-cloudfront", "aws_cloudfront_distribution"),
        ("elastic-load-balancing", "aws_lb"),
        ("amazon-api-gateway", "aws_apigatewayv2_api"),
        ("amazon-aurora", "aws_rds_cluster"),
        ("amazon-rds", "aws_db_instance"),
        ("amazon-elasticache", "aws_elasticache_replication_group"),
        ("amazon-vpc-internet-gateway", "aws_internet_gateway"),
        ("amazon-vpc-nat-gateway", "aws_nat_gateway"),
        ("amazon-vpc-endpoints", "aws_vpc_endpoint"),
        ("amazon-virtual-private-cloud", "aws_vpc"),
        ("aws-identity-and-access-management", "aws_iam_role"),
        ("amazon-simple-storage-service", "aws_s3_bucket"),
        ("amazon-dynamodb", "aws_dynamodb_table"),
        ("amazon-simple-queue-service", "aws_sqs_queue"),
        ("amazon-simple-notification-service", "aws_sns_topic"),
        ("aws-lambda", "aws_lambda_function"),
        ("amazon-elastic-kubernetes-service", "aws_eks_cluster"),
        ("amazon-ec2", "aws_instance"),
        ("amazon-route-53", "aws_route53_zone"),
        ("aws-waf", "aws_wafv2_web_acl"),
        ("amazon-eventbridge", "aws_cloudwatch_event_bus"),
        ("aws-step-functions", "aws_sfn_state_machine"),
        ("aws-key-management-service", "aws_kms_key"),
        ("aws-secrets-manager", "aws_secretsmanager_secret"),
        (
            "amazon-kinesis-firehose",
            "aws_kinesis_firehose_delivery_stream",
        ),
        ("amazon-kinesis", "aws_kinesis_stream"),
        ("amazon-efs", "aws_efs_file_system"),
        ("amazon-athena", "aws_athena_workgroup"),
        ("aws-glue", "aws_glue_catalog_database"),
        ("amazon-documentdb", "aws_docdb_cluster"),
        ("aws-cost-and-usage-report", "aws_cur_report_definition"),
        ("aws-codepipeline", "aws_codepipeline"),
        ("amazon-ebs", "aws_ebs_volume"),
        ("amazon-fsx", "aws_fsx_lustre_file_system"),
        ("amazon-ses", "aws_ses_domain_identity"),
        ("aws-acm", "aws_acm_certificate"),
        ("aws-shield", "aws_shield_protection"),
        ("amazon-guardduty", "aws_guardduty_detector"),
        ("aws-x-ray", "aws_xray_sampling_rule"),
        ("aws-transit-gateway", "aws_ec2_transit_gateway"),
        ("amazon-sagemaker", "aws_sagemaker_notebook_instance"),
    ];

    let mut distinct_tf_types = BTreeSet::new();
    for (slug, expected) in cases {
        let actual = infer_terraform_resource_by_slug(slug);
        assert_eq!(actual, Some(expected), "slug '{slug}' mapped unexpectedly");
        distinct_tf_types.insert(expected);
    }
    assert!(
        distinct_tf_types.len() >= 45,
        "expected >= 45 distinct Terraform resource types, got {}",
        distinct_tf_types.len()
    );
}

#[test]
fn terraform_starter_emits_valid_vpc_sg_and_least_privilege_iam_with_zero_wildcards() {
    let doc = parse_yaml(MULTI_TIER_STACK_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let b1 = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let b2 = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(b1, b2);

    let net_tf = b1
        .files
        .get("network.tf")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(net_tf.contains("resource \"aws_internet_gateway\""));
    assert!(net_tf.contains("resource \"aws_route_table\""));
    assert!(net_tf.contains("resource \"aws_route\""));
    assert!(net_tf.contains("resource \"aws_route_table_association\""));
    assert!(net_tf.contains("10.0.1.0/24"));
    assert!(net_tf.contains("10.0.2.0/24"));

    let sec_tf = b1
        .files
        .get("security.tf")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(sec_tf.contains("resource \"aws_security_group\""));
    assert!(sec_tf.contains("resource \"aws_security_group_rule\""));
    assert!(sec_tf.contains("from_port                = 8080"));
    assert!(sec_tf.contains("from_port                = 5432"));
    assert!(sec_tf.contains("from_port                = 6379"));
    assert!(sec_tf.contains("resource \"aws_iam_role\""));
    assert!(sec_tf.contains("resource \"aws_iam_policy\""));
    assert!(sec_tf.contains("dynamodb:GetItem"));
    assert!(sec_tf.contains("dynamodb:PutItem"));
    assert!(sec_tf.contains("s3:GetObject"));
    assert!(sec_tf.contains("sqs:SendMessage"));
    assert!(
        !sec_tf.contains('*'),
        "security.tf must not contain any '*' wildcard:\n{sec_tf}"
    );

    let report = validate_hcl_files(&b1.files);
    assert!(
        report.valid && report.error_count() == 0,
        "generated Terraform starter failed validate_hcl_files: {:?}",
        report.diagnostics
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.severity == HclSeverity::Warning || d.severity == HclSeverity::Error),
        "expected 0 diagnostics (no IAC_PUBLIC_INGRESS / IAC_IAM_WILDCARD / IAC_DUPLICATE_RESOURCE): {:?}",
        report.diagnostics
    );
}

#[test]
fn terraform_starter_deduplicates_explicit_igw_sg_and_iam_role_resources() {
    let yaml_with_explicit_sec_net = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: dedup_stack
  title: Dedup Test Stack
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
        - id: vpc_main
          kind: vpc
          label: VPC Main
          parent: aws_cloud
        - id: pub_sub
          kind: public_subnet
          label: Public Subnet
          parent: vpc_main
        - id: priv_sub
          kind: private_subnet
          label: Private Subnet
          parent: vpc_main
        - id: sg_app
          kind: security_group
          label: App SG
          parent: priv_sub
      nodes:
        - id: igw
          kind: service
          label: Explicit IGW
          parent: vpc_main
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:amazon-vpc-internet-gateway", kind: resource, slug: "amazon-vpc-internet-gateway" }
        - id: alb
          kind: service
          label: Public ALB
          parent: pub_sub
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:elastic-load-balancing-application-load-balancer", kind: resource, slug: "elastic-load-balancing-application-load-balancer" }
        - id: ecs_app
          kind: service
          label: ECS Service
          parent: sg_app
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-service", kind: service, slug: "amazon-elastic-container-service" }
        - id: app_role
          kind: service
          label: Explicit IAM Role
          parent: aws_cloud
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-identity-and-access-management", kind: service, slug: "aws-identity-and-access-management" }
        - id: s3_data
          kind: service
          label: Data Bucket
          parent: aws_cloud
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: service, slug: "amazon-simple-storage-service" }
      edges:
        - id: e1
          from: alb
          to: ecs_app
          direction: one_way
          relation: traffic
        - id: e2
          from: ecs_app
          to: app_role
          direction: one_way
          relation: auth
        - id: e3
          from: ecs_app
          to: s3_data
          direction: one_way
          relation: data_write
"#;

    let doc = parse_yaml(yaml_with_explicit_sec_net)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let bundle = generate_terraform_bundle(&doc, &registry, None, ValidatorOptions::default())
        .ok()
        .unwrap_or_else(|| unreachable!());

    let net_tf = bundle
        .files
        .get("network.tf")
        .map(String::as_str)
        .unwrap_or_default();
    // Should reuse explicit `aws_internet_gateway.igw` instead of emitting a second IGW.
    assert!(!net_tf.contains("resource \"aws_internet_gateway\""));
    assert!(net_tf.contains("gateway_id             = aws_internet_gateway.igw.id"));

    let sec_tf = bundle
        .files
        .get("security.tf")
        .map(String::as_str)
        .unwrap_or_default();
    // Should reuse `aws_security_group.sg_app` and `aws_iam_role.app_role`.
    assert!(sec_tf.contains("security_group_id        = aws_security_group.sg_app.id"));
    assert!(sec_tf.contains("role       = aws_iam_role.app_role.name"));

    let report = validate_hcl_files(&bundle.files);
    assert!(
        report.valid,
        "deduplicated bundle failed validate_hcl_files: {:?}",
        report.diagnostics
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "IAC_DUPLICATE_RESOURCE"),
        "duplicate resource detected: {:?}",
        report.diagnostics
    );
}

#[test]
fn cloudformation_starter_round_trips_cleanly_through_import_cloudformation_template() {
    let doc = parse_yaml(MULTI_TIER_STACK_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let cfn1 = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let cfn2 = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(cfn1, cfn2);
    assert!(cfn1.requires_approval);

    let yaml = cfn1
        .files
        .get("template.yaml")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(yaml.contains("AWSTemplateFormatVersion"));
    assert!(yaml.contains("2010-09-09"));
    assert!(yaml.contains("Parameters:"));
    assert!(yaml.contains("Resources:"));
    assert!(yaml.contains("Outputs:"));
    assert!(yaml.contains("DependsOn:"));
    assert!(!yaml.contains("\"*\""));

    let imported_res = import_cloudformation_template("starter-rt", yaml);
    assert!(
        imported_res.is_ok(),
        "CFN round-trip failed: {:?}",
        imported_res.err()
    );
    let imported = imported_res.ok().unwrap_or_else(|| unreachable!());
    assert!(imported.requires_approval);
    assert!(
        imported.mapped_count >= 10,
        "expected >= 10 mapped CFN resources on round-trip, got {}",
        imported.mapped_count
    );
    assert!(!imported.document.pages[0].topology.nodes.is_empty());
    assert!(!imported.document.pages[0].topology.edges.is_empty());
}

#[test]
fn cdk_typescript_starter_emits_all_five_deterministic_files_without_wildcards() {
    let doc = parse_yaml(MULTI_TIER_STACK_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let cdk1 = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CdkTypeScript,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let cdk2 = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CdkTypeScript,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(cdk1, cdk2);
    assert!(cdk1.requires_approval);
    assert_eq!(cdk1.files.len(), 5);

    let cdk_json = cdk1
        .files
        .get("cdk.json")
        .map(String::as_str)
        .unwrap_or_default();
    let pkg = cdk1
        .files
        .get("package.json")
        .map(String::as_str)
        .unwrap_or_default();
    let tsconfig = cdk1
        .files
        .get("tsconfig.json")
        .map(String::as_str)
        .unwrap_or_default();
    let app_ts = cdk1
        .files
        .get("bin/app.ts")
        .map(String::as_str)
        .unwrap_or_default();
    let stack_ts = cdk1
        .files
        .get("lib/architecture-stack.ts")
        .map(String::as_str)
        .unwrap_or_default();

    let cdk_json_val: serde_json::Value = serde_json::from_str(cdk_json)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        cdk_json_val["app"],
        "npx ts-node --prefer-ts-exts bin/app.ts"
    );
    assert!(serde_json::from_str::<serde_json::Value>(pkg).is_ok());
    assert!(pkg.contains("aws-cdk-lib"));
    assert!(serde_json::from_str::<serde_json::Value>(tsconfig).is_ok());
    assert!(app_ts.contains("import * as cdk from 'aws-cdk-lib';"));
    assert!(stack_ts.contains("import * as cdk from 'aws-cdk-lib';"));
    assert!(stack_ts.contains("new ec2.Vpc("));
    assert!(stack_ts.contains("natGateways: 2"));
    assert!(cdk1
        .warnings
        .iter()
        .any(|w| w.code == "IAC_CDK_SINGLE_AZ_PROMOTED_HA"));
    assert!(stack_ts.contains("addIngressRule("));
    assert!(stack_ts.contains("new iam.PolicyStatement("));
    assert!(!stack_ts.contains("'*'"));
    assert!(!stack_ts.contains("\"*\""));
}

#[test]
fn iac_emit_overrides_preserve_baseline_when_empty_and_emit_default_tags_when_set() {
    let catalog = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc = parse_yaml(MULTI_TIER_STACK_YAML)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let baseline = generate_iac_bundle(
        &doc,
        &catalog,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let empty_ov_out = generate_iac_bundle_with_overrides(
        &doc,
        &catalog,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
        Some(&IacEmitOverrides::default()),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(baseline, empty_ov_out);

    let mut extra_tags = BTreeMap::new();
    extra_tags.insert("Owner".to_string(), "platform".to_string());
    let overrides = IacEmitOverrides {
        project_name: Some("orders-prod".to_string()),
        region: Some("ap-southeast-1".to_string()),
        environment: Some("production".to_string()),
        provider_version: Some("~> 5.80".to_string()),
        include_default_tags: true,
        extra_tags,
    };
    let customized = generate_iac_bundle_with_overrides(
        &doc,
        &catalog,
        None,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
        Some(&overrides),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());
    let providers_tf = customized
        .files
        .get("providers.tf")
        .map(String::as_str)
        .unwrap_or("");
    let variables_tf = customized
        .files
        .get("variables.tf")
        .map(String::as_str)
        .unwrap_or("");
    assert!(providers_tf.contains("version = \"~> 5.80\""));
    assert!(providers_tf.contains("default_tags {"));
    assert!(providers_tf.contains("Project     = var.project_name"));
    assert!(providers_tf.contains("Environment = var.environment"));
    assert!(providers_tf.contains("owner = \"platform\""));
    assert!(variables_tf.contains("default = \"ap-southeast-1\""));
    assert!(variables_tf.contains("default = \"orders-prod\""));
    assert!(variables_tf.contains("variable \"environment\""));
    assert!(variables_tf.contains("default = \"production\""));
    let report = validate_hcl_files(&customized.files);
    assert!(report.valid, "diagnostics: {:?}", report.diagnostics);
}
