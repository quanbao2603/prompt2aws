use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use super::document::build_cfn_document;
use super::edge::wire_cfn_edge_relationships;
use super::genai_containers::wire_cfn_containers_relationships;
use super::mapping::{build_cfn_metadata, extract_depends_on, map_cfn_type, CfnMapping};
use super::posture_companions::{is_cfn_posture_companion, wire_cfn_posture_relationships};
use crate::descriptors::{by_cfn_type, descriptor, AwsResourceKey};
use crate::model_helpers::{
    build_imported_container, build_imported_node, build_root_cloud_container,
    ImportedElementInput, ROOT_AWS_CLOUD_ID,
};
use crate::node_args::imported_node_spec;
use crate::tf_import::{IacImportPreview, OpaqueIacResource};
use crate::IacWarning;

pub(super) struct CfnImportBuilder {
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    unknown_resources: Vec<OpaqueIacResource>,
    warnings: Vec<IacWarning>,
    container_ids: BTreeSet<String>,
    redactor: Redactor,
}

impl CfnImportBuilder {
    pub(super) fn finish(self, source_id: &str, is_cdk: bool) -> IacImportPreview {
        let mapped_count = self.containers.len().saturating_sub(1) + self.nodes.len();
        let doc = build_cfn_document(source_id, is_cdk, self.containers, self.nodes, self.edges);
        IacImportPreview {
            source_kind: if is_cdk {
                "cdk_cloudformation".to_string()
            } else {
                "cloudformation_template".to_string()
            },
            source_id: source_id.to_string(),
            document: doc,
            mapped_count,
            unknown_resources: self.unknown_resources,
            warnings: self.warnings,
            validation: None,
            requires_approval: true,
        }
    }

    pub(super) fn new(source_id: &str, is_cdk: bool) -> Self {
        let label = if is_cdk {
            "AWS Cloud (CDK Synthesized)"
        } else {
            "AWS Cloud (CloudFormation)"
        };
        Self {
            containers: vec![build_root_cloud_container(label, source_id)],
            nodes: Vec::new(),
            edges: Vec::new(),
            unknown_resources: Vec::new(),
            warnings: Vec::new(),
            container_ids: BTreeSet::from([ROOT_AWS_CLOUD_ID.to_string()]),
            redactor: Redactor::new(),
        }
    }

