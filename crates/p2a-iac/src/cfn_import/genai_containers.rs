use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Node};
use serde_json::{json, Map, Value};

use super::edge::extract_ref_or_att;
use crate::descriptors::{by_cfn_type, AwsResourceKey};
use crate::model_helpers::is_placeholder_value;

pub(super) fn wire_cfn_containers_relationships(
    resources_map: &Map<String, Value>,
    logical_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    resolve_cfn_container_subnets(resources_map, logical_to_id, containers, nodes);

    for entry in resources_map.values() {
        let rtype = entry.get("Type").and_then(Value::as_str).unwrap_or("");
        let props = entry.get("Properties").unwrap_or(&Value::Null);
        match by_cfn_type(rtype).map(|d| d.key) {
            Some(AwsResourceKey::EcsService) => {
                wire_cfn_ecs_service_to_cluster(props, logical_to_id, containers, nodes);
            }
            Some(AwsResourceKey::EksNodeGroup) => {
                wire_cfn_eks_nodegroup(props, logical_to_id, containers, nodes);
            }
            _ => {}
        }
    }
}

fn resolve_cfn_container_subnets(
    resources_map: &Map<String, Value>,
    logical_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    for (lid, entry) in resources_map {
        let rtype = entry.get("Type").and_then(Value::as_str).unwrap_or("");
        let props = entry.get("Properties").unwrap_or(&Value::Null);
        let raw_arr = match by_cfn_type(rtype).map(|d| d.key) {
            Some(AwsResourceKey::EksCluster) => props
                .get("ResourcesVpcConfig")
                .and_then(|v| v.get("SubnetIds"))
                .and_then(Value::as_array),
            Some(AwsResourceKey::EcsService) => props
                .get("NetworkConfiguration")
                .and_then(|v| v.get("AwsvpcConfiguration"))
                .and_then(|v| v.get("Subnets"))
                .and_then(Value::as_array),
            _ => None,
        };
        let Some(arr) = raw_arr else { continue };
        let Some(node_id) = logical_to_id.get(lid) else {
            continue;
        };
        let (sub_ids, az_count) = collect_subnet_ids_and_azs(arr, logical_to_id, containers);
        if let Some(node) = nodes.iter_mut().find(|n| n.id == *node_id) {
            if !sub_ids.is_empty() {
                node.metadata
                    .insert("subnet_ids".to_string(), json!(sub_ids));
            }
            if az_count > 0 {
                node.metadata
                    .insert("az_count".to_string(), json!(az_count));
                node.metadata
                    .insert("multi_az".to_string(), json!(az_count >= 2));
            }
        }
    }
}

fn wire_cfn_ecs_service_to_cluster(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    let Some(cl_lid) = props.get("Cluster").and_then(extract_ref_or_att) else {
        return;
    };
    let Some(cl_id) = logical_to_id.get(cl_lid) else {
        return;
    };
    let dc = props.get("DesiredCount").and_then(Value::as_u64);
    let subs = props
        .get("NetworkConfiguration")
        .and_then(|v| v.get("AwsvpcConfiguration"))
        .and_then(|v| v.get("Subnets"))
        .and_then(Value::as_array);
    let (sub_ids, az_count) = subs
        .map(|a| collect_subnet_ids_and_azs(a, logical_to_id, containers))
        .unwrap_or_default();
    if let Some(cl_node) = nodes.iter_mut().find(|n| n.id == *cl_id) {
        if let Some(d) = dc {
            cl_node
                .metadata
                .insert("desired_count".to_string(), json!(d));
        }
        if !sub_ids.is_empty() {
            cl_node
                .metadata
                .insert("subnet_ids".to_string(), json!(sub_ids));
        }
        if az_count > 0 {
            cl_node
                .metadata
                .insert("az_count".to_string(), json!(az_count));
            cl_node
                .metadata
                .insert("multi_az".to_string(), json!(az_count >= 2));
        }
    }
}

fn wire_cfn_eks_nodegroup(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    let Some(cl_lid) = props.get("ClusterName").and_then(extract_ref_or_att) else {
        return;
    };
    let Some(cl_id) = logical_to_id.get(cl_lid) else {
        return;
    };
    let dc = props
        .get("ScalingConfig")
        .and_then(|s| s.get("DesiredSize"))
        .and_then(Value::as_u64);
    let (sub_ids, az_count) = props
        .get("Subnets")
        .and_then(Value::as_array)
        .map(|a| collect_subnet_ids_and_azs(a, logical_to_id, containers))
        .unwrap_or_default();
    if let Some(cluster_node) = nodes.iter_mut().find(|n| n.id == *cl_id) {
        if let Some(d) = dc {
            cluster_node
                .metadata
                .insert("desired_count".to_string(), json!(d));
        }
        if !sub_ids.is_empty() && !cluster_node.metadata.contains_key("subnet_ids") {
            cluster_node
                .metadata
                .insert("subnet_ids".to_string(), json!(sub_ids));
        }
        if az_count > 0 && !cluster_node.metadata.contains_key("az_count") {
            cluster_node
                .metadata
                .insert("az_count".to_string(), json!(az_count));
            cluster_node
                .metadata
                .insert("multi_az".to_string(), json!(az_count >= 2));
        }
    }
}

fn collect_subnet_ids_and_azs(
    arr: &[Value],
    logical_to_id: &BTreeMap<String, String>,
    containers: &[Container],
) -> (Vec<String>, usize) {
    let mut sub_ids = Vec::new();
    let mut azs = BTreeSet::new();
    for item in arr {
        if let Some(lid) = extract_ref_or_att(item) {
            if let Some(cid) = logical_to_id.get(lid) {
                sub_ids.push(cid.clone());
                if let Some(az) = containers
                    .iter()
                    .find(|c| c.id == *cid)
                    .and_then(|c| c.metadata.get("availability_zone"))
                    .and_then(Value::as_str)
                {
                    azs.insert(az.to_string());
                }
            }
        } else if let Some(s) = item.as_str() {
            if !is_placeholder_value(s) {
                sub_ids.push(s.to_string());
            }
        }
    }
    (sub_ids, azs.len())
}
