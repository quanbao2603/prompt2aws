//! Terraform Registry / AWS `module` block mapping and reference wiring (`CORE-P2-2`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{ContainerKind, NodeKind};
use p2a_security_core::Redactor;
use serde_json::json;

use crate::mapping::{build_imported_container, build_imported_node, ImportedNodeSpec};
use crate::tf_import::{sanitize_stable_id, OpaqueIacResource};
use crate::IacWarning;

use super::builder::TfImportBuilder;
use super::hcl_context::{strip_quotes, ParsedTfModule};

/// Registers a recognized Terraform Registry / AWS `module` block into the import builder
/// and populates `addr_to_id` aliases (`module.<name>`, `module.<name>.vpc_id`, etc.).
pub(super) fn register_tf_module(
    m: &ParsedTfModule,
    builder: &mut TfImportBuilder,
    addr_to_id: &mut BTreeMap<String, String>,
    module_node_ids: &mut BTreeMap<String, String>,
    redactor: &Redactor,
) {
    let src_lower = m.source.to_ascii_lowercase();
    let mut meta = BTreeMap::new();
    meta.insert("terraform_block".to_string(), json!("module"));
    meta.insert("terraform_address".to_string(), json!(m.addr));
    let (safe_src, _) = redactor.redact_text(&m.source);
    meta.insert("module_source".to_string(), json!(safe_src));
    for (k, v) in &m.attrs {
        if k != "source" {
            let (safe_v, _) = redactor.redact_text(v);
            meta.insert(k.clone(), json!(strip_quotes(&safe_v)));
        }
    }

    if is_vpc_module(&src_lower, m) {
        let vpc_id = sanitize_stable_id("tf_mod_", &format!("{}.vpc", m.addr));
        builder.container_ids.insert(vpc_id.clone());
        builder.containers.push(build_imported_container(
            vpc_id.clone(),
            ContainerKind::Vpc,
            &m.name,
            "module:vpc",
            meta.clone(),
            None,
        ));
        addr_to_id.insert(m.addr.clone(), vpc_id.clone());
        addr_to_id.insert(format!("{}.vpc_id", m.addr), vpc_id.clone());
        module_node_ids.insert(m.addr.clone(), vpc_id.clone());

        if m.attrs.contains_key("public_subnets") || m.body.contains("public_subnets") {
            let pub_id = sanitize_stable_id("tf_mod_", &format!("{}.public_subnets", m.addr));
            builder.container_ids.insert(pub_id.clone());
            let mut c = build_imported_container(
                pub_id.clone(),
                ContainerKind::PublicSubnet,
                &format!("{}_public", m.name),
                "module:vpc.public_subnets",
                meta.clone(),
                None,
            );
            c.parent = Some(vpc_id.clone());
            builder.containers.push(c);
            addr_to_id.insert(format!("{}.public_subnets", m.addr), pub_id);
        }
        if m.attrs.contains_key("private_subnets")
            || m.attrs.contains_key("database_subnets")
            || m.body.contains("private_subnets")
        {
            let priv_id = sanitize_stable_id("tf_mod_", &format!("{}.private_subnets", m.addr));
            builder.container_ids.insert(priv_id.clone());
            let mut c = build_imported_container(
                priv_id.clone(),
                ContainerKind::PrivateSubnet,
                &format!("{}_private", m.name),
                "module:vpc.private_subnets",
                meta,
                None,
            );
            c.parent = Some(vpc_id);
            builder.containers.push(c);
            addr_to_id.insert(format!("{}.private_subnets", m.addr), priv_id.clone());
            addr_to_id.insert(format!("{}.database_subnets", m.addr), priv_id);
        }
        return;
    }

    if src_lower.contains("/security-group/aws") || src_lower.contains("security_group") {
        let sg_id = sanitize_stable_id("tf_mod_", &m.addr);
        builder.container_ids.insert(sg_id.clone());
        builder.containers.push(build_imported_container(
            sg_id.clone(),
            ContainerKind::SecurityGroup,
            &m.name,
            "module:security_group",
            meta,
            None,
        ));
        addr_to_id.insert(m.addr.clone(), sg_id.clone());
        addr_to_id.insert(format!("{}.security_group_id", m.addr), sg_id.clone());
        module_node_ids.insert(m.addr.clone(), sg_id);
        return;
    }

    if let Some((slug, entry_id, category, kind, tf_type)) = map_module_source(&src_lower) {
        let node_id = sanitize_stable_id("tf_mod_", &m.addr);
        let spec = ImportedNodeSpec {
            slug,
            entry_id,
            category,
            kind,
        };
        builder.nodes.push(build_imported_node(
            node_id.clone(),
            spec,
            &m.name,
            tf_type,
            meta,
            None,
        ));
        addr_to_id.insert(m.addr.clone(), node_id.clone());
        module_node_ids.insert(m.addr.clone(), node_id);
        return;
    }

    let (safe_sum, _) = redactor.redact_text(&m.body);
    builder.unknown_resources.push(OpaqueIacResource {
        address: m.addr.clone(),
        resource_type: format!("module:{}", m.source),
        raw_summary: safe_sum.chars().take(240).collect(),
    });
    builder.warnings.push(IacWarning {
        code: "IAC_UNKNOWN_MODULE".to_string(),
        element_id: m.addr.clone(),
        message: format!(
            "Terraform module '{}' (source '{}') is preserved as opaque",
            m.name, safe_src
        ),
    });
}

