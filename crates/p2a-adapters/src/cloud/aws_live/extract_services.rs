//! Extraction helpers for AWS compute, storage, database, and messaging discovery actions
//! (EC2 Instances, RDS, S3, Lambda, ECS, DynamoDB, SQS, SNS).

use std::collections::BTreeMap;

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::{json, Value};

use super::discovery_extract::{
    array_at, bool_field, extract_tag_name, insert_bool_attr, insert_str_attr, insert_u64_attr,
    str_field, u64_field, ExtractionAccumulator,
};

fn push_ec2_instance(acc: &mut ExtractionAccumulator<'_>, inst: &Value) {
    let Some(id) = str_field(inst, &["InstanceId", "instanceId"]) else {
        return;
    };
    let mut attributes = BTreeMap::new();
    insert_str_attr(
        &mut attributes,
        "instance_type",
        str_field(inst, &["InstanceType", "instanceType"]),
    );
    insert_str_attr(
        &mut attributes,
        "availability_zone",
        inst.get("Placement")
            .or_else(|| inst.get("placement"))
            .and_then(|p| str_field(p, &["AvailabilityZone", "availabilityZone"])),
    );
    acc.push_resource(
        DiscoveredResource {
            resource_id: id.to_string(),
            arn: None,
            resource_kind: "ec2".to_string(),
            catalog_entry_id: None,
            name: extract_tag_name(inst).unwrap_or_else(|| id.to_string()),
            region: acc.region.to_string(),
            vpc_id: str_field(inst, &["VpcId", "vpcId"]).map(str::to_string),
            subnet_id: str_field(inst, &["SubnetId", "subnetId"]).map(str::to_string),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes,
        }
        .with_cloud_resource_kind("ec2", "instance"),
    );
}

pub(super) fn extract_ec2_instances(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for inst in array_at(val, &[&["Instances"]]).into_iter().flatten() {
        push_ec2_instance(acc, inst);
    }
    for res in array_at(
        val,
        &[
            &["Reservations"],
            &["DescribeInstancesResponse", "reservationSet", "item"],
        ],
    )
    .into_iter()
    .flatten()
    {
        for inst in array_at(res, &[&["Instances"], &["instancesSet", "item"]])
            .into_iter()
            .flatten()
        {
            push_ec2_instance(acc, inst);
        }
    }
}

