//! Deterministic Terraform HCL file emitters (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`).

mod containers;
mod edge;
mod helpers;
mod resources;
mod serverless_events;
mod serverless_observability;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Container, ContainerKind};
use serde_json::Value;

use crate::hygiene::redact_untrusted_text;
use crate::mapping::find_ancestor_vpc;
use crate::types::IacWarning;
pub(crate) use helpers::{
    append_custom_args_and_deps, build_file_header, emit_providers_tf, emit_variables_tf,
    escape_hcl, format_subnet_list, hcl_ident, is_placeholder_value, json_to_hcl_literal,
    node_bool_arg, node_f64_arg, node_str_arg, node_str_list_arg, node_u64_arg, node_val_arg,
};

/// Precomputed subnet address lists and AZ metadata for deterministic VPC/subnet wiring.
pub(crate) struct SubnetRefs {
    pub(super) all: Vec<String>,
    pub(super) public: Vec<String>,
    pub(super) private: Vec<String>,
    pub(super) private_items: Vec<(String, Option<String>, Option<String>)>,
}

impl SubnetRefs {
    pub(crate) fn from_page(page: &ArchitecturePage) -> Self {
        let mut all = Vec::new();
        let mut public = Vec::new();
        let mut private = Vec::new();
        let mut private_items = Vec::new();

        for c in &page.topology.containers {
            if !matches!(
                c.kind,
                ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
            ) {
                continue;
            }
            let ref_expr = format!("aws_subnet.{}.id", hcl_ident(&c.id));
            all.push(ref_expr.clone());
            if c.kind == ContainerKind::PublicSubnet {
                public.push(ref_expr);
            } else {
                private.push(ref_expr.clone());
                let vpc_id =
                    find_ancestor_vpc(&c.parent, &page.topology.containers).map(str::to_string);
                let az_key = resolve_subnet_az_key(c, &page.topology.containers);
                private_items.push((ref_expr, vpc_id, az_key));
            }
        }
        Self {
            all,
            public,
            private,
            private_items,
        }
    }

    pub(crate) fn private_for_vpc(&self, vpc_id: Option<&str>) -> (Vec<String>, BTreeSet<String>) {
        let mut refs = Vec::new();
        let mut azs = BTreeSet::new();
        for (expr, item_vpc, az_key) in &self.private_items {
            let matches_vpc = match (vpc_id, item_vpc.as_deref()) {
                (Some(expected), Some(actual)) => expected == actual,
                (Some(_), None) => false,
                (None, _) => true,
            };
            if matches_vpc {
                refs.push(expr.clone());
                if let Some(az) = az_key {
                    azs.insert(az.clone());
                }
            }
        }
        (refs, azs)
    }
}

pub(crate) fn resolve_subnet_hcl_az(c: &Container, containers: &[Container]) -> Option<String> {
    if let Some(az) = c
        .metadata
        .get("availability_zone")
        .or_else(|| c.metadata.get("az"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_placeholder_value(s))
    {
        return Some(az.to_string());
    }
    let mut cur = c.parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|item| item.id == id)?;
        if found.kind == ContainerKind::AvailabilityZone {
            if let Some(az) = found
                .metadata
                .get("availability_zone")
                .or_else(|| found.metadata.get("az"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_placeholder_value(s))
            {
                return Some(az.to_string());
            }
            if looks_like_aws_az(&found.label) {
                return Some(found.label.trim().to_string());
            }
            return None;
        }
        cur = found.parent.as_deref();
    }
    None
}

pub(crate) fn resolve_subnet_az_key(c: &Container, containers: &[Container]) -> Option<String> {
    if let Some(az) = resolve_subnet_hcl_az(c, containers) {
        return Some(az);
    }
    let mut cur = c.parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|item| item.id == id)?;
        if found.kind == ContainerKind::AvailabilityZone {
            return Some(found.id.clone());
        }
        cur = found.parent.as_deref();
    }
    None
}

fn looks_like_aws_az(raw: &str) -> bool {
    let s = raw.trim();
    let bytes = s.as_bytes();
    bytes.len() >= 9
        && s.contains('-')
        && bytes.last().is_some_and(|b| b.is_ascii_lowercase())
        && bytes
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|b| b.is_ascii_digit())
}