fn is_vpc_module(src_lower: &str, m: &ParsedTfModule) -> bool {
    src_lower.contains("/vpc/aws")
        || src_lower.contains("terraform-aws-vpc")
        || (m.name == "vpc"
            && (m.attrs.contains_key("cidr")
                || m.attrs.contains_key("private_subnets")
                || m.attrs.contains_key("public_subnets")))
}

fn map_module_source(
    src_lower: &str,
) -> Option<(
    &'static str,
    &'static str,
    &'static str,
    NodeKind,
    &'static str,
)> {
    if src_lower.contains("/alb/aws") || src_lower.contains("/elb/aws") {
        Some((
            "elastic-load-balancing",
            "service:networking-content-delivery:elastic-load-balancing",
            "networking-content-delivery",
            NodeKind::Service,
            "module:alb",
        ))
    } else if src_lower.contains("/rds/aws") || src_lower.contains("/rds-aurora/aws") {
        Some((
            "amazon-rds",
            "service:databases:amazon-rds",
            "databases",
            NodeKind::Database,
            "module:rds",
        ))
    } else if src_lower.contains("/eks/aws") {
        Some((
            "amazon-elastic-kubernetes-service",
            "service:containers:amazon-elastic-kubernetes-service",
            "containers",
            NodeKind::Service,
            "module:eks",
        ))
    } else if src_lower.contains("/ecs/aws") {
        Some((
            "amazon-elastic-container-service",
            "service:containers:amazon-elastic-container-service",
            "containers",
            NodeKind::Service,
            "module:ecs",
        ))
    } else if src_lower.contains("/s3-bucket/aws") {
        Some((
            "amazon-simple-storage-service",
            "service:storage:amazon-simple-storage-service",
            "storage",
            NodeKind::Service,
            "module:s3",
        ))
    } else if src_lower.contains("/lambda/aws") {
        Some((
            "aws-lambda",
            "service:compute:aws-lambda",
            "compute",
            NodeKind::Service,
            "module:lambda",
        ))
    } else if src_lower.contains("/sqs/aws") {
        Some((
            "amazon-simple-queue-service",
            "service:application-integration:amazon-simple-queue-service",
            "application-integration",
            NodeKind::Queue,
            "module:sqs",
        ))
    } else if src_lower.contains("/sns/aws") {
        Some((
            "amazon-simple-notification-service",
            "service:application-integration:amazon-simple-notification-service",
            "application-integration",
            NodeKind::Queue,
            "module:sns",
        ))
    } else if src_lower.contains("/dynamodb-table/aws") {
        Some((
            "amazon-dynamodb",
            "service:databases:amazon-dynamodb",
            "databases",
            NodeKind::Database,
            "module:dynamodb",
        ))
    } else if src_lower.contains("/cloudfront/aws") {
        Some((
            "amazon-cloudfront",
            "service:networking-content-delivery:amazon-cloudfront",
            "networking-content-delivery",
            NodeKind::Service,
            "module:cloudfront",
        ))
    } else if src_lower.contains("/apigateway-v2/aws") {
        Some((
            "amazon-api-gateway",
            "service:networking-content-delivery:amazon-api-gateway",
            "networking-content-delivery",
            NodeKind::Service,
            "module:apigateway",
        ))
    } else if src_lower.contains("/elasticache/aws") {
        Some((
            "amazon-elasticache",
            "service:databases:amazon-elasticache",
            "databases",
            NodeKind::Database,
            "module:elasticache",
        ))
    } else {
        None
    }
}

/// Wires parent container & cross-node edges referenced from inside `module` blocks.
pub(super) fn wire_module_references(
    modules: &[ParsedTfModule],
    module_node_ids: &BTreeMap<String, String>,
    addr_to_id: &BTreeMap<String, String>,
    builder: &mut TfImportBuilder,
    edge_seen: &mut BTreeSet<(String, String)>,
) {
    let node_ids: BTreeSet<String> = builder.nodes.iter().map(|n| n.id.clone()).collect();
    for m in modules {
        let Some(src_id) = module_node_ids.get(&m.addr) else {
            continue;
        };
        for (target_addr, target_id) in addr_to_id {
            if target_addr == &m.addr
                || target_addr.starts_with(&format!("{}.", m.addr))
                || !m.body.contains(target_addr.as_str())
            {
                continue;
            }
            if builder.container_ids.contains(target_id) {
                builder.assign_default_parent(src_id, target_id);
            } else if node_ids.contains(src_id)
                && node_ids.contains(target_id)
                && edge_seen.insert((src_id.clone(), target_id.clone()))
            {
                builder.push_traffic_edge(src_id, target_id);
            }
        }
    }
}
