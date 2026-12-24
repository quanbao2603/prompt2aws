//! Deterministic offline AWS CloudFormation YAML emitter (`AWSTemplateFormatVersion: '2010-09-09'`).
//!
//! Produces `template.yaml` with `Parameters`, `Resources`, `Outputs`, and `DependsOn`,
//! using standard YAML `{ Ref: ... }` intrinsics so `import_cloudformation_template`
//! round-trips cleanly offline.

mod context;
mod edge;
mod genai_containers;
mod resources;
mod serverless_events;
mod serverless_observability;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitectureDocument, ArchitecturePage, ContainerKind};
use serde_json::{json, Map, Value};

use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey};
use crate::hcl_emit::network::CidrAllocator;
use crate::mapping::{resolve_ssm_param_type, NodeMappingResult, SsmParamType};
use crate::model_helpers::cfn_type_for_tf;
use crate::model_helpers::{find_ancestor_subnet, find_ancestor_vpc, resolve_subnet_az_key};
use crate::types::IacError;
use crate::types::IacWarning;
use crate::IAC_GENERATOR_VERSION;
use context::CfnExtraCtx;
use genai_containers::{emit_cfn_bedrock_nodes, emit_cfn_edge_genai_container_node};
use resources::{build_node_resource, emit_cfn_security_starters};
use serverless_observability::{emit_cfn_serverless_resource, CfnServerlessCtx};

pub(crate) struct CfnEmitResult {
    pub(crate) yaml: String,
    pub(crate) mapped_resources: Vec<String>,
    pub(crate) warnings: Vec<IacWarning>,
    pub(crate) extra_unmapped_ids: Vec<String>,
}