/// Accumulator for emitting `main.tf`, `outputs.tf`, warnings, and resource address tables.
pub(crate) struct MainTfEmitter {
    pub(crate) main_tf: String,
    pub(crate) outputs_tf: String,
    pub(crate) mapped_resources: Vec<String>,
    pub(crate) tf_ref_by_element: BTreeMap<String, String>,
    pub(crate) warnings: Vec<IacWarning>,
}

impl MainTfEmitter {
    pub(crate) fn new(header: &str) -> Self {
        Self {
            main_tf: header.to_string(),
            outputs_tf: header.to_string(),
            mapped_resources: Vec::new(),
            tf_ref_by_element: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    /// Emits VPC, Subnet, and Security Group container resources into `main.tf` and `outputs.tf`.
    pub(crate) fn emit_containers(&mut self, page: &ArchitecturePage) {
        let mut subnet_idx = 0usize;
        for c in &page.topology.containers {
            let ident = hcl_ident(&c.id);
            let safe_label = redact_untrusted_text(&c.label);
            match c.kind {
                ContainerKind::Vpc => {
                    let addr = format!("aws_vpc.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_vpc\" \"{ident}\" {{\n  cidr_block           = \"10.0.0.0/16\"\n  enable_dns_support   = true\n  enable_dns_hostnames = true\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    let _ = writeln!(
                        self.outputs_tf,
                        "output \"vpc_{ident}_id\" {{\n  value = aws_vpc.{ident}.id\n}}\n"
                    );
                }
                ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                    subnet_idx += 1;
                    let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                        .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)))
                        .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                    let is_pub = c.kind == ContainerKind::PublicSubnet;
                    let addr = format!("aws_subnet.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let az_line = resolve_subnet_hcl_az(c, &page.topology.containers)
                        .map(|az| {
                            format!(
                                "  availability_zone       = \"{}\"\n",
                                escape_hcl(&redact_untrusted_text(&az))
                            )
                        })
                        .unwrap_or_default();
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_subnet\" \"{ident}\" {{\n  vpc_id                  = {vpc_ref}\n  cidr_block              = \"10.0.{subnet_idx}.0/24\"\n  map_public_ip_on_launch = {is_pub}\n{az_line}  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                }
                ContainerKind::SecurityGroup => {
                    let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                        .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)))
                        .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                    let addr = format!("aws_security_group.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_security_group\" \"{ident}\" {{\n  name   = \"${{var.project_name}}-{ident}\"\n  vpc_id = {vpc_ref}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                }
                _ => {}
            }
        }
    }

    /// Emits Terraform resource blocks for every mapped node on `page`.
    pub(crate) fn emit_nodes(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        deps_by_node: &BTreeMap<String, BTreeSet<String>>,
    ) {
        let subnets = SubnetRefs::from_page(page);
        for node in &page.topology.nodes {
            let Some(tf_type) = node_tf_type.get(&node.id) else {
                continue;
            };
            let Some(addr) = self.tf_ref_by_element.get(&node.id).cloned() else {
                continue;
            };
            let ident = addr
                .split_once('.')
                .map(|(_, name)| name)
                .unwrap_or(&node.id);
            self.mapped_resources.push(addr.clone());
            let safe_label = redact_untrusted_text(&node.label);

            let _ = writeln!(self.main_tf, "resource \"{tf_type}\" \"{ident}\" {{");
            let _ = writeln!(
                self.main_tf,
                "  # Semantic node: '{}' ({})",
                escape_hcl(&node.id),
                escape_hcl(&safe_label)
            );
            let vpc_ref = find_ancestor_vpc(&node.parent, &page.topology.containers)
                .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)));

            let mut companion_hcl = String::new();
            let skip_args = self.emit_resource_body(
                page,
                node_tf_type,
                tf_type,
                ident,
                node,
                vpc_ref.as_deref(),
                &subnets,
                &mut companion_hcl,
            );
            append_custom_args_and_deps(
                &mut self.main_tf,
                node,
                deps_by_node.get(&node.id),
                &skip_args,
            );

            let _ = writeln!(
                self.main_tf,
                "  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                escape_hcl(&safe_label)
            );
            if !companion_hcl.is_empty() {
                self.main_tf.push_str(&companion_hcl);
            }
        }
    }
}
