use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::edge::{apply_edge_companion_wiring, enrich_edge_genai_tf_metadata};
use super::genai_containers::apply_genai_containers_companion_wiring;
use super::mapping::{map_terraform_resource_type, TfMapping};
use super::posture::{enrich_posture_tf_metadata, parse_explicit_bool};
use super::posture_companions::{apply_posture_companion_wiring, is_tf_posture_companion};
use super::serverless::{apply_companion_wiring, enrich_serverless_tf_metadata};
use crate::descriptors::by_tf_type;
use crate::model_helpers::{
    build_imported_container, build_imported_node, build_root_cloud_container, sanitize_stable_id,
    ImportedElementInput, ROOT_AWS_CLOUD_ID,
};
use crate::tf_import::OpaqueIacResource;
use crate::IacWarning;

pub(super) struct ParsedTfResource {
    pub(super) addr: String,
    pub(super) rtype: String,
    pub(super) rname: String,
    pub(super) is_data: bool,
    pub(super) attrs: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) struct TfImportBuilder {
    pub(super) containers: Vec<Container>,
    pub(super) nodes: Vec<Node>,
    pub(super) edges: Vec<Edge>,
    pub(super) unknown_resources: Vec<OpaqueIacResource>,
    pub(super) warnings: Vec<IacWarning>,
    pub(super) container_ids: BTreeSet<String>,
    pub(super) redactor: Redactor,
}

impl TfImportBuilder {
    pub(super) fn new(source_id: &str) -> Self {
        Self {
            containers: vec![build_root_cloud_container(
                "AWS Cloud (Terraform Import)",
                source_id,
            )],
            nodes: Vec::new(),
            edges: Vec::new(),
            unknown_resources: Vec::new(),
            warnings: Vec::new(),
            container_ids: BTreeSet::from([ROOT_AWS_CLOUD_ID.to_string()]),
            redactor: Redactor::new(),
        }
    }

