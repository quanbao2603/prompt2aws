//! Deterministic Terraform HCL file emitters (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`).

mod containers;
mod context;
mod edge;
mod helpers;
pub(crate) mod network;

mod resources;
mod serverless_events;
mod serverless_observability;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, ContainerKind};

use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey};
pub(crate) use crate::model_helpers::hcl_ident;
use crate::model_helpers::{find_ancestor_vpc, resolve_subnet_az_key, resolve_subnet_hcl_az};
use crate::types::IacWarning;
pub use helpers::format_hcl_resource_stub;
pub(crate) use helpers::{
    append_custom_args_and_deps, build_file_header, emit_providers_tf, emit_variables_tf,
    escape_hcl, format_subnet_list, json_to_hcl_literal,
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
        let subnet_tf = descriptor(AwsResourceKey::Subnet).tf_type;

        for c in &page.topology.containers {
            if !matches!(
                c.kind,
                ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
            ) {
                continue;
            }
            let ref_expr = format!("{subnet_tf}.{}.id", hcl_ident(&c.id));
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
        let vpc_tf = descriptor(AwsResourceKey::Vpc).tf_type;
        let subnet_tf = descriptor(AwsResourceKey::Subnet).tf_type;
        let sg_tf = descriptor(AwsResourceKey::SecurityGroup).tf_type;
        let mut subnet_idx = 0usize;
        for c in &page.topology.containers {
            let ident = hcl_ident(&c.id);
            let safe_label = redact_untrusted_text(&c.label);
            match c.kind {
                ContainerKind::Vpc => {
                    let addr = format!("{vpc_tf}.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"{vpc_tf}\" \"{ident}\" {{\n  cidr_block           = \"10.0.0.0/16\"\n  enable_dns_support   = true\n  enable_dns_hostnames = true\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    let _ = writeln!(
                        self.outputs_tf,
                        "output \"vpc_{ident}_id\" {{\n  value = {vpc_tf}.{ident}.id\n}}\n"
                    );
                }
                ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                    subnet_idx += 1;
                    let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                        .map(|vid| format!("{vpc_tf}.{}.id", hcl_ident(vid)))
                        .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                    let is_pub = c.kind == ContainerKind::PublicSubnet;
                    let addr = format!("{subnet_tf}.{ident}");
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
                        "resource \"{subnet_tf}\" \"{ident}\" {{\n  vpc_id                  = {vpc_ref}\n  cidr_block              = \"10.0.{subnet_idx}.0/24\"\n  map_public_ip_on_launch = {is_pub}\n{az_line}  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                }
                ContainerKind::SecurityGroup => {
                    let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                        .map(|vid| format!("{vpc_tf}.{}.id", hcl_ident(vid)))
                        .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                    let addr = format!("{sg_tf}.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"{sg_tf}\" \"{ident}\" {{\n  name   = \"${{var.project_name}}-{ident}\"\n  vpc_id = {vpc_ref}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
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
        let vpc_tf = descriptor(AwsResourceKey::Vpc).tf_type;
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
                .map(|vid| format!("{vpc_tf}.{}.id", hcl_ident(vid)));

            let mut companion_hcl = String::new();
            let emit_ctx = context::HclResourceCtx {
                page,
                node_tf_type,
                tf_type,
                ident,
                node,
                vpc_ref: vpc_ref.as_deref(),
                subnets: &subnets,
            };
            let skip_args = self.emit_resource_body(&emit_ctx, &mut companion_hcl);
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
