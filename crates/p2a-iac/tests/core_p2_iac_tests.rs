//! Contract tests for `CORE-P2-2`: Terraform `module`/`data`/`locals`/`variable` import & multi-page IaC.

use std::collections::BTreeMap;
use std::error::Error;

use p2a_catalog::CatalogRegistry;
use p2a_iac::{
    generate_iac_multipage_bundle, generate_iac_multipage_bundle_with_overrides,
    generate_terraform_multipage, import_terraform_hcl, validate_hcl_files, IacEmitOverrides,
    IacTargetFormat,
};
use p2a_schema::parse_yaml;
use p2a_validator::ValidatorOptions;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn tf_import_resolves_modules_data_sources_locals_and_variables() -> TestResult {
    let mut files = BTreeMap::new();
    files.insert(
        "variables.tf".to_string(),
        r#"
variable "db_instance_class" {
  type    = string
  default = "db.t4g.medium"
}

variable "db_password" {
  type    = string
  default = "SuperSecretPass123!"
}

locals {
  vpc_id     = module.vpc.vpc_id
  subnet_ids = module.vpc.private_subnets
}
"#
        .to_string(),
    );
    files.insert(
        "main.tf".to_string(),
        r#"
module "vpc" {
  source  = "terraform-aws-modules/vpc/aws"
  version = "5.5.0"
  cidr    = "10.20.0.0/16"
  public_subnets  = ["10.20.1.0/24"]
  private_subnets = ["10.20.10.0/24"]
}

module "alb" {
  source  = "terraform-aws-modules/alb/aws"
  version = "9.4.0"
  vpc_id  = local.vpc_id
}

module "rds" {
  source         = "terraform-aws-modules/rds/aws"
  version        = "6.3.0"
  instance_class = var.db_instance_class
  subnet_ids     = local.subnet_ids
}

module "custom_local" {
  source = "./modules/internal_audit"
}

data "aws_caller_identity" "current" {}

data "aws_secretsmanager_secret" "api_key" {
  name = "/prod/api_key"
}

resource "aws_lambda_function" "worker" {
  function_name = "orders-worker"
  vpc_id        = local.vpc_id
  environment   = data.aws_secretsmanager_secret.api_key.arn
}
"#
        .to_string(),
    );

    let preview = import_terraform_hcl("modular-repo", &files);
    assert!(preview.requires_approval);
    // Modules: vpc + public_subnet + private_subnet (3 containers) + alb + rds (2 nodes)
    // Data: aws_secretsmanager_secret (1 node; aws_caller_identity skipped quietly)
    // Resource: aws_lambda_function (1 node)
    assert_eq!(preview.mapped_count, 7);
    assert_eq!(preview.unknown_resources.len(), 1);
    assert_eq!(preview.unknown_resources[0].address, "module.custom_local");
    assert!(preview
        .warnings
        .iter()
        .any(|w| w.code == "IAC_UNKNOWN_MODULE"));

    let page = &preview.document.pages[0];
    let rds_node = page
        .topology
        .nodes
        .iter()
        .find(|n| n.label == "rds")
        .ok_or("missing rds module node")?;
    assert_eq!(
        rds_node
            .metadata
            .get("instance_class")
            .and_then(|v| v.as_str()),
        Some("db.t4g.medium")
    );
    assert_ne!(rds_node.parent.as_deref(), Some("aws_cloud"));

    let secret_node = page
        .topology
        .nodes
        .iter()
        .find(|n| n.label == "api_key")
        .ok_or("missing secretsmanager data source node")?;
    assert_eq!(
        secret_node
            .metadata
            .get("reference_only")
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    // Variable defaults captured in profiles.iac with password redacted.
    let iac_prof = preview
        .document
        .profiles
        .iac
        .as_ref()
        .ok_or("missing profiles.iac")?;
    assert_eq!(
        iac_prof
            .variables
            .get("db_instance_class")
            .and_then(|v| v.as_str()),
        Some("db.t4g.medium")
    );
    assert_eq!(
        iac_prof
            .variables
            .get("db_password")
            .and_then(|v| v.as_str()),
        Some("REDACTED")
    );
    Ok(())
}

#[test]
fn multipage_iac_emits_per_page_modules_and_validates_cleanly() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: multipage_iac_doc
  title: MultiPage Platform
pages:
  - id: page_edge
    name: Edge Tier
    topology:
      containers:
        - id: cloud_1
          kind: aws_cloud
          label: AWS Cloud
      nodes:
        - id: cf_1
          kind: service
          label: CloudFront
          parent: cloud_1
          catalog_ref:
            catalog_id: aws-icons
            entry_id: service:networking-content-delivery:amazon-cloudfront
            kind: service
            slug: amazon-cloudfront
  - id: page_data
    name: Data Tier
    topology:
      containers:
        - id: cloud_2
          kind: aws_cloud
          label: AWS Cloud
      nodes:
        - id: s3_1
          kind: service
          label: S3 Archive
          parent: cloud_2
          catalog_ref:
            catalog_id: aws-icons
            entry_id: service:storage:amazon-simple-storage-service
            kind: service
            slug: amazon-simple-storage-service
"#,
    )?;
    let catalog = CatalogRegistry::from_embedded()?;
    let bundle = generate_terraform_multipage(&doc, &catalog, ValidatorOptions::default())?;
    assert_eq!(bundle.provenance.page_id, "*all*");
    assert!(bundle.files.contains_key("providers.tf"));
    assert!(bundle.files.contains_key("main.tf"));
    assert!(bundle.files.contains_key("variables.tf"));
    assert!(bundle.files.contains_key("outputs.tf"));
    assert!(bundle.files.contains_key("modules/page_edge/main.tf"));
    assert!(bundle.files.contains_key("modules/page_data/main.tf"));
    assert!(!bundle.files.contains_key("modules/page_edge/providers.tf"));

    let root_main = &bundle.files["main.tf"];
    assert!(root_main.contains("module \"page_page_edge\""));
    assert!(root_main.contains("source       = \"./modules/page_edge\""));
    assert!(root_main.contains("module \"page_page_data\""));

    let report = validate_hcl_files(&bundle.files);
    assert!(
        report.valid,
        "multipage generated HCL failed validation: {:?}",
        report.diagnostics
    );

    let cfn_bundle = generate_iac_multipage_bundle(
        &doc,
        &catalog,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )?;
    assert!(cfn_bundle
        .files
        .contains_key("pages/page_edge/template.yaml"));
    assert!(cfn_bundle
        .files
        .contains_key("pages/page_data/template.yaml"));
    Ok(())
}

