//! Deterministic VPC networking starter emitter (`aws_internet_gateway`, `aws_route_table`,
//! `aws_route`, `aws_route_table_association`, and non-overlapping `/24` CIDR allocation).
//!
//! Always deduplicates generated resource addresses against `existing_addrs` and
//! `tf_ref_by_element` so `hcl_emit.rs` and `network_emit.rs` never emit duplicate addresses.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Container, ContainerKind};

use crate::descriptors::{descriptor, AwsResourceKey};
use crate::hcl_emit::{escape_hcl, hcl_ident};
use crate::model_helpers::addr_is_resource;
use crate::model_helpers::find_ancestor_vpc;

/// Deterministic non-overlapping `/24` CIDR block allocator within `10.0.0.0/8`.
#[derive(Debug, Clone)]
pub(crate) struct CidrAllocator {
    used: BTreeSet<(u8, u8, u8)>,
    next_b: u8,
    next_c: u8,
}

impl CidrAllocator {
    pub(crate) fn new() -> Self {
        Self {
            used: BTreeSet::new(),
            next_b: 0,
            next_c: 1,
        }
    }

    pub(crate) fn allocate_slash24(&mut self) -> String {
        loop {
            let candidate = (10u8, self.next_b, self.next_c);
            if self.next_c < 254 {
                self.next_c += 1;
            } else {
                self.next_c = 1;
                self.next_b = self.next_b.wrapping_add(1);
            }
            if self.used.insert(candidate) {
                return format!("{}.{}.{}.0/24", candidate.0, candidate.1, candidate.2);
            }
        }
    }
}

/// Output produced by [`emit_vpc_networking`].
pub(crate) struct NetworkEmitOutput {
    pub(crate) network_tf: String,
    pub(crate) emitted_resources: Vec<String>,
}

/// Allocates a collision-free Terraform resource identifier and address `(ident, "type.ident")`.
pub(crate) fn allocate_unique_tf_addr(
    rtype: &str,
    base_ident: &str,
    used_addrs: &mut BTreeSet<String>,
) -> (String, String) {
    let base = hcl_ident(base_ident);
    let first_addr = format!("{rtype}.{base}");
    if used_addrs.insert(first_addr.clone()) {
        return (base, first_addr);
    }
    let mut idx = 2usize;
    loop {
        let ident = format!("{base}_{idx}");
        let addr = format!("{rtype}.{ident}");
        if used_addrs.insert(addr.clone()) {
            return (ident, addr);
        }
        idx += 1;
    }
}

