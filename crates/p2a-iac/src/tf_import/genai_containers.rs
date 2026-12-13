use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Node, NodeKind};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::builder::ParsedTfResource;
use super::edge::{extract_hcl_nested_str, extract_hcl_nested_u64, find_ref_addr};
use crate::hcl_emit::is_placeholder_value;
use crate::mapping::{build_imported_node, ImportedNodeSpec};

pub(super) fn apply_genai_containers_companion_wiring(
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut Vec<Node>,
    redactor: &Redactor,
) {
    resolve_container_subnets_and_azs(parsed_resources, addr_to_id, containers, nodes);

    for res in parsed_resources {
        match res.rtype.as_str() {
            "aws_ecs_service" => {
                sync_ecs_service_to_cluster(res, addr_to_id, containers, nodes);
            }
            "aws_eks_node_group" => {
                sync_eks_nodegroup_to_cluster(res, addr_to_id, containers, nodes);
            }
            "aws_bedrock_guardrail" => {
                apply_bedrock_guardrail(res, addr_to_id, nodes, redactor);
            }
            "aws_bedrock_model_invocation_logging_configuration" => {
                apply_bedrock_logging(res, addr_to_id, nodes, redactor);
            }
            _ => {}
        }
    }
}

fn resolve_container_subnets_and_azs(
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    for res in parsed_resources {
        if !matches!(
            res.rtype.as_str(),
            "aws_eks_cluster" | "aws_ecs_cluster" | "aws_ecs_service"
        ) {
            continue;
        }
        let Some(node_id) = addr_to_id.get(&res.addr) else {
            continue;
        };
        let (subnet_ids, azs) = collect_subnet_refs(&res.body, addr_to_id, containers);
        if let Some(node) = nodes.iter_mut().find(|n| n.id == *node_id) {
            if !subnet_ids.is_empty() {
                node.metadata
                    .insert("subnet_ids".to_string(), json!(subnet_ids));
            }
            if !azs.is_empty() {
                node.metadata
                    .insert("az_count".to_string(), json!(azs.len()));
            }
        }
    }
}

fn sync_ecs_service_to_cluster(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    let Some((_, cluster_id)) = find_ref_addr(&res.body, addr_to_id, "aws_ecs_cluster.") else {
        return;
    };
    let svc_id = addr_to_id.get(&res.addr).cloned();
    let dc = extract_hcl_nested_u64(&res.body, "desired_count");
    let (sub_ids, azs) = collect_subnet_refs(&res.body, addr_to_id, containers);

    for target in nodes
        .iter_mut()
        .filter(|n| n.id == cluster_id || svc_id.as_deref() == Some(n.id.as_str()))
    {
        if let Some(d) = dc {
            target
                .metadata
                .entry("desired_count".to_string())
                .or_insert_with(|| json!(d));
        }
        if !sub_ids.is_empty() {
            target
                .metadata
                .entry("subnet_ids".to_string())
                .or_insert_with(|| json!(sub_ids));
        }
        if !azs.is_empty() {
            target
                .metadata
                .entry("az_count".to_string())
                .or_insert_with(|| json!(azs.len()));
        }
    }
}

fn sync_eks_nodegroup_to_cluster(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    containers: &[Container],
    nodes: &mut [Node],
) {
    let Some((_, cluster_id)) = find_ref_addr(&res.body, addr_to_id, "aws_eks_cluster.") else {
        return;
    };
    let dc = extract_hcl_nested_u64(&res.body, "desired_size");
    let (sub_ids, azs) = collect_subnet_refs(&res.body, addr_to_id, containers);

    if let Some(cluster_node) = nodes.iter_mut().find(|n| n.id == cluster_id) {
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
        if !azs.is_empty() && !cluster_node.metadata.contains_key("az_count") {
            cluster_node
                .metadata
                .insert("az_count".to_string(), json!(azs.len()));
        }
    }
}

fn collect_subnet_refs(
    body: &str,
    addr_to_id: &BTreeMap<String, String>,
    containers: &[Container],
) -> (Vec<String>, BTreeSet<String>) {
    let mut sub_ids = Vec::new();
    let mut azs = BTreeSet::new();
    for (addr, cid) in addr_to_id {
        if addr.starts_with("aws_subnet.") && body.contains(addr.as_str()) {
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
    }
    (sub_ids, azs)
}

fn is_bedrock_node(node: &Node) -> bool {
    node.catalog_ref
        .as_ref()
        .is_some_and(|c| c.slug == "amazon-bedrock")
}

fn apply_bedrock_guardrail(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut Vec<Node>,
    redactor: &Redactor,
) {
    let gr_name = res
        .attrs
        .get("name")
        .map(|s| redactor.redact_text(s.trim_matches('"')).0)
        .filter(|s| !is_placeholder_value(s))
        .unwrap_or_else(|| res.rname.clone());
    let mut targets: Vec<&mut Node> = nodes.iter_mut().filter(|n| is_bedrock_node(n)).collect();
    if targets.is_empty() {
        if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
            let mut meta = BTreeMap::new();
            meta.insert("terraform_address".to_string(), json!(res.addr));
            meta.insert("terraform_guardrail_type".to_string(), json!(res.rtype));
            meta.insert("guardrails_enabled".to_string(), json!(true));
            meta.insert("guardrail_id".to_string(), json!(gr_name));
            let mut node = build_imported_node(
                stable_id,
                ImportedNodeSpec {
                    slug: "amazon-bedrock",
                    entry_id: "service:artificial-intelligence:amazon-bedrock",
                    category: "artificial-intelligence",
                    kind: NodeKind::Service,
                },
                &res.rname,
                &res.rtype,
                meta,
                None,
            );
            node.iac = None;
            nodes.push(node);
        }
        return;
    }
    for n in targets.iter_mut() {
        n.metadata
            .insert("guardrails_enabled".to_string(), json!(true));
        n.metadata
            .insert("guardrail_id".to_string(), json!(gr_name.clone()));
    }
}

fn apply_bedrock_logging(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut Vec<Node>,
    redactor: &Redactor,
) {
    let dest = extract_hcl_nested_str(&res.body, "log_group_name")
        .or_else(|| extract_hcl_nested_str(&res.body, "bucket_name"))
        .map(|s| redactor.redact_text(&s).0);
    let mut targets: Vec<&mut Node> = nodes.iter_mut().filter(|n| is_bedrock_node(n)).collect();
    if targets.is_empty() {
        if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
            let mut meta = BTreeMap::new();
            meta.insert("terraform_address".to_string(), json!(res.addr));
            meta.insert("terraform_logging_type".to_string(), json!(res.rtype));
            meta.insert("invocation_logging_enabled".to_string(), json!(true));
            if let Some(d) = dest {
                meta.insert("logging_destination".to_string(), json!(d));
            }
            let mut node = build_imported_node(
                stable_id,
                ImportedNodeSpec {
                    slug: "amazon-bedrock",
                    entry_id: "service:artificial-intelligence:amazon-bedrock",
                    category: "artificial-intelligence",
                    kind: NodeKind::Service,
                },
                &res.rname,
                &res.rtype,
                meta,
                None,
            );
            node.iac = None;
            nodes.push(node);
        }
        return;
    }
    for n in targets.iter_mut() {
        n.metadata
            .insert("invocation_logging_enabled".to_string(), json!(true));
        if let Some(ref d) = dest {
            n.metadata
                .insert("logging_destination".to_string(), json!(d.clone()));
        }
    }
}
