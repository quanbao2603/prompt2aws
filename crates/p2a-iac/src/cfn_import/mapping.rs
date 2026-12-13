use std::collections::BTreeMap;

use p2a_schema::model::{ContainerKind, NodeKind};
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

pub(super) enum CfnMapping {
    Container(ContainerKind),
    Node {
        slug: &'static str,
        entry_id: &'static str,
        category: &'static str,
        kind: NodeKind,
    },
}

const CFN_NODE_MAPPINGS: &[(&str, &str, &str, &str, NodeKind)] = &[
    (
        "AWS::EC2::Instance",
        "amazon-ec2",
        "service:compute:amazon-ec2",
        "compute",
        NodeKind::Service,
    ),
    (
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::RDS::DBInstance",
        "amazon-rds",
        "service:databases:amazon-rds",
        "databases",
        NodeKind::Database,
    ),
    (
        "AWS::RDS::DBCluster",
        "amazon-rds",
        "service:databases:amazon-rds",
        "databases",
        NodeKind::Database,
    ),
    (
        "AWS::DynamoDB::Table",
        "amazon-dynamodb",
        "service:databases:amazon-dynamodb",
        "databases",
        NodeKind::Database,
    ),
    (
        "AWS::S3::Bucket",
        "amazon-simple-storage-service",
        "service:storage:amazon-simple-storage-service",
        "storage",
        NodeKind::Service,
    ),
    (
        "AWS::Lambda::Function",
        "aws-lambda",
        "service:compute:aws-lambda",
        "compute",
        NodeKind::Service,
    ),
    (
        "AWS::ECS::Cluster",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "AWS::ECS::Service",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "AWS::SQS::Queue",
        "amazon-simple-queue-service",
        "service:application-integration:amazon-simple-queue-service",
        "application-integration",
        NodeKind::Queue,
    ),
    (
        "AWS::SNS::Topic",
        "amazon-simple-notification-service",
        "service:application-integration:amazon-simple-notification-service",
        "application-integration",
        NodeKind::Queue,
    ),
    (
        "AWS::CloudFront::Distribution",
        "amazon-cloudfront",
        "service:networking-content-delivery:amazon-cloudfront",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::ApiGatewayV2::Api",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::ApiGateway::RestApi",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::IAM::Role",
        "aws-identity-and-access-management",
        "service:security-identity:aws-identity-and-access-management",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "AWS::IAM::Policy",
        "aws-identity-and-access-management",
        "service:security-identity:aws-identity-and-access-management",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "AWS::Logs::LogGroup",
        "amazon-cloudwatch",
        "service:management-tools:amazon-cloudwatch",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "AWS::CloudWatch::Alarm",
        "amazon-cloudwatch",
        "service:management-tools:amazon-cloudwatch",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "AWS::Events::Rule",
        "amazon-eventbridge",
        "service:application-integration:amazon-eventbridge",
        "application-integration",
        NodeKind::Service,
    ),
    (
        "AWS::Events::EventBus",
        "amazon-eventbridge",
        "service:application-integration:amazon-eventbridge",
        "application-integration",
        NodeKind::Service,
    ),
    (
        "AWS::SSM::Parameter",
        "aws-systems-manager",
        "service:management-tools:aws-systems-manager",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "AWS::EKS::Cluster",
        "amazon-elastic-kubernetes-service",
        "service:containers:amazon-elastic-kubernetes-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "AWS::WAFv2::WebACL",
        "aws-waf",
        "service:security-identity:aws-waf",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "AWS::Cognito::UserPool",
        "amazon-cognito",
        "service:security-identity:amazon-cognito",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "AWS::Bedrock::Guardrail",
        "amazon-bedrock",
        "service:artificial-intelligence:amazon-bedrock",
        "artificial-intelligence",
        NodeKind::Service,
    ),
];

pub(super) fn map_cfn_type(cfn_type: &str, props: &Value) -> Option<CfnMapping> {
    match cfn_type {
        "AWS::EC2::VPC" => Some(CfnMapping::Container(ContainerKind::Vpc)),
        "AWS::EC2::Subnet" => Some(CfnMapping::Container(
            if props.get("MapPublicIpOnLaunch").and_then(Value::as_bool) == Some(true) {
                ContainerKind::PublicSubnet
            } else {
                ContainerKind::PrivateSubnet
            },
        )),
        "AWS::EC2::SecurityGroup" => Some(CfnMapping::Container(ContainerKind::SecurityGroup)),
        "AWS::CloudFormation::Stack" => Some(CfnMapping::Container(ContainerKind::ComponentGroup)),
        other => CFN_NODE_MAPPINGS.iter().find(|(t, ..)| *t == other).map(
            |(_, slug, entry_id, category, kind)| CfnMapping::Node {
                slug,
                entry_id,
                category,
                kind: kind.clone(),
            },
        ),
    }
}

pub(super) fn collect_intrinsics(val: &Value, out: &mut Vec<Value>, depth: usize) {
    if depth > 16 || out.len() >= 32 {
        return;
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "Ref" || k.starts_with("Fn::") {
                    out.push(json!({ k: v }));
                } else {
                    collect_intrinsics(v, out, depth + 1);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_intrinsics(item, out, depth + 1);
            }
        }
        _ => {}
    }
}