/// Emits VPC starter networking (`aws_internet_gateway`, `aws_route_table`, `aws_route`,
/// `aws_route_table_association`) into `network.tf`, deduplicating against already-emitted addresses.
pub(crate) fn emit_vpc_networking(
    header: &str,
    page: &ArchitecturePage,
    existing_addrs: &BTreeSet<String>,
    tf_ref_by_element: &BTreeMap<String, String>,
) -> NetworkEmitOutput {
    let mut used_addrs = existing_addrs.clone();
    for addr in tf_ref_by_element.values() {
        used_addrs.insert(addr.clone());
    }

    let mut allocator = CidrAllocator::new();
    let mut allocated_subnet_cidrs = BTreeMap::new();
    for c in &page.topology.containers {
        if matches!(
            c.kind,
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
        ) {
            allocated_subnet_cidrs.insert(c.id.clone(), allocator.allocate_slash24());
        }
    }

    let vpcs: Vec<&Container> = page
        .topology
        .containers
        .iter()
        .filter(|c| c.kind == ContainerKind::Vpc)
        .collect();
    let vpc_count = vpcs.len();

    let mut out = String::from(header);
    let mut emitted_resources = Vec::new();

    if !allocated_subnet_cidrs.is_empty() {
        let _ = writeln!(out, "# Deterministic non-overlapping /24 subnet CIDR plan:");
        for (sub_id, cidr) in &allocated_subnet_cidrs {
            let _ = writeln!(out, "#   {} -> {}", escape_hcl(sub_id), cidr);
        }
        out.push('\n');
    }

    let vpc_tf = descriptor(AwsResourceKey::Vpc).tf_type;
    let igw_tf = descriptor(AwsResourceKey::InternetGateway).tf_type;
    let rt_tf = descriptor(AwsResourceKey::RouteTable).tf_type;
    let route_tf = descriptor(AwsResourceKey::Route).tf_type;

    for vpc in vpcs {
        let vpc_ident = hcl_ident(&vpc.id);
        let vpc_addr = tf_ref_by_element
            .get(&vpc.id)
            .cloned()
            .unwrap_or_else(|| format!("{vpc_tf}.{vpc_ident}"));

        let public_subnets: Vec<&Container> = page
            .topology
            .containers
            .iter()
            .filter(|c| {
                c.kind == ContainerKind::PublicSubnet
                    && find_ancestor_vpc(&c.parent, &page.topology.containers)
                        == Some(vpc.id.as_str())
            })
            .collect();
        let private_subnets: Vec<&Container> = page
            .topology
            .containers
            .iter()
            .filter(|c| {
                c.kind == ContainerKind::PrivateSubnet
                    && find_ancestor_vpc(&c.parent, &page.topology.containers)
                        == Some(vpc.id.as_str())
            })
            .collect();

        let existing_igw = find_vpc_node_ref(
            page,
            tf_ref_by_element,
            &vpc.id,
            vpc_count,
            AwsResourceKey::InternetGateway,
        );
        let existing_nat = find_vpc_node_ref(
            page,
            tf_ref_by_element,
            &vpc.id,
            vpc_count,
            AwsResourceKey::NatGateway,
        );

        let igw_addr = if !public_subnets.is_empty() || existing_igw.is_some() {
            if let Some(addr) = existing_igw {
                Some(addr)
            } else {
                let (igw_ident, igw_addr) =
                    allocate_unique_tf_addr(igw_tf, &format!("igw_{vpc_ident}"), &mut used_addrs);
                let _ = writeln!(
                    out,
                    "resource \"{igw_tf}\" \"{igw_ident}\" {{\n  vpc_id = {vpc_addr}.id\n  tags = {{\n    Name      = \"{} IGW\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&vpc.label)
                );
                emitted_resources.push(igw_addr.clone());
                Some(igw_addr)
            }
        } else {
            None
        };

        if !public_subnets.is_empty() {
            let (rt_ident, rt_addr) =
                allocate_unique_tf_addr(rt_tf, &format!("public_rt_{vpc_ident}"), &mut used_addrs);
            let _ = writeln!(
                out,
                "resource \"{rt_tf}\" \"{rt_ident}\" {{\n  vpc_id = {vpc_addr}.id\n  tags = {{\n    Name      = \"{} Public Route Table\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                escape_hcl(&vpc.label)
            );
            emitted_resources.push(rt_addr.clone());

            if let Some(igw) = igw_addr.as_deref() {
                let (route_ident, route_addr) = allocate_unique_tf_addr(
                    route_tf,
                    &format!("public_igw_route_{vpc_ident}"),
                    &mut used_addrs,
                );
                let _ = writeln!(
                    out,
                    "resource \"{route_tf}\" \"{route_ident}\" {{\n  route_table_id         = {rt_addr}.id\n  destination_cidr_block = \"0.0.0.0/0\"\n  gateway_id             = {igw}.id\n}}\n"
                );
                emitted_resources.push(route_addr);
            }

            emit_subnet_associations(
                &mut out,
                &public_subnets,
                &rt_addr,
                tf_ref_by_element,
                &mut used_addrs,
                &mut emitted_resources,
            );
        }

        if !private_subnets.is_empty() {
            let (rt_ident, rt_addr) =
                allocate_unique_tf_addr(rt_tf, &format!("private_rt_{vpc_ident}"), &mut used_addrs);
            let _ = writeln!(
                out,
                "resource \"{rt_tf}\" \"{rt_ident}\" {{\n  vpc_id = {vpc_addr}.id\n  tags = {{\n    Name      = \"{} Private Route Table\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                escape_hcl(&vpc.label)
            );
            emitted_resources.push(rt_addr.clone());

            if let Some(nat) = existing_nat.as_deref() {
                let (route_ident, route_addr) = allocate_unique_tf_addr(
                    route_tf,
                    &format!("private_nat_route_{vpc_ident}"),
                    &mut used_addrs,
                );
                let _ = writeln!(
                    out,
                    "resource \"{route_tf}\" \"{route_ident}\" {{\n  route_table_id         = {rt_addr}.id\n  destination_cidr_block = \"0.0.0.0/0\"\n  nat_gateway_id         = {nat}.id\n}}\n"
                );
                emitted_resources.push(route_addr);
            }

            emit_subnet_associations(
                &mut out,
                &private_subnets,
                &rt_addr,
                tf_ref_by_element,
                &mut used_addrs,
                &mut emitted_resources,
            );
        }
    }

    NetworkEmitOutput {
        network_tf: out,
        emitted_resources,
    }
}

fn emit_subnet_associations(
    out: &mut String,
    subnets: &[&Container],
    rt_addr: &str,
    tf_ref_by_element: &BTreeMap<String, String>,
    used_addrs: &mut BTreeSet<String>,
    emitted_resources: &mut Vec<String>,
) {
    let sub_tf = descriptor(AwsResourceKey::Subnet).tf_type;
    let rta_tf = descriptor(AwsResourceKey::RouteTableAssociation).tf_type;
    for sub in subnets {
        let sub_ident = hcl_ident(&sub.id);
        let sub_addr = tf_ref_by_element
            .get(&sub.id)
            .cloned()
            .unwrap_or_else(|| format!("{sub_tf}.{sub_ident}"));
        let (rta_ident, rta_addr) =
            allocate_unique_tf_addr(rta_tf, &format!("rta_{sub_ident}"), used_addrs);
        let _ = writeln!(
            out,
            "resource \"{rta_tf}\" \"{rta_ident}\" {{\n  subnet_id      = {sub_addr}.id\n  route_table_id = {rt_addr}.id\n}}\n"
        );
        emitted_resources.push(rta_addr);
    }
}

fn find_vpc_node_ref(
    page: &ArchitecturePage,
    tf_ref_by_element: &BTreeMap<String, String>,
    vpc_id: &str,
    vpc_count: usize,
    resource_key: AwsResourceKey,
) -> Option<String> {
    for node in &page.topology.nodes {
        let Some(addr) = tf_ref_by_element.get(&node.id) else {
            continue;
        };
        if !addr_is_resource(addr, resource_key) {
            continue;
        }
        let ancestor = find_ancestor_vpc(&node.parent, &page.topology.containers);
        if ancestor == Some(vpc_id) || (ancestor.is_none() && vpc_count == 1) {
            return Some(addr.clone());
        }
    }
    None
}