pub(super) fn extract_rds_instances(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for db in array_at(
        val,
        &[
            &["DBInstances"],
            &[
                "DescribeDBInstancesResponse",
                "DescribeDBInstancesResult",
                "DBInstances",
                "DBInstance",
            ],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(id) = str_field(db, &["DBInstanceIdentifier"]) else {
            continue;
        };
        let vpc_id = str_field(db, &["VpcId"])
            .or_else(|| {
                db.get("DBSubnetGroup")
                    .and_then(|g| str_field(g, &["VpcId"]))
            })
            .map(str::to_string);
        let subnet_id = str_field(db, &["SubnetId"])
            .or_else(|| {
                db.get("DBSubnetGroup")
                    .and_then(|g| {
                        array_at(
                            g,
                            &[&["Subnets", "Subnet"], &["Subnets", "member"], &["Subnets"]],
                        )
                    })
                    .and_then(|arr| arr.first())
                    .and_then(|s| str_field(s, &["SubnetIdentifier", "SubnetId"]))
            })
            .map(str::to_string);
        let mut attributes = BTreeMap::new();
        insert_bool_attr(&mut attributes, "multi_az", bool_field(db, &["MultiAZ"]));
        if let Some(enc) = bool_field(db, &["StorageEncrypted"]) {
            attributes.insert("encrypted".to_string(), json!(enc));
            attributes.insert("storage_encrypted".to_string(), json!(enc));
        }
        if let Some(days) = u64_field(db, &["BackupRetentionPeriod"]) {
            attributes.insert("backup_retention_days".to_string(), json!(days));
            attributes.insert("backup_retention_period".to_string(), json!(days));
        }
        insert_bool_attr(
            &mut attributes,
            "publicly_accessible",
            bool_field(db, &["PubliclyAccessible"]),
        );
        insert_str_attr(&mut attributes, "kms_key_id", str_field(db, &["KmsKeyId"]));
        insert_str_attr(
            &mut attributes,
            "instance_class",
            str_field(db, &["DBInstanceClass"]),
        );
        insert_str_attr(&mut attributes, "engine", str_field(db, &["Engine"]));
        acc.push_resource(
            DiscoveredResource {
                resource_id: id.to_string(),
                arn: str_field(db, &["DBInstanceArn"]).map(str::to_string),
                resource_kind: "rds".to_string(),
                catalog_entry_id: None,
                name: id.to_string(),
                region: acc.region.to_string(),
                vpc_id,
                subnet_id,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("rds", "db_instance"),
        );
    }
}

pub(super) fn extract_s3_buckets(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for b in array_at(
        val,
        &[
            &["Buckets"],
            &["ListAllMyBucketsResult", "Buckets", "Bucket"],
            &["Buckets", "Bucket"],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(name) = str_field(b, &["Name"]) else {
            continue;
        };
        acc.push_resource(
            DiscoveredResource {
                resource_id: format!("s3:{name}"),
                arn: Some(format!("arn:aws:s3:::{name}")),
                resource_kind: "s3".to_string(),
                catalog_entry_id: None,
                name: name.to_string(),
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("s3", "bucket"),
        );
    }
}

pub(super) fn extract_lambda_functions(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for f in val
        .get("Functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = str_field(f, &["FunctionName"]) else {
            continue;
        };
        let id = str_field(f, &["FunctionArn"]).unwrap_or(name).to_string();
        let mut attributes = BTreeMap::new();
        if let Some(target_arn) = f
            .get("DeadLetterConfig")
            .and_then(|d| str_field(d, &["TargetArn"]))
        {
            attributes.insert("dead_letter_target_arn".to_string(), json!(target_arn));
            attributes.insert("has_dlq".to_string(), json!(true));
        }
        insert_str_attr(&mut attributes, "kms_key_id", str_field(f, &["KMSKeyArn"]));
        insert_str_attr(&mut attributes, "runtime", str_field(f, &["Runtime"]));
        insert_u64_attr(
            &mut attributes,
            "memory_size",
            u64_field(f, &["MemorySize"]),
        );
        insert_u64_attr(&mut attributes, "timeout", u64_field(f, &["Timeout"]));
        if let Some(arch) = f
            .get("Architectures")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            attributes.insert("architecture".to_string(), json!(arch));
        }
        acc.push_resource(
            DiscoveredResource {
                resource_id: id,
                arn: str_field(f, &["FunctionArn"]).map(str::to_string),
                resource_kind: "lambda".to_string(),
                catalog_entry_id: None,
                name: name.to_string(),
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("lambda", "function"),
        );
    }
}

pub(super) fn extract_lambda_event_sources(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for m in val
        .get("EventSourceMappings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let from = str_field(m, &["EventSourceArn"]).unwrap_or_default();
        let to = str_field(m, &["FunctionArn"]).unwrap_or_default();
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
            acc.push_resource(
                DiscoveredResource {
                    resource_id: arn.to_string(),
                    arn: Some(arn.to_string()),
                    resource_kind: "ecs".to_string(),
                    catalog_entry_id: None,
                    name,
                    region: acc.region.to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                }
                .with_cloud_resource_kind("ecs", "service"),
            );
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
            acc.push_resource(
                DiscoveredResource {
                    resource_id: format!("ddb:{name}"),
                    arn: None,
                    resource_kind: "dynamodb".to_string(),
                    catalog_entry_id: None,
                    name: name.to_string(),
                    region: acc.region.to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                }
                .with_cloud_resource_kind("dynamodb", "table"),
            );
        }
    }
    let table_objs: Vec<&Value> = val
        .get("Tables")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_else(|| val.get("Table").into_iter().collect());
    for tbl in table_objs {
        let Some(name) = str_field(tbl, &["TableName"]) else {
            continue;
        };
        let mut attributes = BTreeMap::new();
        if let Some(sse) = tbl.get("SSEDescription") {
            match str_field(sse, &["Status"]) {
                Some(s) if s.eq_ignore_ascii_case("ENABLED") => {
                    attributes.insert("encrypted".to_string(), json!(true));
                }
                Some(s) if s.eq_ignore_ascii_case("DISABLED") => {
                    attributes.insert("encrypted".to_string(), json!(false));
                }
                _ => {}
            }
            insert_str_attr(
                &mut attributes,
                "kms_key_id",
                str_field(sse, &["KMSMasterKeyArn"]),
            );
        }
        if let Some(pitr_status) = tbl
            .get("PointInTimeRecoveryDescription")
            .and_then(|p| str_field(p, &["PointInTimeRecoveryStatus"]))
        {
            if pitr_status.eq_ignore_ascii_case("ENABLED") {
                attributes.insert("pitr_enabled".to_string(), json!(true));
            } else if pitr_status.eq_ignore_ascii_case("DISABLED") {
                attributes.insert("pitr_enabled".to_string(), json!(false));
            }
        }
        acc.push_resource(
            DiscoveredResource {
                resource_id: format!("ddb:{name}"),
                arn: str_field(tbl, &["TableArn"]).map(str::to_string),
                resource_kind: "dynamodb".to_string(),
                catalog_entry_id: None,
                name: name.to_string(),
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes,
            }
            .with_cloud_resource_kind("dynamodb", "table"),
        );
    }
}

pub(super) fn extract_sqs_queues(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for q in array_at(
        val,
        &[
            &["QueueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "queueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "QueueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "QueueUrl"],
        ],
    )
    .into_iter()
    .flatten()
    {
        if let Some(url) = q.as_str().filter(|s| !s.is_empty()) {
            let name = url.rsplit('/').next().unwrap_or(url).to_string();
            acc.push_resource(
                DiscoveredResource {
                    resource_id: url.to_string(),
                    arn: Some(url.to_string()),
                    resource_kind: "sqs".to_string(),
                    catalog_entry_id: None,
                    name,
                    region: acc.region.to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                }
                .with_cloud_resource_kind("sqs", "queue"),
            );
        }
    }
}

pub(super) fn extract_sns_topics(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for topic in array_at(
        val,
        &[
            &["Topics"],
            &["ListTopicsResponse", "ListTopicsResult", "topics"],
            &["ListTopicsResponse", "ListTopicsResult", "Topics", "member"],
            &["ListTopicsResponse", "ListTopicsResult", "Topics"],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(arn) = str_field(topic, &["TopicArn", "topicArn"]) else {
            continue;
        };
        let name = arn.rsplit(':').next().unwrap_or(arn).to_string();
        acc.push_resource(
            DiscoveredResource {
                resource_id: arn.to_string(),
                arn: Some(arn.to_string()),
                resource_kind: "sns".to_string(),
                catalog_entry_id: None,
                name,
                region: acc.region.to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("sns", "topic"),
        );
    }
}
