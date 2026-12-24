//! Terraform Registry / AWS `module` block mapping and reference wiring (`CORE-P2-2`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::ContainerKind;
use p2a_security_core::Redactor;
use serde_json::json;

use crate::descriptors::{descriptor, AwsResourceKey, AWS_RESOURCE_DESCRIPTORS};
use crate::model_helpers::{
    build_imported_container, build_imported_node, sanitize_stable_id, ImportedElementInput,
    ImportedNodeSpec,
};
use crate::node_args::imported_node_spec;
use crate::tf_import::OpaqueIacResource;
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
            ContainerKind::Vpc,
            ImportedElementInput {
                id: vpc_id.clone(),
                label: &m.name,
                resource_type: "module:vpc",
                metadata: meta.clone(),
                aws_ref: None,
            },
        ));
        addr_to_id.insert(m.addr.clone(), vpc_id.clone());
        addr_to_id.insert(format!("{}.vpc_id", m.addr), vpc_id.clone());
        module_node_ids.insert(m.addr.clone(), vpc_id.clone());

        if m.attrs.contains_key("public_subnets") || m.body.contains("public_subnets") {
            let pub_id = sanitize_stable_id("tf_mod_", &format!("{}.public_subnets", m.addr));
            builder.container_ids.insert(pub_id.clone());
            let mut c = build_imported_container(
                ContainerKind::PublicSubnet,
                ImportedElementInput {
                    id: pub_id.clone(),
                    label: &format!("{}_public", m.name),
                    resource_type: "module:vpc.public_subnets",
                    metadata: meta.clone(),
                    aws_ref: None,
                },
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
                ContainerKind::PrivateSubnet,
                ImportedElementInput {
                    id: priv_id.clone(),
                    label: &format!("{}_private", m.name),
                    resource_type: "module:vpc.private_subnets",
                    metadata: meta,
                    aws_ref: None,
                },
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
            ContainerKind::SecurityGroup,
            ImportedElementInput {
                id: sg_id.clone(),
                label: &m.name,
                resource_type: "module:security_group",
                metadata: meta,
                aws_ref: None,
            },
        ));
        addr_to_id.insert(m.addr.clone(), sg_id.clone());
        addr_to_id.insert(format!("{}.security_group_id", m.addr), sg_id.clone());
        module_node_ids.insert(m.addr.clone(), sg_id);
        return;
    }

    if let Some((spec, tf_type)) = map_module_source(&src_lower) {
        let node_id = sanitize_stable_id("tf_mod_", &m.addr);
        builder.nodes.push(build_imported_node(
            spec,
            ImportedElementInput {
                id: node_id.clone(),
                label: &m.name,
                resource_type: tf_type,
                metadata: meta,
                aws_ref: None,
            },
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
    descriptor(AwsResourceKey::Vpc)
        .tf_module_hints
        .iter()
        .any(|h| src_lower.contains(h))
        || (m.name == "vpc"
            && (m.attrs.contains_key("cidr")
                || m.attrs.contains_key("private_subnets")
                || m.attrs.contains_key("public_subnets")))
}

fn map_module_source(src_lower: &str) -> Option<(ImportedNodeSpec, &'static str)> {
    AWS_RESOURCE_DESCRIPTORS.iter().find_map(|d| {
        let rtype = d.tf_module_resource_type?;
        let spec = imported_node_spec(d)?;
        d.tf_module_hints
            .iter()
            .any(|h| src_lower.contains(h))
            .then_some((spec, rtype))
    })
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
