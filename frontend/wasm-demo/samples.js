/**
 * Canonical sample architecture metadata matching `crates/p2a-application/src/sample_templates.rs`
 * plus offline IaC/HCL fixtures for the `wasm_validate_hcl` and `wasm_compare_iac` tabs.
 */

export const CANONICAL_SAMPLES = [
  {
    id: "aws_workload_discovery",
    label: "Golden #1 — AWS Workload Discovery",
    description: "VPC workload discovery architecture with ALB, compute, and data tiers"
  },
  {
    id: "ha_three_tier",
    label: "3-Tier HA Web App (ALB + ECS + RDS)",
    description: "CloudFront + WAF + ALB + ECS Fargate + Multi-AZ RDS + Redis + S3"
  },
  {
    id: "event_driven_eda",
    label: "Event-Driven Microservices (EventBridge + SQS + Lambda)",
    description: "API Gateway -> EventBridge -> SQS/SNS/S3 -> Lambda -> DynamoDB"
  },
  {
    id: "serverless_incident_remediation",
    label: "Serverless Incident Remediation",
    description: "Synthetic regional serverless incident remediation with SSM SecureString, Bedrock Converse, and human PR approval"
  },
  {
    id: "logical_architecture",
    label: "Golden #2 — Logical Order Platform",
    description: "Multi-tier logical AWS order processing reference architecture"
  },
  {
    id: "shorthand_single_page",
    label: "Golden #3 — Serverless Shorthand",
    description: "Compact single-page serverless API architecture"
  },
  {
    id: "blank",
    label: "Blank AWS Cloud Template",
    description: "Minimal valid AWS Cloud container starting point"
  }
];

export const AWS_REGIONS = [
  "us-east-1",
  "us-west-2",
  "eu-west-1",
  "eu-central-1",
  "ap-southeast-1",
  "ap-northeast-1"
];

export const DEFAULT_HCL_SAMPLE = `terraform {
  required_version = ">= 1.6.0"
}

resource "aws_s3_bucket" "app_assets" {
  bucket = "p2a-demo-app-assets"
}

resource "aws_s3_bucket_server_side_encryption_configuration" "app_assets" {
  bucket = aws_s3_bucket.app_assets.id

  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}
`;

export const HOSTILE_HCL_SAMPLE = `resource "aws_instance" "bastion" {
  ami           = "ami-0123456789abcdef0"
  instance_type = "t3.micro"

  provisioner "local-exec" {
    command = "id"
  }
}
`;

export const DEFAULT_DRIFT_HCL = `resource "aws_s3_bucket" "audit_archive" {
  bucket = "p2a-external-audit-archive"
}

resource "aws_dynamodb_table" "orders" {
  name         = "orders-table"
  billing_mode = "PAY_PER_REQUEST"
  hash_key     = "order_id"
}
`;

export const DEFAULT_DRIFT_CFN = `AWSTemplateFormatVersion: "2010-09-09"
Description: Sample CloudFormation stack for offline WASM drift comparison
Resources:
  OrdersBucket:
    Type: AWS::S3::Bucket
    Properties:
      BucketName: p2a-cfn-orders-bucket
  OrdersQueue:
    Type: AWS::SQS::Queue
    Properties:
      QueueName: p2a-cfn-orders-queue
`;