    pub(super) fn register_resource(&mut self, logical_id: &str, stable_id: String, entry: &Value) {
        let rtype = entry
            .get("Type")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let desc = by_cfn_type(rtype);
        if desc.is_some_and(|d| d.cfn_companion_skip || d.key == AwsResourceKey::LambdaPermission)
            || is_cfn_posture_companion(rtype)
        {
            return;
        }
        let props = entry.get("Properties").cloned().unwrap_or(Value::Null);
        let metadata = build_cfn_metadata(logical_id, rtype, entry, &props, &self.redactor);

        if desc.is_some_and(|d| d.key == AwsResourceKey::SsmParameter)
            && props
                .get("Type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("SecureString"))
        {
            self.warnings.push(IacWarning {
                code: "IAC_CFN_SECURESTRING_UNSUPPORTED".to_string(),
                element_id: logical_id.to_string(),
                message: format!(
                    "CloudFormation template declares AWS::SSM::Parameter '{logical_id}' with Type=SecureString, which CloudFormation does not support creating"
                ),
            });
        }

        match map_cfn_type(rtype, &props) {
            Some(CfnMapping::Container(ckind)) => {
                self.container_ids.insert(stable_id.clone());
                self.containers.push(build_imported_container(
                    ckind,
                    ImportedElementInput {
                        id: stable_id,
                        label: logical_id,
                        resource_type: rtype,
                        metadata,
                        aws_ref: None,
                    },
                ));
            }
            Some(CfnMapping::Node(spec)) => {
                let mut node = build_imported_node(
                    spec,
                    ImportedElementInput {
                        id: stable_id,
                        label: logical_id,
                        resource_type: rtype,
                        metadata,
                        aws_ref: None,
                    },
                );
                if desc.is_some_and(|d| d.key == AwsResourceKey::BedrockGuardrail) {
                    node.iac = None;
                    if let Some(v) = node.metadata.remove("cfn_resource_type") {
                        node.metadata.insert("cfn_guardrail_type".to_string(), v);
                    }
                }
                self.nodes.push(node);
            }
            None => {
                let (safe_raw, _) = self.redactor.redact_text(&entry.to_string());
                self.unknown_resources.push(OpaqueIacResource {
                    address: logical_id.to_string(),
                    resource_type: rtype.to_string(),
                    raw_summary: safe_raw.chars().take(240).collect(),
                });
                self.warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: logical_id.to_string(),
                    message: format!("CloudFormation resource type '{rtype}' preserved as opaque"),
                });
            }
        }
    }

    pub(super) fn wire_relationships(
        &mut self,
        resources_map: &Map<String, Value>,
        logical_to_id: &BTreeMap<String, String>,
    ) {
        let mut edge_seen = BTreeSet::new();
        let node_ids: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        for (logical_id, entry) in resources_map {
            let rtype = entry
                .get("Type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let key = by_cfn_type(rtype).map(|d| d.key);
            if key == Some(AwsResourceKey::LambdaPermission) {
                self.wire_lambda_permission(logical_id, entry, logical_to_id, &mut edge_seen);
                continue;
            }
            let Some(src_id) = logical_to_id.get(logical_id) else {
                continue;
            };
            for dep in extract_depends_on(entry) {
                if let Some(dst_id) = logical_to_id.get(&dep) {
                    if node_ids.contains(src_id)
                        && node_ids.contains(dst_id)
                        && src_id != dst_id
                        && edge_seen.insert((src_id.clone(), dst_id.clone()))
                    {
                        self.edges.push(Edge {
                            id: format!("e_{src_id}_{dst_id}"),
                            from: src_id.clone(),
                            to: dst_id.clone(),
                            label: Some("DependsOn".to_string()),
                            description: None,
                            direction: EdgeDirection::OneWay,
                            relation: Some(EdgeRelation::Traffic),
                            style: None,
                            iac_dependency: Some(true),
                            simulation_action: None,
                        });
                    }
                }
            }
            if key == Some(AwsResourceKey::EventRule) {
                self.wire_event_rule_targets(
                    src_id,
                    entry,
                    logical_to_id,
                    &node_ids,
                    &mut edge_seen,
                );
            }
            if key == Some(AwsResourceKey::MetricAlarm) {
                self.wire_alarm_refs(src_id, entry, logical_to_id, &node_ids, &mut edge_seen);
            }
            self.wire_container_parent(src_id, entry, logical_to_id);
        }
        wire_cfn_edge_relationships(
            resources_map,
            logical_to_id,
            &mut self.nodes,
            &mut self.edges,
            &mut edge_seen,
            &self.redactor,
        );
        wire_cfn_containers_relationships(
            resources_map,
            logical_to_id,
            &self.containers,
            &mut self.nodes,
        );
        wire_cfn_posture_relationships(
            resources_map,
            logical_to_id,
            &mut self.containers,
            &mut self.nodes,
            &mut self.edges,
            &mut edge_seen,
            &self.redactor,
        );
    }

    fn wire_event_rule_targets(
        &mut self,
        rule_id: &str,
        entry: &Value,
        logical_to_id: &BTreeMap<String, String>,
        node_ids: &BTreeSet<String>,
        edge_seen: &mut BTreeSet<(String, String)>,
    ) {
        let Some(targets) = entry
            .get("Properties")
            .and_then(|p| p.get("Targets"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for t in targets {
            let Some(target_lid) = t.get("Arn").and_then(extract_ref_logical_id) else {
                continue;
            };
            if let Some(dst_id) = logical_to_id.get(target_lid) {
                if node_ids.contains(dst_id)
                    && edge_seen.insert((rule_id.to_string(), dst_id.clone()))
                {
                    self.edges.push(Edge {
                        id: format!("e_{rule_id}_{dst_id}"),
                        from: rule_id.to_string(),
                        to: dst_id.clone(),
                        label: Some("EventBridge Target".to_string()),
                        description: None,
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::EventTrigger),
                        style: None,
                        iac_dependency: Some(true),
                        simulation_action: None,
                    });
                }
            }
        }
    }

    fn wire_alarm_refs(
        &mut self,
        alarm_id: &str,
        entry: &Value,
        logical_to_id: &BTreeMap<String, String>,
        node_ids: &BTreeSet<String>,
        edge_seen: &mut BTreeSet<(String, String)>,
    ) {
        let Some(dims) = entry
            .get("Properties")
            .and_then(|p| p.get("Dimensions"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for d in dims {
            let Some(target_lid) = d.get("Value").and_then(extract_ref_logical_id) else {
                continue;
            };
            if let Some(dst_id) = logical_to_id.get(target_lid) {
                if node_ids.contains(dst_id)
                    && edge_seen.insert((dst_id.clone(), alarm_id.to_string()))
                {
                    self.edges.push(Edge {
                        id: format!("e_{dst_id}_{alarm_id}"),
                        from: dst_id.clone(),
                        to: alarm_id.to_string(),
                        label: Some("Alarm Dimension".to_string()),
                        description: None,
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::Monitoring),
                        style: None,
                        iac_dependency: None,
                        simulation_action: None,
                    });
                }
            }
        }
    }

    fn wire_lambda_permission(
        &mut self,
        logical_id: &str,
        entry: &Value,
        logical_to_id: &BTreeMap<String, String>,
        edge_seen: &mut BTreeSet<(String, String)>,
    ) {
        let props = entry.get("Properties").cloned().unwrap_or(Value::Null);
        let fn_id = props
            .get("FunctionName")
            .and_then(extract_ref_logical_id)
            .and_then(|lid| logical_to_id.get(lid))
            .cloned();
        let src_rule_id = props
            .get("SourceArn")
            .and_then(extract_ref_logical_id)
            .and_then(|lid| logical_to_id.get(lid))
            .cloned();

        let mut perm = Map::new();
        for k in ["Action", "Principal", "FunctionName", "SourceArn"] {
            if let Some(v) = props.get(k) {
                let mut cloned = v.clone();
                self.redactor.redact_json_value(&mut cloned);
                perm.insert(k.to_string(), cloned);
            }
        }

        if let Some(fid) = fn_id {
            if let Some(fn_node) = self.nodes.iter_mut().find(|n| n.id == fid) {
                let arr = fn_node
                    .metadata
                    .entry("lambda_permissions".to_string())
                    .or_insert_with(|| json!([]));
                if let Some(vec) = arr.as_array_mut() {
                    vec.push(Value::Object(perm));
                }
            }
            if let Some(rid) = src_rule_id {
                if edge_seen.insert((rid.clone(), fid.clone())) {
                    self.edges.push(Edge {
                        id: format!("e_{rid}_{fid}"),
                        from: rid,
                        to: fid,
                        label: Some("Invoke Permission".to_string()),
                        description: None,
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::EventTrigger),
                        style: None,
                        iac_dependency: Some(true),
                        simulation_action: None,
                    });
                }
            }
        } else if let Some(stable_id) = logical_to_id.get(logical_id).cloned() {
            let perm_cfn = descriptor(AwsResourceKey::LambdaPermission)
                .cfn_type
                .unwrap_or_default();
            let mut meta = BTreeMap::new();
            meta.insert("cfn_logical_id".to_string(), json!(logical_id));
            meta.insert("cfn_resource_type".to_string(), json!(perm_cfn));
            meta.insert("lambda_permission".to_string(), Value::Object(perm));
            if let Some(spec) = imported_node_spec(descriptor(AwsResourceKey::LambdaPermission)) {
                self.nodes.push(build_imported_node(
                    spec,
                    ImportedElementInput {
                        id: stable_id,
                        label: logical_id,
                        resource_type: perm_cfn,
                        metadata: meta,
                        aws_ref: None,
                    },
                ));
            }
        }
    }

    fn wire_container_parent(
        &mut self,
        src_id: &str,
        entry: &Value,
        logical_to_id: &BTreeMap<String, String>,
    ) {
        let Some(props) = entry.get("Properties").and_then(Value::as_object) else {
            return;
        };
        for ref_key in ["SubnetId", "VpcId"] {
            let Some(target_logical) = props
                .get(ref_key)
                .and_then(|v| v.get("Ref"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some(target_id) = logical_to_id.get(target_logical) {
                if self.container_ids.contains(target_id) {
                    if let Some(c) = self.containers.iter_mut().find(|c| c.id == src_id) {
                        c.parent = Some(target_id.clone());
                    }
                    if let Some(n) = self.nodes.iter_mut().find(|n| n.id == src_id) {
                        n.parent = Some(target_id.clone());
                    }
                }
            }
        }
    }
}

fn extract_ref_logical_id(val: &Value) -> Option<&str> {
    if let Some(s) = val.get("Ref").and_then(Value::as_str) {
        return Some(s);
    }
    if let Some(arr) = val.get("Fn::GetAtt").and_then(Value::as_array) {
        return arr.first().and_then(Value::as_str);
    }
    None
}