/// Emits a deterministic CloudFormation YAML `template.yaml`, mapped resource list, and fidelity diagnostics.
pub(crate) fn emit_cloudformation_yaml(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
    topo_fp: &str,
    mapping: &NodeMappingResult,
) -> Result<CfnEmitResult, IacError> {
    let mut used_ids = BTreeSet::new();
    let mut elem_to_logical: BTreeMap<String, String> = BTreeMap::new();
    let mut resources: Map<String, Value> = Map::new();
    let mut outputs: Map<String, Value> = Map::new();
    let mut params: Map<String, Value> = Map::new();
    let mut mapped_resources = Vec::new();
    let mut warnings = Vec::new();
    let mut extra_unmapped_ids = Vec::new();
    let mut header_notes: Vec<String> = Vec::new();

    for c in &page.topology.containers {
        if matches!(
            c.kind,
            ContainerKind::Vpc
                | ContainerKind::PublicSubnet
                | ContainerKind::PrivateSubnet
                | ContainerKind::SecurityGroup
        ) {
            elem_to_logical.insert(c.id.clone(), cfn_logical_id("Res", &c.id, &mut used_ids));
        }
    }

    let mut cidr_alloc = CidrAllocator::new();
    for c in &page.topology.containers {
        let Some(lid) = elem_to_logical.get(&c.id).cloned() else {
            continue;
        };
        let safe_label = redact_untrusted_text(&c.label);
        let vpc_lid = find_ancestor_vpc(&c.parent, &page.topology.containers)
            .and_then(|vid| elem_to_logical.get(vid))
            .cloned();
        let vpc_cfn = descriptor(AwsResourceKey::Vpc).cfn_type.unwrap_or_default();
        let subnet_cfn = descriptor(AwsResourceKey::Subnet)
            .cfn_type
            .unwrap_or_default();
        let sg_cfn = descriptor(AwsResourceKey::SecurityGroup)
            .cfn_type
            .unwrap_or_default();
        match c.kind {
            ContainerKind::Vpc => {
                resources.insert(
                    lid.clone(),
                    json!({
                        "Type": vpc_cfn,
                        "Properties": {
                            "CidrBlock": "10.0.0.0/16",
                            "EnableDnsSupport": true,
                            "EnableDnsHostnames": true,
                            "Tags": [{ "Key": "Name", "Value": safe_label }, { "Key": "ManagedBy", "Value": "prompt2aws" }]
                        }
                    }),
                );
                outputs.insert(
                    format!("{lid}Id"),
                    json!({ "Description": format!("VPC ID for {safe_label}"), "Value": { "Ref": lid } }),
                );
                mapped_resources.push(format!("{vpc_cfn}.{lid}"));
            }
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                let mut props = Map::new();
                if let Some(v) = vpc_lid {
                    props.insert("VpcId".to_string(), json!({ "Ref": v }));
                }
                props.insert(
                    "CidrBlock".to_string(),
                    json!(cidr_alloc.allocate_slash24()),
                );
                props.insert(
                    "MapPublicIpOnLaunch".to_string(),
                    json!(c.kind == ContainerKind::PublicSubnet),
                );
                if let Some(az) = resolve_subnet_az_key(c, &page.topology.containers) {
                    props.insert("AvailabilityZone".to_string(), json!(az));
                }
                props.insert(
                    "Tags".to_string(),
                    json!([{ "Key": "Name", "Value": safe_label }, { "Key": "ManagedBy", "Value": "prompt2aws" }]),
                );
                resources.insert(
                    lid.clone(),
                    json!({ "Type": subnet_cfn, "Properties": props }),
                );
                mapped_resources.push(format!("{subnet_cfn}.{lid}"));
            }
            ContainerKind::SecurityGroup => {
                let mut props = Map::new();
                props.insert(
                    "GroupDescription".to_string(),
                    json!(format!("Security group for {safe_label}")),
                );
                if let Some(v) = vpc_lid {
                    props.insert("VpcId".to_string(), json!({ "Ref": v }));
                }
                resources.insert(lid.clone(), json!({ "Type": sg_cfn, "Properties": props }));
                mapped_resources.push(format!("{sg_cfn}.{lid}"));
            }
            _ => {}
        }
    }

    let ssm_tf = descriptor(AwsResourceKey::SsmParameter).tf_type;
    for node in &page.topology.nodes {
        if let Some(tf_type) = mapping.node_tf_type.get(&node.id) {
            if tf_type == ssm_tf && resolve_ssm_param_type(node) == SsmParamType::SecureString {
                // CloudFormation AWS::SSM::Parameter does NOT support creating SecureString.
                continue;
            }
            if cfn_type_for_tf(tf_type).is_none() {
                continue;
            }
            elem_to_logical.insert(
                node.id.clone(),
                cfn_logical_id("Node", &node.id, &mut used_ids),
            );
        }
    }

    let mut deps_by_node: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in &page.topology.edges {
        if edge.from != edge.to {
            if let Some(dst_lid) = elem_to_logical.get(&edge.to) {
                deps_by_node
                    .entry(edge.from.clone())
                    .or_default()
                    .insert(dst_lid.clone());
            }
        }
    }

    for node in &page.topology.nodes {
        let Some(tf_type) = mapping.node_tf_type.get(&node.id) else {
            continue;
        };
        if tf_type == ssm_tf && resolve_ssm_param_type(node) == SsmParamType::SecureString {
            warnings.push(IacWarning {
                code: "IAC_CFN_SECURESTRING_UNSUPPORTED".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudFormation AWS::SSM::Parameter does not support creating SecureString ('{}'); omitted rather than downgrading to String or generating a custom Lambda workaround",
                    node.id
                ),
            });
            extra_unmapped_ids.push(node.id.clone());
            header_notes.push(format!(
                "# UNSUPPORTED (IAC_CFN_SECURESTRING_UNSUPPORTED): '{}' is SecureString; AWS::SSM::Parameter cannot create SecureString in CloudFormation.",
                node.id
            ));
            if node.metadata.get("reference_only").and_then(Value::as_bool) == Some(true) {
                if let Some(pname) = node
                    .metadata
                    .get("existing_parameter_name")
                    .or_else(|| node.metadata.get("name"))
                    .and_then(Value::as_str)
                {
                    let param_id = cfn_logical_id("SsmRef", &node.id, &mut used_ids);
                    params.insert(
                        param_id,
                        json!({
                            "Type": "AWS::SSM::Parameter::Value<String>",
                            "Default": redact_untrusted_text(pname),
                            "NoEcho": true
                        }),
                    );
                }
            }
            continue;
        }

        let Some(cfn_type) = cfn_type_for_tf(tf_type) else {
            warnings.push(IacWarning {
                code: "IAC_UNMAPPED_RESOURCE_TYPE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudFormation emitter has no mapping for Terraform resource type '{tf_type}' (node '{}'); recorded as unmapped instead of emitting CustomResource",
                    node.id
                ),
            });
            extra_unmapped_ids.push(node.id.clone());
            header_notes.push(format!(
                "# UNMAPPED (IAC_UNMAPPED_RESOURCE_TYPE): '{}' ({tf_type}) has no CloudFormation resource mapping.",
                node.id
            ));
            continue;
        };
        let Some(lid) = elem_to_logical.get(&node.id).cloned() else {
            continue;
        };
        let subnet_lid = find_ancestor_subnet(&node.parent, &page.topology.containers)
            .and_then(|sid| elem_to_logical.get(sid))
            .cloned();
        let vpc_lid = find_ancestor_vpc(&node.parent, &page.topology.containers)
            .and_then(|vid| elem_to_logical.get(vid))
            .cloned();

        let edge_res = {
            let mut extra_ctx = CfnExtraCtx {
                page,
                node_tf_type: &mapping.node_tf_type,
                elem_to_logical: &elem_to_logical,
                used_ids: &mut used_ids,
                resources: &mut resources,
                mapped_resources: &mut mapped_resources,
                warnings: &mut warnings,
            };
            emit_cfn_edge_genai_container_node(
                &mut extra_ctx,
                node,
                &lid,
                cfn_type,
                deps_by_node.get(&node.id),
            )
        };
        let serverless_res = {
            let mut srv_ctx = CfnServerlessCtx {
                page,
                node_tf_type: &mapping.node_tf_type,
                elem_to_logical: &elem_to_logical,
                params: &mut params,
                warnings: &mut warnings,
            };
            emit_cfn_serverless_resource(
                &mut srv_ctx,
                node,
                &lid,
                cfn_type,
                deps_by_node.get(&node.id),
            )
        };
        let entry = if let Some(edge_res) = edge_res {
            edge_res
        } else if let Some(serverless_res) = serverless_res {
            serverless_res
        } else {
            build_node_resource(
                node,
                cfn_type,
                subnet_lid.as_deref(),
                vpc_lid.as_deref(),
                deps_by_node.get(&node.id),
            )
        };
        resources.insert(lid.clone(), entry);
        mapped_resources.push(format!("{cfn_type}.{lid}"));
    }

    {
        let mut extra_ctx = CfnExtraCtx {
            page,
            node_tf_type: &mapping.node_tf_type,
            elem_to_logical: &elem_to_logical,
            used_ids: &mut used_ids,
            resources: &mut resources,
            mapped_resources: &mut mapped_resources,
            warnings: &mut warnings,
        };
        emit_cfn_security_starters(&mut extra_ctx, &mapping.bedrock_targets);
        emit_cfn_bedrock_nodes(&mut extra_ctx, &mapping.bedrock_targets);
    }

    let default_region = canonical
        .meta
        .default_region
        .as_deref()
        .unwrap_or("us-east-1");
    params.insert(
        "ProjectName".to_string(),
        json!({ "Type": "String", "Default": canonical.meta.id }),
    );
    params.insert(
        "AwsRegion".to_string(),
        json!({ "Type": "String", "Default": default_region }),
    );

    let mut doc_map = Map::new();
    doc_map.insert(
        "AWSTemplateFormatVersion".to_string(),
        Value::String("2010-09-09".to_string()),
    );
    doc_map.insert(
        "Description".to_string(),
        Value::String(format!(
            "{} (generated by {IAC_GENERATOR_VERSION}, page '{}', fingerprint {topo_fp})",
            redact_untrusted_text(&canonical.meta.title),
            page.id
        )),
    );
    doc_map.insert("Parameters".to_string(), Value::Object(params));
    doc_map.insert("Resources".to_string(), Value::Object(resources));
    if !outputs.is_empty() {
        doc_map.insert("Outputs".to_string(), Value::Object(outputs));
    }

    let yaml_opts = serde_saphyr::ser_options! {
        yaml_12: true,
        no_lang_directive: true,
    };
    let yaml_body = serde_saphyr::to_string_with_options(&Value::Object(doc_map), yaml_opts)
        .map_err(|e| IacError::Internal {
            message: format!("failed to serialize CloudFormation YAML: {e}"),
        })?;
    let mut header = format!(
        "# Generated by {IAC_GENERATOR_VERSION} (offline CloudFormation starter)\n\
         # Document: {} (revision {}, page '{}', topology {topo_fp})\n\
         # IMPORTANT: Review before deploying with CloudFormation.\n",
        canonical.meta.id, canonical.document_revision, page.id
    );
    for note in header_notes {
        header.push_str(&note);
        header.push('\n');
    }
    Ok(CfnEmitResult {
        yaml: format!("{header}{yaml_body}"),
        mapped_resources,
        warnings,
        extra_unmapped_ids,
    })
}

pub(super) fn cfn_logical_id(prefix: &str, raw: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = String::new();
    let mut upper_next = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(if upper_next {
                ch.to_ascii_uppercase()
            } else {
                ch
            });
            upper_next = false;
        } else {
            upper_next = true;
        }
    }
    if base.is_empty() || !base.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        base = format!("{prefix}{base}");
    }
    if used.insert(base.clone()) {
        return base;
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{base}{idx}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}
