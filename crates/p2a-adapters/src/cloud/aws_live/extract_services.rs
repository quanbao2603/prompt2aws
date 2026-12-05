//! Extraction helpers for AWS compute, storage, database, and messaging discovery actions
//! (EC2 Instances, RDS, S3, Lambda, ECS, DynamoDB, SQS, SNS).

use std::collections::BTreeMap;

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::Value;

use super::discovery_extract::{extract_tag_name, ExtractionAccumulator};

pub(super) fn extract_ec2_instances(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for inst in val
        .get("Instances")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = inst
            .get("InstanceId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "ec2".to_string(),
            catalog_entry_id: Some("service:compute:amazon-ec2".to_string()),
            name: extract_tag_name(inst).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id: inst
                .get("VpcId")
                .and_then(Value::as_str)
                .map(str::to_string),
            subnet_id: inst
                .get("SubnetId")
                .and_then(Value::as_str)
                .map(str::to_string),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_rds_instances(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for db in val
        .get("DBInstances")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = db
            .get("DBInstanceIdentifier")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        acc.push_resource(DiscoveredResource {
            resource_id: id.to_string(),
            arn: db
                .get("DBInstanceArn")
                .and_then(Value::as_str)
                .map(str::to_string),
            resource_kind: "rds".to_string(),
            catalog_entry_id: Some("service:databases:amazon-rds".to_string()),
            name: id.to_string(),
            region: acc.region.to_string(),
            vpc_id: db.get("VpcId").and_then(Value::as_str).map(str::to_string),
            subnet_id: db
                .get("SubnetId")
                .and_then(Value::as_str)
                .map(str::to_string),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_s3_buckets(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for b in val
        .get("Buckets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = b.get("Name").and_then(Value::as_str).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        acc.push_resource(DiscoveredResource {
            resource_id: format!("s3:{name}"),
            arn: Some(format!("arn:aws:s3:::{name}")),
            resource_kind: "s3".to_string(),
            catalog_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
            name: name.to_string(),
            region: acc.region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_lambda_functions(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for f in val
        .get("Functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = f
            .get("FunctionName")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let id = f
            .get("FunctionArn")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_string();
        acc.push_resource(DiscoveredResource {
            resource_id: id,
            arn: f
                .get("FunctionArn")
                .and_then(Value::as_str)
                .map(str::to_string),
            resource_kind: "lambda".to_string(),
            catalog_entry_id: Some("service:compute:aws-lambda".to_string()),
            name: name.to_string(),
            region: acc.region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}

pub(super) fn extract_lambda_event_sources(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for m in val
        .get("EventSourceMappings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let from = m
            .get("EventSourceArn")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let to = m
            .get("FunctionArn")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !from.is_empty() && !to.is_empty() {
            acc.relations.push(DiscoveredRelation {
                from_resource_id: from.to_string(),
                to_resource_id: to.to_string(),
                label: Some("Event Source".to_string()),
                protocol: Some("ASYNC".to_string()),
            });
        }
    }
}

pub(super) fn extract_ecs_services(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for arn_val in val
        .get("serviceArns")
        .or_else(|| val.get("ServiceArns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(arn) = arn_val.as_str().filter(|s| !s.is_empty()) {
            let name = arn.rsplit('/').next().unwrap_or(arn).to_string();
            acc.push_resource(DiscoveredResource {
                resource_id: arn.to_string(),
                arn: Some(arn.to_string()),
                resource_kind: "ecs".to_string(),
                catalog_entry_id: Some(
                    "service:containers:amazon-elastic-container-service".to_string(),
                ),
                name,
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            });
        }
    }
}

pub(super) fn extract_dynamodb_tables(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for t in val
        .get("TableNames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(name) = t.as_str().filter(|s| !s.is_empty()) {
            acc.push_resource(DiscoveredResource {
                resource_id: format!("ddb:{name}"),
                arn: None,
                resource_kind: "dynamodb".to_string(),
                catalog_entry_id: Some("service:databases:amazon-dynamodb".to_string()),
                name: name.to_string(),
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            });
        }
    }
}

pub(super) fn extract_sqs_queues(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for q in val
        .get("QueueUrls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(url) = q.as_str().filter(|s| !s.is_empty()) {
            let name = url.rsplit('/').next().unwrap_or(url).to_string();
            acc.push_resource(DiscoveredResource {
                resource_id: url.to_string(),
                arn: Some(url.to_string()),
                resource_kind: "sqs".to_string(),
                catalog_entry_id: Some(
                    "service:application-integration:amazon-simple-queue-service".to_string(),
                ),
                name,
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            });
        }
    }
}

pub(super) fn extract_sns_topics(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for topic in val
        .get("Topics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let arn = topic
            .get("TopicArn")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if arn.is_empty() {
            continue;
        }
        let name = arn.rsplit(':').next().unwrap_or(arn).to_string();
        acc.push_resource(DiscoveredResource {
            resource_id: arn.to_string(),
            arn: Some(arn.to_string()),
            resource_kind: "sns".to_string(),
            catalog_entry_id: Some(
                "service:application-integration:amazon-simple-notification-service".to_string(),
            ),
            name,
            region: acc.region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
}
