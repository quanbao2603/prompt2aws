use std::collections::{HashMap, HashSet};

use p2a_schema::{is_aws_catalog_id, ArchitecturePage, AwsScope, Container, ContainerKind, Node};

/// Pre-indexed read-only view of one `ArchitecturePage` for fast validation lookups.
#[derive(Debug)]
pub struct PageContext<'a> {
    pub page: &'a ArchitecturePage,
    pub containers: HashMap<&'a str, &'a Container>,
    pub nodes: HashMap<&'a str, &'a Node>,
    pub incident_edge_counts: HashMap<&'a str, usize>,
}

impl<'a> PageContext<'a> {
    pub fn build(page: &'a ArchitecturePage) -> Self {
        let mut containers = HashMap::with_capacity(page.topology.containers.len());
        for c in &page.topology.containers {
            containers.insert(c.id.as_str(), c);
        }

        let mut nodes = HashMap::with_capacity(page.topology.nodes.len());
        for n in &page.topology.nodes {
            nodes.insert(n.id.as_str(), n);
        }

        let mut incident_edge_counts: HashMap<&'a str, usize> = HashMap::new();
        for e in &page.topology.edges {
            *incident_edge_counts.entry(e.from.as_str()).or_insert(0) += 1;
            *incident_edge_counts.entry(e.to.as_str()).or_insert(0) += 1;
        }

        Self {
            page,
            containers,
            nodes,
            incident_edge_counts,
        }
    }

    /// Determines whether AWS profile rules apply to this page.
    /// Explicit non-AWS profiles (e.g. `["logical"]`) opt out of AWS rules.
    pub fn is_aws_profile_active(&self) -> bool {
        if self.page.profiles.iter().any(|p| p == "aws") {
            return true;
        }
        if !self.page.profiles.is_empty() {
            return false;
        }
        // Implicitly activate when no explicit profiles are listed and AWS entities exist.
        let has_aws_container = self.page.topology.containers.iter().any(|c| {
            matches!(
                c.kind,
                ContainerKind::AwsCloud
                    | ContainerKind::AwsAccount
                    | ContainerKind::Region
                    | ContainerKind::Vpc
                    | ContainerKind::AvailabilityZone
                    | ContainerKind::PublicSubnet
                    | ContainerKind::PrivateSubnet
                    | ContainerKind::SecurityGroup
                    | ContainerKind::AutoScalingGroup
            )
        });
        let has_aws_node = self.page.topology.nodes.iter().any(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|r| is_aws_catalog_id(&r.catalog_id))
        });
        has_aws_container || has_aws_node
    }

    /// Walks up the parent chain skipping transparent `component_group` and `custom` containers,
    /// returning the nearest semantic AWS/external container kind (or `"root"`).
    pub fn effective_parent_kind(&self, parent_id: Option<&str>) -> &'static str {
        let mut visited = HashSet::new();
        let mut current = parent_id;
        while let Some(cid) = current {
            if !visited.insert(cid) {
                break;
            }
            let Some(container) = self.containers.get(cid) else {
                break;
            };
            match &container.kind {
                ContainerKind::ComponentGroup | ContainerKind::Custom(_) => {
                    current = container.parent.as_deref();
                }
                ContainerKind::AwsCloud => return "aws_cloud",
                ContainerKind::AwsAccount => return "aws_account",
                ContainerKind::Region => return "region",
                ContainerKind::Vpc => return "vpc",
                ContainerKind::AvailabilityZone => return "availability_zone",
                ContainerKind::PublicSubnet => return "public_subnet",
                ContainerKind::PrivateSubnet => return "private_subnet",
                ContainerKind::SecurityGroup => return "security_group",
                ContainerKind::AutoScalingGroup => return "auto_scaling_group",
                ContainerKind::OnPremises => return "on_premises",
                ContainerKind::ExternalZone => return "external_zone",
            }
        }
        "root"
    }

    /// Walks up the parent chain skipping transparent `component_group` and `custom` containers,
    /// returning the nearest semantic container, or `None` when effectively at root.
    pub fn effective_parent_container(&self, parent_id: Option<&str>) -> Option<&'a Container> {
        let mut visited = HashSet::new();
        let mut current = parent_id;
        while let Some(cid) = current {
            if !visited.insert(cid) {
                break;
            }
            let container = self.containers.get(cid)?;
            match &container.kind {
                ContainerKind::ComponentGroup | ContainerKind::Custom(_) => {
                    current = container.parent.as_deref();
                }
                _ => return Some(container),
            }
        }
        None
    }

    /// Resolves the effective AWS scope inherited from the nearest non-transparent ancestor.
    pub fn effective_aws_scope(&self, parent_id: Option<&str>) -> Option<AwsScope> {
        self.effective_parent_container(parent_id)
            .and_then(|c| c.kind.default_aws_scope())
    }

    /// Returns the nearest enclosing `region` container (skipping transparent containers and
    /// nested VPC/AZ/subnet boundaries), if any.
    pub fn enclosing_region_container(&self, parent_id: Option<&str>) -> Option<&'a Container> {
        let mut visited = HashSet::new();
        let mut current = parent_id;
        while let Some(cid) = current {
            if !visited.insert(cid) {
                break;
            }
            let container = self.containers.get(cid)?;
            if container.kind == ContainerKind::Region {
                return Some(container);
            }
            current = container.parent.as_deref();
        }
        None
    }

    /// Returns the ID of the nearest enclosing `vpc` container for a starting parent, if any.
    pub fn enclosing_vpc_id(&self, parent_id: Option<&str>) -> Option<&'a str> {
        let mut visited = HashSet::new();
        let mut current = parent_id;
        while let Some(cid) = current {
            if !visited.insert(cid) {
                break;
            }
            let container = self.containers.get(cid)?;
            if container.kind == ContainerKind::Vpc {
                return Some(container.id.as_str());
            }
            current = container.parent.as_deref();
        }
        None
    }

    /// Returns true if the node is inside a container matching `target_kind`.
    pub fn has_ancestor_kind(&self, parent_id: Option<&str>, target_kind: &ContainerKind) -> bool {
        let mut visited = HashSet::new();
        let mut current = parent_id;
        while let Some(cid) = current {
            if !visited.insert(cid) {
                break;
            }
            let Some(container) = self.containers.get(cid) else {
                break;
            };
            if &container.kind == target_kind {
                return true;
            }
            current = container.parent.as_deref();
        }
        false
    }
}
