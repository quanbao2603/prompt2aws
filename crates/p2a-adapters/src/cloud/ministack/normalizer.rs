use std::collections::BTreeMap;

use p2a_ports::DiscoveredResource;
use serde_json::Value;

use super::actions::MiniStackAction;

fn extract_tag_name(val: &Value) -> Option<String> {
    val.get("Tags").and_then(Value::as_array).and_then(|tags| {
        tags.iter().find_map(|t| {
            (t.get("Key").and_then(Value::as_str) == Some("Name"))
                .then(|| t.get("Value").and_then(Value::as_str).map(str::to_string))
                .flatten()
        })
    })
}

pub(super) fn extract_ministack_action(
    action: MiniStackAction,
    val: &Value,
    region: &str,
    cap: usize,
    out: &mut Vec<DiscoveredResource>,
    truncated: &mut bool,
) {
    let items = |k: &str| val.get(k).and_then(Value::as_array).into_iter().flatten();
    let mut emit = |id: String,
                    arn: Option<String>,
                    kind: &str,
                    cloud_kind: Option<(&str, &str)>,
                    name: String,
                    vpc: Option<String>,
                    sub: Option<String>,
                    pub_sub: Option<bool>| {
        if out.len() >= cap {
            *truncated = true;
            return;
        }
        let mut resource = DiscoveredResource {
            resource_id: id,
            arn,
            resource_kind: kind.to_string(),
            catalog_entry_id: None,
            name,
            region: region.to_string(),
            vpc_id: vpc,
            subnet_id: sub,
            is_public_subnet: pub_sub,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        };
        if let Some((svc, k)) = cloud_kind {
            resource.set_cloud_resource_kind(svc, k);
        }
        out.push(resource);
    };

    match action {
        MiniStackAction::Ec2DescribeVpcs => {
            for v in items("Vpcs") {
                let id = v.get("VpcId").and_then(Value::as_str).unwrap_or_default();
                if !id.is_empty() {
                    emit(
                        id.to_string(),
                        None,
                        "vpc",
                        None,
                        extract_tag_name(v).unwrap_or_else(|| id.to_string()),
                        Some(id.to_string()),
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::Ec2DescribeSubnets => {
            for s in items("Subnets") {
                let id = s
                    .get("SubnetId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !id.is_empty() {
                    emit(
                        id.to_string(),
                        None,
                        "subnet",
                        None,
                        extract_tag_name(s).unwrap_or_else(|| id.to_string()),
                        s.get("VpcId").and_then(Value::as_str).map(str::to_string),
                        Some(id.to_string()),
                        s.get("MapPublicIpOnLaunch").and_then(Value::as_bool),
                    );
                }
            }
        }
        MiniStackAction::Ec2DescribeInstances => {
            let flat = items("Instances");
            let nested = items("Reservations").flat_map(|r| {
                r.get("Instances")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
            });
            for inst in flat.chain(nested) {
                let id = inst
                    .get("InstanceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !id.is_empty() {
                    emit(
                        id.to_string(),
                        None,
                        "ec2",
                        Some(("ec2", "instance")),
                        extract_tag_name(inst).unwrap_or_else(|| id.to_string()),
                        inst.get("VpcId")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        inst.get("SubnetId")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        None,
                    );
                }
            }
        }
        MiniStackAction::SnsListTopics => {
            for t in items("Topics") {
                if let Some(arn) = t
                    .get("TopicArn")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let name = arn.rsplit(':').next().unwrap_or(arn).to_string();
                    emit(
                        arn.to_string(),
                        Some(arn.to_string()),
                        "sns",
                        Some(("sns", "topic")),
                        name,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::S3ListBuckets => {
            for b in items("Buckets") {
                let name = b.get("Name").and_then(Value::as_str).unwrap_or_default();
                if !name.is_empty() {
                    emit(
                        format!("s3:{name}"),
                        Some(format!("arn:aws:s3:::{name}")),
                        "s3",
                        Some(("s3", "bucket")),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::DynamoDbListTables => {
            for t in items("TableNames") {
                if let Some(name) = t.as_str().filter(|s| !s.is_empty()) {
                    emit(
                        format!("ddb:{name}"),
                        None,
                        "dynamodb",
                        Some(("dynamodb", "table")),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::SqsListQueues => {
            for q in items("QueueUrls") {
                if let Some(url) = q.as_str().filter(|s| !s.is_empty()) {
                    let name = url.rsplit('/').next().unwrap_or(url).to_string();
                    emit(
                        url.to_string(),
                        Some(url.to_string()),
                        "sqs",
                        Some(("sqs", "queue")),
                        name,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::LambdaListFunctions => {
            for f in items("Functions") {
                let name = f
                    .get("FunctionName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !name.is_empty() {
                    let arn = f
                        .get("FunctionArn")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let id = arn.clone().unwrap_or_else(|| name.to_string());
                    emit(
                        id,
                        arn,
                        "lambda",
                        Some(("lambda", "function")),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::EcsListClusters => {
            for c in val
                .get("clusterArns")
                .or_else(|| val.get("ClusterArns"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(arn) = c.as_str().filter(|s| !s.is_empty()) {
                    let name = arn.rsplit('/').next().unwrap_or(arn).to_string();
                    emit(
                        arn.to_string(),
                        Some(arn.to_string()),
                        "ecs",
                        Some(("ecs", "service")),
                        name,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
    }
}
