//! Canonical embedded AWS sample templates shared by Server, CLI, MCP, and Desktop (`P1-3`).
//!
//! Matches 100% of the canonical sample IDs, aliases, and YAML payloads previously embedded
//! inside `apps/prompt2aws-server/src/workbench_routes.rs`. Pure core (zero OS, network, or runtime dependencies).

pub const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
pub const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
pub const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");
pub const SAMPLE_SERVERLESS_REMEDIATION: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

pub const SAMPLE_BLANK: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "my_aws_architecture"
  title: "My AWS Architecture"
  default_region: "us-east-1"
  tags: ["aws", "user-project"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes: []
      edges: []
"#;

pub const SAMPLE_HA_THREE_TIER: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "sample_ha_three_tier"
  title: "3-Tier HA Web App (ALB + ECS + RDS)"
  default_region: "us-east-1"
  tags: ["aws", "p2a-example", "sample:ha_three_tier"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "vpc_prod"
          kind: "vpc"
          label: "Production VPC"
          subtitle: "10.0.0.0/16"
          parent: "aws_cloud"
        - id: "pub_subnet"
          kind: "public_subnet"
          label: "Public Subnet"
          subtitle: "10.0.1.0/24"
          parent: "vpc_prod"
        - id: "priv_app_subnet"
          kind: "private_subnet"
          label: "App Private Subnet"
          subtitle: "10.0.10.0/24"
          parent: "vpc_prod"
        - id: "priv_data_subnet"
          kind: "private_subnet"
          label: "Data Private Subnet"
          subtitle: "10.0.20.0/24"
          parent: "vpc_prod"
      nodes:
        - id: "users"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:users", kind: "resource", category: "general-icons", slug: "users", asset: "icons/resources/general-icons/users.svg" }
          label: "Users"
          kind: "actor"
        - id: "cloudfront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", category: "networking-content-delivery", slug: "amazon-cloudfront", asset: "icons/services/networking-content-delivery/amazon-cloudfront.svg" }
          label: "Amazon CloudFront"
          parent: "aws_cloud"
        - id: "waf"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-waf", kind: "service", category: "security-identity", slug: "aws-waf", asset: "icons/services/security-identity/aws-waf.svg" }
          label: "AWS WAF"
          parent: "aws_cloud"
        - id: "alb"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:elastic-load-balancing", kind: "service", category: "networking-content-delivery", slug: "elastic-load-balancing", asset: "icons/services/networking-content-delivery/elastic-load-balancing.svg" }
          label: "Application Load Balancer"
          parent: "pub_subnet"
        - id: "ecs_app"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:containers:amazon-elastic-container-service", kind: "service", category: "containers", slug: "amazon-elastic-container-service", asset: "icons/services/containers/amazon-elastic-container-service.svg" }
          label: "Amazon ECS"
          subtitle: "Fargate Service"
          parent: "priv_app_subnet"
        - id: "rds_primary"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", category: "databases", slug: "amazon-rds", asset: "icons/services/databases/amazon-rds.svg" }
          label: "Amazon RDS"
          subtitle: "Multi-AZ PostgreSQL"
          parent: "priv_data_subnet"
        - id: "redis_cache"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-elasticache", kind: "service", category: "databases", slug: "amazon-elasticache", asset: "icons/services/databases/amazon-elasticache.svg" }
          label: "Amazon ElastiCache"
          subtitle: "Redis Cluster"
          parent: "priv_data_subnet"
        - id: "s3_assets"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3"
          subtitle: "Static Assets"
          parent: "aws_cloud"
      edges:
        - id: "e1"
          from: "users"
          to: "cloudfront"
          label: "HTTPS"
        - id: "e2"
          from: "cloudfront"
          to: "waf"
        - id: "e3"
          from: "waf"
          to: "alb"
        - id: "e4"
          from: "cloudfront"
          to: "s3_assets"
        - id: "e5"
          from: "alb"
          to: "ecs_app"
        - id: "e6"
          from: "ecs_app"
          to: "rds_primary"
        - id: "e7"
          from: "ecs_app"
          to: "redis_cache"
"#;

pub const SAMPLE_EVENT_DRIVEN: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "sample_event_driven_eda"
  title: "Event-Driven Microservices (EventBridge + SQS + Lambda)"
  default_region: "us-east-1"
  tags: ["aws", "p2a-example", "sample:event_driven_eda"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
        - id: "ingest_group"
          kind: "component_group"
          label: "Ingestion & Routing"
          parent: "aws_cloud"
        - id: "workers_group"
          kind: "component_group"
          label: "Async Workers & Storage"
          parent: "aws_cloud"
      nodes:
        - id: "users"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:general-icons:users", kind: "resource", category: "general-icons", slug: "users", asset: "icons/resources/general-icons/users.svg" }
          label: "Clients"
          kind: "actor"
        - id: "apigw"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-api-gateway", kind: "service", category: "networking-content-delivery", slug: "amazon-api-gateway", asset: "icons/services/networking-content-delivery/amazon-api-gateway.svg" }
          label: "Amazon API Gateway"
          parent: "ingest_group"
        - id: "eventbridge"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-eventbridge", kind: "service", category: "application-integration", slug: "amazon-eventbridge", asset: "icons/services/application-integration/amazon-eventbridge.svg" }
          label: "Amazon EventBridge"
          parent: "ingest_group"
        - id: "sqs_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-simple-queue-service", kind: "service", category: "application-integration", slug: "amazon-simple-queue-service", asset: "icons/services/application-integration/amazon-simple-queue-service.svg" }
          label: "Amazon SQS"
          subtitle: "Orders Queue"
          parent: "workers_group"
        - id: "sns_notify"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:application-integration:amazon-simple-notification-service", kind: "service", category: "application-integration", slug: "amazon-simple-notification-service", asset: "icons/services/application-integration/amazon-simple-notification-service.svg" }
          label: "Amazon SNS"
          subtitle: "Alerts Topic"
          parent: "workers_group"
        - id: "lambda_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
          label: "AWS Lambda"
          subtitle: "Order Processor"
          parent: "workers_group"
        - id: "ddb_orders"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-dynamodb", kind: "service", category: "databases", slug: "amazon-dynamodb", asset: "icons/services/databases/amazon-dynamodb.svg" }
          label: "Amazon DynamoDB"
          subtitle: "Orders Table"
          parent: "workers_group"
        - id: "s3_audit"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service", asset: "icons/services/storage/amazon-simple-storage-service.svg" }
          label: "Amazon S3"
          subtitle: "Event Archive"
          parent: "workers_group"
      edges:
        - id: "e1"
          from: "users"
          to: "apigw"
        - id: "e2"
          from: "apigw"
          to: "eventbridge"
        - id: "e3"
          from: "eventbridge"
          to: "sqs_orders"
        - id: "e4"
          from: "eventbridge"
          to: "sns_notify"
        - id: "e5"
          from: "eventbridge"
          to: "s3_audit"
        - id: "e6"
          from: "sqs_orders"
          to: "lambda_orders"
        - id: "e7"
          from: "lambda_orders"
          to: "ddb_orders"
"#;

pub const CANONICAL_SAMPLE_KEYS: &[&str] = &[
    "blank",
    "aws_workload_discovery",
    "ha_three_tier",
    "event_driven_eda",
    "logical_architecture",
    "shorthand_single_page",
    "serverless_incident_remediation",
];

/// Metadata describing a resolved built-in AWS sample architecture template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleTemplateSpec {
    pub key: &'static str,
    pub raw_yaml: &'static str,
    pub is_example: bool,
}