#[test]
fn multipage_iac_with_overrides_applies_region_default_tags_and_validates() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: multipage_override_doc
  title: MultiPage Override Platform
pages:
  - id: page_edge
    name: Edge Tier
    topology:
      containers:
        - id: cloud_1
          kind: aws_cloud
          label: AWS Cloud
      nodes:
        - id: cf_1
          kind: service
          label: CloudFront
          parent: cloud_1
          catalog_ref:
            catalog_id: aws-icons
            entry_id: service:networking-content-delivery:amazon-cloudfront
            kind: service
            slug: amazon-cloudfront
  - id: page_data
    name: Data Tier
    topology:
      containers:
        - id: cloud_2
          kind: aws_cloud
          label: AWS Cloud
      nodes:
        - id: s3_1
          kind: service
          label: S3 Archive
          parent: cloud_2
          catalog_ref:
            catalog_id: aws-icons
            entry_id: service:storage:amazon-simple-storage-service
            kind: service
            slug: amazon-simple-storage-service
"#,
    )?;
    let catalog = CatalogRegistry::from_embedded()?;
    let overrides = IacEmitOverrides {
        project_name: Some("orders-prod".to_string()),
        region: Some("ap-southeast-1".to_string()),
        environment: Some("staging".to_string()),
        provider_version: Some("~> 5.80".to_string()),
        include_default_tags: true,
        extra_tags: BTreeMap::from([("Owner".to_string(), "platform".to_string())]),
    };
    let bundle = generate_iac_multipage_bundle_with_overrides(
        &doc,
        &catalog,
        IacTargetFormat::Terraform,
        ValidatorOptions::default(),
        Some(&overrides),
    )?;
    let providers = &bundle.files["providers.tf"];
    let variables = &bundle.files["variables.tf"];
    let root_main = &bundle.files["main.tf"];
    assert!(providers.contains("default_tags {"));
    assert!(providers.contains("~> 5.80"));
    assert!(providers.contains("owner = \"platform\""));
    assert!(variables.contains("default = \"ap-southeast-1\""));
    assert!(variables.contains("default = \"orders-prod\""));
    assert!(variables.contains("variable \"environment\""));
    assert!(root_main.contains("environment  = var.environment"));
    assert!(bundle.files.contains_key("modules/page_edge/main.tf"));
    assert!(bundle.files.contains_key("modules/page_data/main.tf"));

    let report = validate_hcl_files(&bundle.files);
    assert!(
        report.valid,
        "multipage override HCL failed validation: {:?}",
        report.diagnostics
    );
    Ok(())
}