pub(super) fn build_cfn_metadata(
    logical_id: &str,
    rtype: &str,
    entry: &Value,
    props: &Value,
    redactor: &Redactor,
) -> BTreeMap<String, Value> {
    let mut metadata = BTreeMap::new();
    metadata.insert("cfn_logical_id".to_string(), json!(logical_id));
    metadata.insert("cfn_resource_type".to_string(), json!(rtype));
    if let Some(cdk_path) = entry
        .get("Metadata")
        .and_then(|m| m.get("aws:cdk:path"))
        .and_then(Value::as_str)
    {
        metadata.insert("cdk_construct_path".to_string(), json!(cdk_path));
    }

    let mut intrinsics = Vec::new();
    collect_intrinsics(props, &mut intrinsics, 0);
    if !intrinsics.is_empty() {
        metadata.insert("opaque_intrinsics".to_string(), json!(intrinsics));
    }
    if let Some(enc) = props.get("StorageEncrypted").and_then(Value::as_bool) {
        metadata.insert("storage_encrypted".to_string(), json!(enc));
    }
    if let Some(maz) = props.get("MultiAZ").and_then(Value::as_bool) {
        metadata.insert("multi_az".to_string(), json!(maz));
    }
    if let Some(pub_db) = props.get("PubliclyAccessible").and_then(Value::as_bool) {
        metadata.insert("publicly_accessible".to_string(), json!(pub_db));
    }
    if let Some(pab) = props.get("PublicAccessBlockConfiguration") {
        let blocked = pab.get("BlockPublicAcls").and_then(Value::as_bool) == Some(true)
            && pab.get("BlockPublicPolicy").and_then(Value::as_bool) == Some(true);
        metadata.insert("public_access_block".to_string(), json!(blocked));
    }

    enrich_serverless_cfn_metadata(rtype, props, &mut metadata, redactor);
    super::edge::enrich_cfn_edge_genai_metadata(rtype, props, &mut metadata, redactor);
    metadata
}

fn enrich_serverless_cfn_metadata(
    rtype: &str,
    props: &Value,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    let mut consumed_keys: Vec<&str> = Vec::new();
    let mappings: &[(&str, &str)] = match rtype {
        "AWS::Events::Rule" => &[
            ("Name", "name"),
            ("Description", "description"),
            ("EventBusName", "event_bus_name"),
            ("EventPattern", "event_pattern"),
            ("ScheduleExpression", "schedule_expression"),
            ("State", "state"),
            ("Targets", "targets"),
        ],
        "AWS::CloudWatch::Alarm" => &[
            ("AlarmName", "alarm_name"),
            ("MetricName", "metric_name"),
            ("Namespace", "namespace"),
            ("Statistic", "statistic"),
            ("Period", "period"),
            ("EvaluationPeriods", "evaluation_periods"),
            ("Threshold", "threshold"),
            ("ComparisonOperator", "comparison_operator"),
            ("TreatMissingData", "treat_missing_data"),
            ("AlarmDescription", "alarm_description"),
            ("Dimensions", "dimensions"),
        ],
        "AWS::Logs::LogGroup" => &[
            ("LogGroupName", "log_group_name"),
            ("RetentionInDays", "retention_in_days"),
            ("KmsKeyId", "kms_key_id"),
        ],
        "AWS::SSM::Parameter" => &[
            ("Name", "name"),
            ("Type", "parameter_type"),
            ("Description", "description"),
            ("Tier", "tier"),
            ("DataType", "data_type"),
        ],
        _ => &[],
    };

    for (cfn_k, norm_k) in mappings {
        if let Some(v) = props.get(*cfn_k) {
            let mut cloned = v.clone();
            redactor.redact_json_value(&mut cloned);
            metadata.insert((*norm_k).to_string(), cloned);
            consumed_keys.push(*cfn_k);
        }
    }
    if rtype == "AWS::SSM::Parameter" {
        if let Some(val) = props.get("Value") {
            let mut cloned = val.clone();
            redactor.redact_json_value(&mut cloned);
            if cloned.is_string() {
                metadata.insert("value_ref".to_string(), json!("[REDACTED_SSM_VALUE]"));
            } else {
                metadata.insert("value_ref".to_string(), cloned);
            }
            consumed_keys.push("Value");
        }
    }

    if !mappings.is_empty() {
        if let Some(obj) = props.as_object() {
            let mut opaque = Map::new();
            for (k, v) in obj {
                if !consumed_keys.contains(&k.as_str()) {
                    let mut cloned = v.clone();
                    redactor.redact_json_value(&mut cloned);
                    opaque.insert(k.clone(), cloned);
                }
            }
            if !opaque.is_empty() {
                metadata.insert("opaque_properties".to_string(), Value::Object(opaque));
            }
        }
    }
}

pub(super) fn extract_depends_on(entry: &Value) -> Vec<String> {
    let mut deps = Vec::new();
    if let Some(d) = entry.get("DependsOn") {
        if let Some(s) = d.as_str() {
            deps.push(s.to_string());
        } else if let Some(arr) = d.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    deps.push(s.to_string());
                }
            }
        }
    }
    deps
}
