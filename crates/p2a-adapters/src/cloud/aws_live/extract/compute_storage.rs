//! Extraction helpers for AWS compute, storage, and serverless discovery actions
//! (EC2 Instances, S3, Lambda, Lambda Event Sources, ECS/Fargate, EKS).

use std::collections::BTreeMap;

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::{json, Value};

use super::accumulator::{
    array_at, insert_str_attr, insert_u64_attr, str_field, u64_field, ExtractionAccumulator,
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
            name: super::accumulator::extract_tag_name(inst).unwrap_or_else(|| id.to_string()),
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

fn ecs_service_uses_fargate(svc: &Value) -> bool {
    if str_field(svc, &["launchType", "LaunchType"])
        .is_some_and(|lt| lt.eq_ignore_ascii_case("FARGATE"))
    {
        return true;
    }
    array_at(
        svc,
        &[&["capacityProviderStrategy", "CapacityProviderStrategy"]],
    )
    .is_some_and(|arr| {
        arr.iter().any(|item| {
            str_field(item, &["capacityProvider", "CapacityProvider"])
                .is_some_and(|cp| cp.to_ascii_lowercase().contains("fargate"))
        })
    })
}

pub(super) fn extract_ecs_services(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    if let Some(arr) = array_at(val, &[&["services"], &["Services"]]) {
        for svc in arr {
            let Some(arn) = str_field(svc, &["serviceArn", "ServiceArn"]) else {
                continue;
            };
            let name = svc
                .get("serviceName")
                .or_else(|| svc.get("ServiceName"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| arn.rsplit('/').next().unwrap_or(arn).to_string());
            let mut attrs = BTreeMap::new();
            insert_str_attr(
                &mut attrs,
                "launch_type",
                str_field(svc, &["launchType", "LaunchType"]),
            );
            insert_u64_attr(
                &mut attrs,
                "desired_count",
                u64_field(svc, &["desiredCount", "DesiredCount"]),
            );
            let (kind_a, kind_b) = if ecs_service_uses_fargate(svc) {
                ("fargate", "service")
            } else {
                ("ecs", "service")
            };
            acc.push_ext(
                arn.to_string(),
                Some(arn.to_string()),
                (kind_a, kind_a, kind_b),
                name,
                attrs,
            );
        }
        return;
    }
    for arn_val in val
        .get("serviceArns")
        .or_else(|| val.get("ServiceArns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(arn) = arn_val.as_str().filter(|s| !s.is_empty()) {
            let name = arn.rsplit('/').next().unwrap_or(arn).to_string();
            acc.push_ext(
                arn.to_string(),
                Some(arn.to_string()),
                ("ecs", "ecs", "service"),
                name,
                BTreeMap::new(),
            );
        }
    }
}

pub(super) fn extract_eks_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for c in array_at(val, &[&["clusters"]]).into_iter().flatten() {
        if let Some(name) = c.as_str().filter(|s| !s.is_empty()) {
            acc.push_ext(
                format!("eks:{name}"),
                None,
                ("eks", "eks", "cluster"),
                name.to_string(),
                BTreeMap::new(),
            );
        }
    }
}