    pub(super) fn register_resource(&mut self, res: &ParsedTfResource, stable_id: String) {
        if by_tf_type(&res.rtype).is_some_and(|d| d.tf_companion_skip)
            || is_tf_posture_companion(&res.rtype)
        {
            return;
        }
        let mut metadata = build_tf_metadata(&res.addr, &res.rtype, &res.attrs, &self.redactor);
        enrich_serverless_tf_metadata(res, &mut metadata, &mut self.warnings, &self.redactor);
        enrich_edge_genai_tf_metadata(res, &mut metadata, &self.redactor);
        enrich_posture_tf_metadata(res, &mut metadata, &self.redactor);
        match map_terraform_resource_type(&res.rtype, &res.body) {
            Some(TfMapping::Container(ckind)) => {
                self.container_ids.insert(stable_id.clone());
                self.containers.push(build_imported_container(
                    ckind,
                    ImportedElementInput {
                        id: stable_id,
                        label: &res.rname,
                        resource_type: &res.rtype,
                        metadata,
                        aws_ref: None,
                    },
                ));
            }
            Some(TfMapping::Node(spec)) => {
                self.nodes.push(build_imported_node(
                    spec,
                    ImportedElementInput {
                        id: stable_id,
                        label: &res.rname,
                        resource_type: &res.rtype,
                        metadata,
                        aws_ref: None,
                    },
                ));
            }
            None => {
                let (safe_summary, _) = self.redactor.redact_text(&res.body);
                self.unknown_resources.push(OpaqueIacResource {
                    address: res.addr.clone(),
                    resource_type: res.rtype.clone(),
                    raw_summary: safe_summary.chars().take(240).collect(),
                });
                self.warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: res.addr.clone(),
                    message: format!(
                        "Terraform resource type '{}' is preserved as opaque (not guessed)",
                        res.rtype
                    ),
                });
            }
        }
    }

    pub(super) fn wire_references(
        &mut self,
        parsed_resources: &[ParsedTfResource],
        addr_to_id: &BTreeMap<String, String>,
    ) -> BTreeSet<(String, String)> {
        let mut edge_seen = BTreeSet::new();
        apply_companion_wiring(
            parsed_resources,
            addr_to_id,
            &mut self.nodes,
            &mut self.edges,
            &mut edge_seen,
            &self.redactor,
        );
        apply_edge_companion_wiring(
            parsed_resources,
            addr_to_id,
            &mut self.nodes,
            &mut self.edges,
            &mut edge_seen,
            &self.redactor,
        );
        apply_genai_containers_companion_wiring(
            parsed_resources,
            addr_to_id,
            &self.containers,
            &mut self.nodes,
            &self.redactor,
        );
        apply_posture_companion_wiring(
            parsed_resources,
            addr_to_id,
            &mut self.containers,
            &mut self.nodes,
            &mut self.edges,
            &mut edge_seen,
            &self.redactor,
        );

        let node_ids: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        for res in parsed_resources {
            if by_tf_type(&res.rtype).is_some_and(|d| d.tf_companion_skip)
                || is_tf_posture_companion(&res.rtype)
            {
                continue;
            }
            let Some(src_id) = addr_to_id.get(&res.addr).cloned() else {
                continue;
            };
            for (target_addr, target_id) in addr_to_id {
                if target_addr == &res.addr || !res.body.contains(target_addr.as_str()) {
                    continue;
                }
                if self.container_ids.contains(target_id) {
                    self.assign_default_parent(&src_id, target_id);
                } else if node_ids.contains(&src_id)
                    && node_ids.contains(target_id)
                    && edge_seen.insert((src_id.clone(), target_id.clone()))
                {
                    self.push_traffic_edge(&src_id, target_id);
                }
            }
        }
        edge_seen
    }

    pub(super) fn push_traffic_edge(&mut self, src_id: &str, target_id: &str) {
        self.edges.push(Edge {
            id: sanitize_stable_id("e_", &format!("{src_id}_{target_id}")),
            from: src_id.to_string(),
            to: target_id.to_string(),
            label: None,
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(EdgeRelation::Traffic),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        });
    }

    pub(super) fn assign_default_parent(&mut self, src_id: &str, target_id: &str) {
        if let Some(c) = self.containers.iter_mut().find(|c| c.id == src_id) {
            if c.parent.as_deref() == Some(ROOT_AWS_CLOUD_ID) {
                c.parent = Some(target_id.to_string());
            }
        }
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == src_id) {
            if n.parent.as_deref() == Some(ROOT_AWS_CLOUD_ID) {
                n.parent = Some(target_id.to_string());
            }
        }
    }
}

pub(super) fn build_tf_metadata(
    addr: &str,
    rtype: &str,
    attrs: &BTreeMap<String, String>,
    redactor: &Redactor,
) -> BTreeMap<String, Value> {
    let mut metadata = BTreeMap::new();
    metadata.insert("terraform_address".to_string(), json!(addr));
    metadata.insert("terraform_type".to_string(), json!(rtype));
    for (k, v) in attrs {
        let (safe_v, _) = redactor.redact_text(v);
        if k == "storage_encrypted" {
            if let Some(b) = parse_explicit_bool(&safe_v) {
                metadata.insert("storage_encrypted".to_string(), json!(b));
                metadata.insert("encrypted".to_string(), json!(b));
            }
        } else if k == "multi_az" || k == "publicly_accessible" {
            if let Some(b) = parse_explicit_bool(&safe_v) {
                metadata.insert(k.clone(), json!(b));
            }
        } else if k == "backup_retention_period" {
            if let Ok(n) = safe_v.trim_matches('"').parse::<u64>() {
                metadata.insert(k.clone(), json!(n));
                metadata.insert("backup_retention_days".to_string(), json!(n));
            }
        } else if k == "cidr_blocks" || k == "ingress_cidr" {
            metadata.insert("ingress_cidr".to_string(), json!(safe_v));
        } else {
            metadata.insert(k.clone(), json!(safe_v.trim_matches('"')));
        }
    }
    metadata
}