/// Resolves any canonical sample ID or supported alias (100% parity with workbench routes).
pub fn resolve_sample_spec(sample_id: &str) -> Option<SampleTemplateSpec> {
    let (key, raw_yaml, is_example) = match sample_id.trim().to_ascii_lowercase().as_str() {
        "blank" | "new" | "empty" => ("blank", SAMPLE_BLANK, false),
        "aws_workload_discovery" | "golden1" | "aws" => {
            ("aws_workload_discovery", SAMPLE_AWS_WORKLOAD, true)
        }
        "logical_architecture" | "golden2" | "logical" => {
            ("logical_architecture", SAMPLE_LOGICAL_ARCH, true)
        }
        "shorthand_single_page" | "golden3" | "shorthand" => {
            ("shorthand_single_page", SAMPLE_SHORTHAND, true)
        }
        "ha_three_tier" | "three_tier" => ("ha_three_tier", SAMPLE_HA_THREE_TIER, true),
        "event_driven_eda" | "eda" | "event_driven" => {
            ("event_driven_eda", SAMPLE_EVENT_DRIVEN, true)
        }
        "serverless_incident_remediation" | "serverless_remediation" | "incident_remediation" => (
            "serverless_incident_remediation",
            SAMPLE_SERVERLESS_REMEDIATION,
            true,
        ),
        _ => return None,
    };
    Some(SampleTemplateSpec {
        key,
        raw_yaml,
        is_example,
    })
}

/// Infers the source example key for an existing document (via `sample:<key>` tag or ID prefix).
pub fn infer_sample_key_from_doc(doc: &p2a_schema::ArchitectureDocument) -> Option<String> {
    for tag in &doc.meta.tags {
        if let Some(key) = tag.strip_prefix("sample:") {
            if resolve_sample_spec(key).is_some() {
                return Some(key.to_string());
            }
        }
    }
    if doc.meta.id.starts_with("golden_aws_workload_discovery") {
        return Some("aws_workload_discovery".to_string());
    }
    if doc.meta.id.starts_with("golden_logical_architecture")
        || doc.meta.id.starts_with("golden_logical_order_platform")
    {
        return Some("logical_architecture".to_string());
    }
    if doc.meta.id.starts_with("golden_shorthand")
        || doc.meta.id.starts_with("shorthand_serverless_api")
    {
        return Some("shorthand_single_page".to_string());
    }
    if doc.meta.id.starts_with("sample_ha_three_tier") {
        return Some("ha_three_tier".to_string());
    }
    if doc.meta.id.starts_with("sample_event_driven_eda") {
        return Some("event_driven_eda".to_string());
    }
    if doc.meta.id.starts_with("serverless_incident_remediation") {
        return Some("serverless_incident_remediation".to_string());
    }
    None
}

pub(crate) fn ensure_example_tags(doc: &mut p2a_schema::ArchitectureDocument, sample_key: &str) {
    if !doc.meta.tags.iter().any(|t| t == "p2a-example") {
        doc.meta.tags.push("p2a-example".to_string());
    }
    let sample_tag = format!("sample:{sample_key}");
    if !doc.meta.tags.iter().any(|t| t == &sample_tag) {
        doc.meta.tags.push(sample_tag);
    }
}
