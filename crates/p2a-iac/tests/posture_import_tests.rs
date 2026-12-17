//! Wave G1 posture metadata extraction tests across Terraform HCL, Terraform JSON, and CloudFormation.
//!
//! Verifies truthfulness: explicit `true`, `false`, numeric, and identifier values are extracted
//! onto canonical `Node.metadata` / `Container.metadata` keys, while omitted properties remain absent.

use std::collections::BTreeMap;
use std::error::Error;

use p2a_iac::{import_cloudformation_template, import_terraform_hcl, import_terraform_json};
use p2a_schema::model::{Container, ContainerKind, Node};
use serde_json::json;

type TestResult = Result<(), Box<dyn Error>>;

fn find_node<'a>(nodes: &'a [Node], label: &str) -> Result<&'a Node, Box<dyn Error>> {
    nodes
        .iter()
        .find(|n| n.label == label)
        .ok_or_else(|| format!("missing node '{label}'").into())
}

fn find_sg<'a>(containers: &'a [Container], label: &str) -> Result<&'a Container, Box<dyn Error>> {
    containers
        .iter()
        .find(|c| c.kind == ContainerKind::SecurityGroup && c.label == label)
        .ok_or_else(|| format!("missing security group '{label}'").into())
}

#[test]
fn tf_hcl_extracts_true_false_posture_and_omits_absent_fields() -> TestResult {
    let mut files = BTreeMap::new();
    files.insert(
        "main.tf".to_string(),
        r#"
resource "aws_kms_key" "good_key" {
  description         = "App CMK"
  enable_key_rotation = true
}

resource "aws_kms_key" "bad_key" {
  description         = "No rotation CMK"
  enable_key_rotation = false
}

resource "aws_kms_key" "bare_key" {
  description = "Unspecified rotation"
}

resource "aws_s3_bucket" "hardened_bucket" {
  bucket = "hardened-data"
}

resource "aws_s3_bucket_public_access_block" "hardened_pab" {
  bucket                  = aws_s3_bucket.hardened_bucket.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "hardened_sse" {
  bucket = aws_s3_bucket.hardened_bucket.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.good_key.arn
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "hardened_lc" {
  bucket = aws_s3_bucket.hardened_bucket.id
  rule {
    id     = "archive"
    status = "Enabled"
  }
}

resource "aws_s3_bucket" "exposed_bucket" {
  bucket = "exposed-data"
}

resource "aws_s3_bucket_public_access_block" "exposed_pab" {
  bucket                  = aws_s3_bucket.exposed_bucket.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = false
}

resource "aws_s3_bucket_lifecycle_configuration" "exposed_lc" {
  bucket = aws_s3_bucket.exposed_bucket.id
  rule {
    id     = "disabled-rule"
    status = "Disabled"
  }
}

resource "aws_s3_bucket" "bare_bucket" {
  bucket = "bare-data"
}

resource "aws_db_instance" "hardened_db" {
  multi_az                = true
  storage_encrypted       = true
  backup_retention_period = 14
  publicly_accessible     = false
  kms_key_id              = "arn:aws:kms:us-east-1:123456789012:key/rds-1"
}

resource "aws_db_instance" "insecure_db" {
  multi_az                = false
  storage_encrypted       = false
  backup_retention_period = 0
  publicly_accessible     = true
}

resource "aws_db_instance" "bare_db" {
  engine = "postgres"
}

resource "aws_rds_cluster" "aurora_cluster" {
  storage_encrypted       = true
  backup_retention_period = 7
  availability_zones      = ["us-east-1a", "us-east-1b"]
}

resource "aws_dynamodb_table" "hardened_ddb" {
  name = "orders"
  point_in_time_recovery {
    enabled = true
  }
  server_side_encryption {
    enabled     = true
    kms_key_arn = "arn:aws:kms:us-east-1:123456789012:key/ddb-1"
  }
}

resource "aws_dynamodb_table" "insecure_ddb" {
  name = "scratch"
  point_in_time_recovery {
    enabled = false
  }
  server_side_encryption {
    enabled = false
  }
}

resource "aws_dynamodb_table" "bare_ddb" {
  name = "bare-table"
}

resource "aws_cloudwatch_log_group" "app_logs" {
  name              = "/app/service"
  retention_in_days = 90
}

resource "aws_cloudwatch_log_group" "bare_logs" {
  name = "/app/bare"
}

resource "aws_sqs_queue" "dlq" {
  name                    = "worker-dlq"
  sqs_managed_sse_enabled = true
}

resource "aws_lambda_function" "worker" {
  function_name                  = "orders-worker"
  reserved_concurrent_executions = 10
  architectures                  = ["arm64"]
  dead_letter_config {
    target_arn = aws_sqs_queue.dlq.arn
  }
}

resource "aws_lambda_function_event_invoke_config" "worker_invoke" {
  function_name = aws_lambda_function.worker.function_name
  destination_config {
    on_failure {
      destination = "arn:aws:sns:us-east-1:123456789012:failures"
    }
  }
}

resource "aws_lambda_function" "bare_worker" {
  function_name = "bare-worker"
}

resource "aws_ssm_parameter" "db_secret" {
  name   = "/prod/db_url"
  type   = "SecureString"
  key_id = "arn:aws:kms:us-east-1:123456789012:key/ssm-1"
  value  = var.db_url
}

resource "aws_api_gateway_rest_api" "rest_api" {
  name = "legacy-rest"
}

resource "aws_api_gateway_method" "rest_open" {
  rest_api_id   = aws_api_gateway_rest_api.rest_api.id
  authorization = "NONE"
}

resource "aws_api_gateway_method_settings" "rest_limits" {
  rest_api_id = aws_api_gateway_rest_api.rest_api.id
  settings {
    throttling_rate_limit  = 25
    throttling_burst_limit = 50
  }
}

resource "aws_apigatewayv2_api" "zero_throttle_api" {
  name          = "zero-api"
  protocol_type = "HTTP"
}

resource "aws_apigatewayv2_stage" "zero_stage" {
  api_id = aws_apigatewayv2_api.zero_throttle_api.id
  default_route_settings {
    throttling_rate_limit  = 0
    throttling_burst_limit = 0
  }
}

resource "aws_cloudfront_distribution" "cdn" {
  web_acl_id = "arn:aws:wafv2:us-east-1:123456789012:global/webacl/edge/1"
  origin {
    origin_access_control_id = "E1OACPROD"
  }
  default_cache_behavior {
    viewer_protocol_policy = "allow-all"
  }
}

resource "aws_efs_file_system" "shared_efs" {
  encrypted = true
}

resource "aws_security_group" "ssh_open_sg" {
  name = "ssh-open"
  ingress {
    from_port   = 443
    to_port     = 443
    protocol    = "tcp"
    cidr_blocks = ["0.0.0.0/0"]
  }
  ingress {
    from_port   = 22
    to_port     = 22
    protocol    = "tcp"
    cidr_blocks = ["0.0.0.0/0"]
  }
}

resource "aws_security_group" "private_db_sg" {
  name = "private-db"
}

resource "aws_security_group_rule" "private_db_ingress" {
  type              = "ingress"
  security_group_id = aws_security_group.private_db_sg.id
  from_port         = 5432
  to_port           = 5432
  protocol          = "tcp"
  cidr_blocks       = ["10.0.0.0/16"]
}

resource "aws_security_group" "bare_sg" {
  name = "bare-sg"
}
"#
        .to_string(),
    );

    let preview = import_terraform_hcl("posture-hcl", &files);
    assert!(
        preview.unknown_resources.is_empty(),
        "unexpected opaque resources: {:?}",
        preview.unknown_resources
    );
    let topo = &preview.document.pages[0].topology;

    // S3 hardened vs exposed vs bare
    let s3_ok = find_node(&topo.nodes, "hardened_bucket")?;
    assert_eq!(
        s3_ok.metadata.get("public_access_block"),
        Some(&json!(true))
    );
    assert_eq!(s3_ok.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(s3_ok.metadata.get("lifecycle_enabled"), Some(&json!(true)));
    assert!(s3_ok.metadata.contains_key("kms_key_id"));

    let s3_bad = find_node(&topo.nodes, "exposed_bucket")?;
    assert_eq!(
        s3_bad.metadata.get("public_access_block"),
        Some(&json!(false))
    );
    assert_eq!(
        s3_bad.metadata.get("lifecycle_enabled"),
        Some(&json!(false))
    );
    assert!(!s3_bad.metadata.contains_key("encrypted"));

    let s3_bare = find_node(&topo.nodes, "bare_bucket")?;
    assert!(!s3_bare.metadata.contains_key("public_access_block"));
    assert!(!s3_bare.metadata.contains_key("encrypted"));
    assert!(!s3_bare.metadata.contains_key("lifecycle_enabled"));

    // RDS hardened vs insecure vs bare + Aurora cluster
    let db_ok = find_node(&topo.nodes, "hardened_db")?;
    assert_eq!(db_ok.metadata.get("multi_az"), Some(&json!(true)));
    assert_eq!(db_ok.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(
        db_ok.metadata.get("backup_retention_days"),
        Some(&json!(14))
    );
    assert_eq!(
        db_ok.metadata.get("publicly_accessible"),
        Some(&json!(false))
    );

    let db_bad = find_node(&topo.nodes, "insecure_db")?;
    assert_eq!(db_bad.metadata.get("multi_az"), Some(&json!(false)));
    assert_eq!(db_bad.metadata.get("encrypted"), Some(&json!(false)));
    assert_eq!(
        db_bad.metadata.get("backup_retention_days"),
        Some(&json!(0))
    );
    assert_eq!(
        db_bad.metadata.get("publicly_accessible"),
        Some(&json!(true))
    );

    let db_bare = find_node(&topo.nodes, "bare_db")?;
    assert!(!db_bare.metadata.contains_key("multi_az"));
    assert!(!db_bare.metadata.contains_key("encrypted"));
    assert!(!db_bare.metadata.contains_key("backup_retention_days"));
    assert!(!db_bare.metadata.contains_key("publicly_accessible"));

    let aurora = find_node(&topo.nodes, "aurora_cluster")?;
    assert_eq!(aurora.metadata.get("multi_az"), Some(&json!(true)));
    assert_eq!(aurora.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(
        aurora.metadata.get("backup_retention_days"),
        Some(&json!(7))
    );

    // DynamoDB
    let ddb_ok = find_node(&topo.nodes, "hardened_ddb")?;
    assert_eq!(ddb_ok.metadata.get("pitr_enabled"), Some(&json!(true)));
    assert_eq!(ddb_ok.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(
        ddb_ok.metadata.get("kms_key_id"),
        Some(&json!("arn:aws:kms:us-east-1:123456789012:key/ddb-1"))
    );
    let ddb_bad = find_node(&topo.nodes, "insecure_ddb")?;
    assert_eq!(ddb_bad.metadata.get("pitr_enabled"), Some(&json!(false)));
    assert_eq!(ddb_bad.metadata.get("encrypted"), Some(&json!(false)));
    let ddb_bare = find_node(&topo.nodes, "bare_ddb")?;
    assert!(!ddb_bare.metadata.contains_key("pitr_enabled"));
    assert!(!ddb_bare.metadata.contains_key("encrypted"));

    // KMS
    assert_eq!(
        find_node(&topo.nodes, "good_key")?
            .metadata
            .get("key_rotation_enabled"),
        Some(&json!(true))
    );
    assert_eq!(
        find_node(&topo.nodes, "bad_key")?
            .metadata
            .get("key_rotation_enabled"),
        Some(&json!(false))
    );
    assert!(!find_node(&topo.nodes, "bare_key")?
        .metadata
        .contains_key("key_rotation_enabled"));

    // CloudWatch Log Group
    assert_eq!(
        find_node(&topo.nodes, "app_logs")?
            .metadata
            .get("retention_in_days"),
        Some(&json!(90))
    );
    assert!(!find_node(&topo.nodes, "bare_logs")?
        .metadata
        .contains_key("retention_in_days"));

    // Lambda
    let lam = find_node(&topo.nodes, "worker")?;
    assert_eq!(lam.metadata.get("has_dlq"), Some(&json!(true)));
    assert!(lam.metadata.contains_key("dead_letter_target_arn"));
    assert_eq!(
        lam.metadata.get("reserved_concurrent_executions"),
        Some(&json!(10))
    );
    assert_eq!(lam.metadata.get("architecture"), Some(&json!("arm64")));
    assert_eq!(
        lam.metadata.get("on_failure_destination"),
        Some(&json!("arn:aws:sns:us-east-1:123456789012:failures"))
    );
    let bare_lam = find_node(&topo.nodes, "bare_worker")?;
    assert!(!bare_lam.metadata.contains_key("has_dlq"));
    assert!(!bare_lam.metadata.contains_key("dead_letter_target_arn"));

    // SSM, API GW, CloudFront, EFS, SQS
    let ssm = find_node(&topo.nodes, "db_secret")?;
    assert_eq!(
        ssm.metadata.get("parameter_type"),
        Some(&json!("SecureString"))
    );
    assert_eq!(
        ssm.metadata.get("kms_key_id"),
        Some(&json!("arn:aws:kms:us-east-1:123456789012:key/ssm-1"))
    );

    let rest = find_node(&topo.nodes, "rest_api")?;
    assert_eq!(rest.metadata.get("authorizer_type"), Some(&json!("NONE")));
    assert_eq!(
        rest.metadata.get("throttling_rate_limit"),
        Some(&json!(25.0))
    );
    assert_eq!(
        rest.metadata.get("throttling_burst_limit"),
        Some(&json!(50))
    );

    let zero_api = find_node(&topo.nodes, "zero_throttle_api")?;
    assert_eq!(
        zero_api.metadata.get("throttling_rate_limit"),
        Some(&json!(0.0))
    );
    assert_eq!(
        zero_api.metadata.get("throttling_burst_limit"),
        Some(&json!(0))
    );
    assert_eq!(
        zero_api.metadata.get("throttling_enabled"),
        Some(&json!(false))
    );

    let cf = find_node(&topo.nodes, "cdn")?;
    assert_eq!(cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(
        cf.metadata.get("origin_access_control"),
        Some(&json!("E1OACPROD"))
    );
    assert_eq!(cf.metadata.get("https_only"), Some(&json!(false)));

    assert_eq!(
        find_node(&topo.nodes, "shared_efs")?
            .metadata
            .get("encrypted"),
        Some(&json!(true))
    );
    assert_eq!(
        find_node(&topo.nodes, "dlq")?.metadata.get("encrypted"),
        Some(&json!(true))
    );

    // Security groups
    let ssh_sg = find_sg(&topo.containers, "ssh_open_sg")?;
    assert_eq!(
        ssh_sg.metadata.get("ingress_cidr"),
        Some(&json!("0.0.0.0/0"))
    );
    assert_eq!(ssh_sg.metadata.get("ingress_port"), Some(&json!(22)));

    let priv_sg = find_sg(&topo.containers, "private_db_sg")?;
    assert_eq!(
        priv_sg.metadata.get("ingress_cidr"),
        Some(&json!("10.0.0.0/16"))
    );
    assert_eq!(priv_sg.metadata.get("ingress_port"), Some(&json!(5432)));

    let bare_sg = find_sg(&topo.containers, "bare_sg")?;
    assert!(!bare_sg.metadata.contains_key("ingress_cidr"));
    Ok(())
}

#[test]
fn tf_json_extracts_true_false_posture_and_correlates_companions() -> TestResult {
    let tf_json = r#"{
      "values": {
        "root_module": {
          "resources": [
            {
              "address": "aws_s3_bucket.assets",
              "type": "aws_s3_bucket",
              "name": "assets",
              "values": { "id": "assets-b", "bucket": "assets-b" }
            },
            {
              "address": "aws_s3_bucket_public_access_block.assets_pab",
              "type": "aws_s3_bucket_public_access_block",
              "name": "assets_pab",
              "values": {
                "bucket": "assets-b",
                "block_public_acls": true,
                "block_public_policy": true,
                "ignore_public_acls": true,
                "restrict_public_buckets": true
              }
            },
            {
              "address": "aws_s3_bucket_server_side_encryption_configuration.assets_sse",
              "type": "aws_s3_bucket_server_side_encryption_configuration",
              "name": "assets_sse",
              "values": {
                "bucket": "assets-b",
                "rule": [{ "apply_server_side_encryption_by_default": [{ "sse_algorithm": "AES256" }] }]
              }
            },
            {
              "address": "aws_s3_bucket_lifecycle_configuration.assets_lc",
              "type": "aws_s3_bucket_lifecycle_configuration",
              "name": "assets_lc",
              "values": {
                "bucket": "assets-b",
                "rule": [{ "id": "expire", "status": "Enabled" }]
              }
            },
            {
              "address": "aws_s3_bucket.bare",
              "type": "aws_s3_bucket",
              "name": "bare",
              "values": { "id": "bare-b", "bucket": "bare-b" }
            },
            {
              "address": "aws_db_instance.orders",
              "type": "aws_db_instance",
              "name": "orders",
              "values": {
                "multi_az": true,
                "storage_encrypted": true,
                "backup_retention_period": 21,
                "publicly_accessible": false
              }
            },
            {
              "address": "aws_dynamodb_table.events",
              "type": "aws_dynamodb_table",
              "name": "events",
              "values": {
                "point_in_time_recovery": [{ "enabled": true }],
                "server_side_encryption": [{ "enabled": false }]
              }
            },
            {
              "address": "aws_kms_key.cmk",
              "type": "aws_kms_key",
              "name": "cmk",
              "values": { "enable_key_rotation": false }
            },
            {
              "address": "aws_cloudwatch_log_group.logs",
              "type": "aws_cloudwatch_log_group",
              "name": "logs",
              "values": { "retention_in_days": 30 }
            },
            {
              "address": "aws_lambda_function.fn",
              "type": "aws_lambda_function",
              "name": "fn",
              "values": {
                "function_name": "orders-fn",
                "reserved_concurrent_executions": 5,
                "dead_letter_config": [{ "target_arn": "arn:aws:sqs:us-east-1:123:dlq" }]
              }
            },
            {
              "address": "aws_ssm_parameter.secret",
              "type": "aws_ssm_parameter",
              "name": "secret",
              "values": {
                "type": "SecureString",
                "key_id": "arn:aws:kms:us-east-1:123:key/ssm"
              }
            },
            {
              "address": "aws_apigatewayv2_api.http",
              "type": "aws_apigatewayv2_api",
              "name": "http",
              "values": { "id": "api-123" }
            },
            {
              "address": "aws_apigatewayv2_stage.prod",
              "type": "aws_apigatewayv2_stage",
              "name": "prod",
              "values": {
                "api_id": "api-123",
                "default_route_settings": [{ "throttling_rate_limit": 100.0, "throttling_burst_limit": 200 }]
              }
            },
            {
              "address": "aws_apigatewayv2_route.open",
              "type": "aws_apigatewayv2_route",
              "name": "open",
              "values": { "api_id": "api-123", "authorization_type": "NONE" }
            },
            {
              "address": "aws_cloudfront_distribution.cdn",
              "type": "aws_cloudfront_distribution",
              "name": "cdn",
              "values": {
                "web_acl_id": "arn:aws:wafv2:us-east-1:123:global/webacl/edge/1",
                "origin": [{ "origin_access_control_id": "E2OACJSON" }],
                "default_cache_behavior": [{ "viewer_protocol_policy": "redirect-to-https" }]
              }
            },
            {
              "address": "aws_security_group.db_sg",
              "type": "aws_security_group",
              "name": "db_sg",
              "values": {
                "id": "sg-1",
                "ingress": [{ "from_port": 5432, "to_port": 5432, "protocol": "tcp", "cidr_blocks": ["0.0.0.0/0"] }]
              }
            }
          ]
        }
      }
    }"#;

    let preview = import_terraform_json("posture-json", tf_json)?;
    assert!(
        preview.unknown_resources.is_empty(),
        "unexpected opaque resources: {:?}",
        preview.unknown_resources
    );
    let topo = &preview.document.pages[0].topology;

    let s3 = find_node(&topo.nodes, "assets")?;
    assert_eq!(s3.metadata.get("public_access_block"), Some(&json!(true)));
    assert_eq!(s3.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(s3.metadata.get("lifecycle_enabled"), Some(&json!(true)));

    let bare = find_node(&topo.nodes, "bare")?;
    assert!(!bare.metadata.contains_key("public_access_block"));
    assert!(!bare.metadata.contains_key("encrypted"));
    assert!(!bare.metadata.contains_key("lifecycle_enabled"));

    let db = find_node(&topo.nodes, "orders")?;
    assert_eq!(db.metadata.get("multi_az"), Some(&json!(true)));
    assert_eq!(db.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(db.metadata.get("backup_retention_days"), Some(&json!(21)));
    assert_eq!(db.metadata.get("publicly_accessible"), Some(&json!(false)));

    let ddb = find_node(&topo.nodes, "events")?;
    assert_eq!(ddb.metadata.get("pitr_enabled"), Some(&json!(true)));
    assert_eq!(ddb.metadata.get("encrypted"), Some(&json!(false)));

    assert_eq!(
        find_node(&topo.nodes, "cmk")?
            .metadata
            .get("key_rotation_enabled"),
        Some(&json!(false))
    );
    assert_eq!(
        find_node(&topo.nodes, "logs")?
            .metadata
            .get("retention_in_days"),
        Some(&json!(30))
    );
    let lam = find_node(&topo.nodes, "fn")?;
    assert_eq!(lam.metadata.get("has_dlq"), Some(&json!(true)));
    assert_eq!(
        lam.metadata.get("dead_letter_target_arn"),
        Some(&json!("arn:aws:sqs:us-east-1:123:dlq"))
    );
    assert_eq!(
        lam.metadata.get("reserved_concurrent_executions"),
        Some(&json!(5))
    );

    let ssm = find_node(&topo.nodes, "secret")?;
    assert_eq!(
        ssm.metadata.get("parameter_type"),
        Some(&json!("SecureString"))
    );
    assert_eq!(
        ssm.metadata.get("kms_key_id"),
        Some(&json!("arn:aws:kms:us-east-1:123:key/ssm"))
    );

    let api = find_node(&topo.nodes, "http")?;
    assert_eq!(api.metadata.get("authorizer_type"), Some(&json!("NONE")));
    assert_eq!(
        api.metadata.get("throttling_rate_limit"),
        Some(&json!(100.0))
    );
    assert_eq!(
        api.metadata.get("throttling_burst_limit"),
        Some(&json!(200))
    );

    let cf = find_node(&topo.nodes, "cdn")?;
    assert_eq!(
        cf.metadata.get("origin_access_control"),
        Some(&json!("E2OACJSON"))
    );
    assert_eq!(cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(cf.metadata.get("https_only"), Some(&json!(true)));

    let sg = find_sg(&topo.containers, "db_sg")?;
    assert_eq!(sg.metadata.get("ingress_cidr"), Some(&json!("0.0.0.0/0")));
    assert_eq!(sg.metadata.get("ingress_port"), Some(&json!(5432)));
    Ok(())
}

#[test]
fn cfn_extracts_true_false_posture_and_omits_absent_fields() -> TestResult {
    let cfn = r#"
AWSTemplateFormatVersion: "2010-09-09"
Resources:
  HardenedBucket:
    Type: AWS::S3::Bucket
    Properties:
      PublicAccessBlockConfiguration:
        BlockPublicAcls: true
        BlockPublicPolicy: true
        IgnorePublicAcls: true
        RestrictPublicBuckets: true
      BucketEncryption:
        ServerSideEncryptionConfiguration:
          - ServerSideEncryptionByDefault:
              SSEAlgorithm: aws:kms
              KMSMasterKeyID: arn:aws:kms:us-east-1:123:key/s3
      LifecycleConfiguration:
        Rules:
          - Id: expire
            Status: Enabled
  PartialPublicBucket:
    Type: AWS::S3::Bucket
    Properties:
      PublicAccessBlockConfiguration:
        BlockPublicAcls: true
        BlockPublicPolicy: true
        IgnorePublicAcls: false
        RestrictPublicBuckets: true
      LifecycleConfiguration:
        Rules:
          - Id: off
            Status: Disabled
  BareBucket:
    Type: AWS::S3::Bucket
  HardenedDb:
    Type: AWS::RDS::DBInstance
    Properties:
      MultiAZ: true
      StorageEncrypted: true
      BackupRetentionPeriod: 14
      PubliclyAccessible: false
      DBInstanceClass: db.t4g.medium
  BareDb:
    Type: AWS::RDS::DBInstance
    Properties:
      Engine: postgres
  AuroraCluster:
    Type: AWS::RDS::DBCluster
    Properties:
      StorageEncrypted: true
      AvailabilityZones:
        - us-east-1a
        - us-east-1b
  OrdersTable:
    Type: AWS::DynamoDB::Table
    Properties:
      PointInTimeRecoverySpecification:
        PointInTimeRecoveryEnabled: true
      SSESpecification:
        SSEEnabled: false
  AppKey:
    Type: AWS::KMS::Key
    Properties:
      EnableKeyRotation: true
  BareKey:
    Type: AWS::KMS::Key
  AppLogs:
    Type: AWS::Logs::LogGroup
    Properties:
      RetentionInDays: 365
  DlqQueue:
    Type: AWS::SQS::Queue
    Properties:
      SqsManagedSseEnabled: true
  WorkerFn:
    Type: AWS::Lambda::Function
    Properties:
      ReservedConcurrentExecutions: 12
      Architectures: [arm64]
      DeadLetterConfig:
        TargetArn: !GetAtt DlqQueue.Arn
  WorkerInvokeCfg:
    Type: AWS::Lambda::EventInvokeConfig
    Properties:
      FunctionName: !Ref WorkerFn
      DestinationConfig:
        OnFailure:
          Destination: arn:aws:sns:us-east-1:123:alerts
  RestApi:
    Type: AWS::ApiGateway::RestApi
    Properties:
      Name: orders-rest
  RestOpenMethod:
    Type: AWS::ApiGateway::Method
    Properties:
      RestApiId: !Ref RestApi
      AuthorizationType: NONE
  RestStage:
    Type: AWS::ApiGateway::Stage
    Properties:
      RestApiId: !Ref RestApi
      MethodSettings:
        - ThrottlingRateLimit: 40
          ThrottlingBurstLimit: 80
  EdgeCdn:
    Type: AWS::CloudFront::Distribution
    Properties:
      DistributionConfig:
        WebACLId: arn:aws:wafv2:us-east-1:123:global/webacl/edge/1
        DefaultCacheBehavior:
          ViewerProtocolPolicy: redirect-to-https
        Origins:
          - DomainName: origin.example.com
            OriginAccessControlId: E3OACCFN
  OpenSg:
    Type: AWS::EC2::SecurityGroup
    Properties:
      GroupDescription: open
      SecurityGroupIngress:
        - IpProtocol: tcp
          FromPort: 3389
          ToPort: 3389
          CidrIp: 0.0.0.0/0
  SafeSg:
    Type: AWS::EC2::SecurityGroup
    Properties:
      GroupDescription: safe
  SafeSgRule:
    Type: AWS::EC2::SecurityGroupIngress
    Properties:
      GroupId: !Ref SafeSg
      IpProtocol: tcp
      FromPort: 5432
      ToPort: 5432
      CidrIp: 10.10.0.0/16
"#;

    let preview = import_cloudformation_template("posture-cfn", cfn)?;
    assert!(
        preview.unknown_resources.is_empty(),
        "unexpected opaque resources: {:?}",
        preview.unknown_resources
    );
    let topo = &preview.document.pages[0].topology;

    let s3_ok = find_node(&topo.nodes, "HardenedBucket")?;
    assert_eq!(
        s3_ok.metadata.get("public_access_block"),
        Some(&json!(true))
    );
    assert_eq!(s3_ok.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(s3_ok.metadata.get("lifecycle_enabled"), Some(&json!(true)));

    let s3_partial = find_node(&topo.nodes, "PartialPublicBucket")?;
    assert_eq!(
        s3_partial.metadata.get("public_access_block"),
        Some(&json!(false))
    );
    assert_eq!(
        s3_partial.metadata.get("lifecycle_enabled"),
        Some(&json!(false))
    );
    assert!(!s3_partial.metadata.contains_key("encrypted"));

    let s3_bare = find_node(&topo.nodes, "BareBucket")?;
    assert!(!s3_bare.metadata.contains_key("public_access_block"));
    assert!(!s3_bare.metadata.contains_key("encrypted"));
    assert!(!s3_bare.metadata.contains_key("lifecycle_enabled"));

    let db = find_node(&topo.nodes, "HardenedDb")?;
    assert_eq!(db.metadata.get("multi_az"), Some(&json!(true)));
    assert_eq!(db.metadata.get("encrypted"), Some(&json!(true)));
    assert_eq!(db.metadata.get("backup_retention_days"), Some(&json!(14)));
    assert_eq!(db.metadata.get("publicly_accessible"), Some(&json!(false)));
    assert_eq!(
        db.metadata.get("instance_class"),
        Some(&json!("db.t4g.medium"))
    );

    let bare_db = find_node(&topo.nodes, "BareDb")?;
    assert!(!bare_db.metadata.contains_key("multi_az"));
    assert!(!bare_db.metadata.contains_key("encrypted"));
    assert!(!bare_db.metadata.contains_key("backup_retention_days"));

    assert_eq!(
        find_node(&topo.nodes, "AuroraCluster")?
            .metadata
            .get("multi_az"),
        Some(&json!(true))
    );

    let ddb = find_node(&topo.nodes, "OrdersTable")?;
    assert_eq!(ddb.metadata.get("pitr_enabled"), Some(&json!(true)));
    assert_eq!(ddb.metadata.get("encrypted"), Some(&json!(false)));

    assert_eq!(
        find_node(&topo.nodes, "AppKey")?
            .metadata
            .get("key_rotation_enabled"),
        Some(&json!(true))
    );
    assert!(!find_node(&topo.nodes, "BareKey")?
        .metadata
        .contains_key("key_rotation_enabled"));
    assert_eq!(
        find_node(&topo.nodes, "AppLogs")?
            .metadata
            .get("retention_in_days"),
        Some(&json!(365))
    );

    let fn_node = find_node(&topo.nodes, "WorkerFn")?;
    assert_eq!(fn_node.metadata.get("has_dlq"), Some(&json!(true)));
    assert_eq!(
        fn_node.metadata.get("dead_letter_target_arn"),
        Some(&json!("DlqQueue"))
    );
    assert_eq!(
        fn_node.metadata.get("reserved_concurrent_executions"),
        Some(&json!(12))
    );
    assert_eq!(fn_node.metadata.get("architecture"), Some(&json!("arm64")));
    assert_eq!(
        fn_node.metadata.get("on_failure_destination"),
        Some(&json!("arn:aws:sns:us-east-1:123:alerts"))
    );

    let api = find_node(&topo.nodes, "RestApi")?;
    assert_eq!(api.metadata.get("authorizer_type"), Some(&json!("NONE")));
    assert_eq!(
        api.metadata.get("throttling_rate_limit"),
        Some(&json!(40.0))
    );
    assert_eq!(api.metadata.get("throttling_burst_limit"), Some(&json!(80)));

    let cf = find_node(&topo.nodes, "EdgeCdn")?;
    assert_eq!(
        cf.metadata.get("origin_access_control"),
        Some(&json!("E3OACCFN"))
    );
    assert_eq!(cf.metadata.get("oac_enabled"), Some(&json!(true)));
    assert_eq!(cf.metadata.get("https_only"), Some(&json!(true)));

    let open_sg = find_sg(&topo.containers, "OpenSg")?;
    assert_eq!(
        open_sg.metadata.get("ingress_cidr"),
        Some(&json!("0.0.0.0/0"))
    );
    assert_eq!(open_sg.metadata.get("ingress_port"), Some(&json!(3389)));

    let safe_sg = find_sg(&topo.containers, "SafeSg")?;
    assert_eq!(
        safe_sg.metadata.get("ingress_cidr"),
        Some(&json!("10.10.0.0/16"))
    );
    assert_eq!(safe_sg.metadata.get("ingress_port"), Some(&json!(5432)));
    Ok(())
}