#[test]
fn cfn_import_recognizes_yaml_shorthand_tags_for_getatt_sub_join_if_select_and_split() -> TestResult
{
    let cfn_yaml = r#"
AWSTemplateFormatVersion: "2010-09-09"
Resources:
  OrdersTopic:
    Type: AWS::SNS::Topic
    Properties:
      TopicName: !Join ["-", ["orders", !Select [0, !Split [",", "prod,dev"]]]]
  OrdersFn:
    Type: AWS::Lambda::Function
    Properties:
      FunctionName: !Sub "${AWS::StackName}-orders"
      Role: !If [UseProd, !GetAtt OrdersRole.Arn, "arn:aws:iam::123456789012:role/dev"]
  OrdersRole:
    Type: AWS::IAM::Role
    Properties:
      RoleName: orders-role
  OrdersAuthPool:
    Type: AWS::Cognito::UserPool
    Properties:
      UserPoolName: orders-pool
  OrdersApi:
    Type: AWS::ApiGatewayV2::Api
    Properties:
      Name: orders-api
      ProtocolType: HTTP
  OrdersAuthorizer:
    Type: AWS::ApiGatewayV2::Authorizer
    Properties:
      ApiId: !Ref OrdersApi
      AuthorizerType: JWT
      Name: jwt-auth
      JwtConfiguration:
        Issuer: !Sub
          - "https://cognito-idp.us-east-1.amazonaws.com/${PoolId}"
          - PoolId: !Ref OrdersAuthPool
  OrdersEventRule:
    Type: AWS::Events::Rule
    Properties:
      Name: orders-rule
      Targets:
        - Id: fn-target
          Arn: !GetAtt OrdersFn.Arn
  OrdersLambdaPerm:
    Type: AWS::Lambda::Permission
    Properties:
      Action: lambda:InvokeFunction
      FunctionName: !GetAtt [OrdersFn, Arn]
      Principal: events.amazonaws.com
      SourceArn: !GetAtt OrdersEventRule.Arn
"#;

    let preview = p2a_iac::import_cloudformation_template("shorthand-cfn", cfn_yaml)?;
    let topo = &preview.document.pages[0].topology;

    // `!GetAtt OrdersFn.Arn` in EventBridge Rule Target and `!GetAtt [OrdersFn, Arn]` in Permission wire edges.
    let has_rule_to_fn = topo
        .edges
        .iter()
        .any(|e| e.from.contains("orderseventrule") && e.to.contains("ordersfn"));
    assert!(
        has_rule_to_fn,
        "expected !GetAtt shorthand to wire EventRule -> OrdersFn, edges={:?}",
        topo.edges
    );

    // `!Sub` + nested `!Ref`/`!GetAtt` in JwtConfiguration.Issuer wires API -> Cognito Authorizer edge.
    let has_api_to_cognito = topo
        .edges
        .iter()
        .any(|e| e.from.contains("ordersapi") && e.to.contains("ordersauthpool"));
    assert!(
        has_api_to_cognito,
        "expected !Sub shorthand to wire OrdersApi -> OrdersAuthPool, edges={:?}",
        topo.edges
    );

    // Opaque intrinsics must preserve normalized Fn::Join, Fn::Select, Fn::Split, Fn::If, Fn::GetAtt, Fn::Sub.
    let dumped = serde_json::to_string(&preview.document)?;
    for expected in [
        "Fn::Join",
        "Fn::Select",
        "Fn::Split",
        "Fn::If",
        "Fn::GetAtt",
        "Fn::Sub",
    ] {
        assert!(
            dumped.contains(expected),
            "expected shorthand tag normalized as '{expected}' in opaque_intrinsics"
        );
    }
    Ok(())
}
