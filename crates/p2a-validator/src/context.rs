use std::collections::{HashMap, HashSet};

use p2a_schema::{ArchitecturePage, Container, ContainerKind, Node};

/// Pre-indexed read-only graph view for a single `ArchitecturePage`.
#[derive(Debug)]
pub struct PageContext<'a> {
    pub page: &'a ArchitecturePage,
    pub containers: HashMap<&'a str, &'a Container>,
    pub nodes: HashMap<&'a str, &'a Node>,
    pub aws_profile_active: bool,
}

impl<'a> PageContext<'a> {
    pub fn build(page: &'a ArchitecturePage) -> Self {
        let containers: HashMap<&str, &Container> = page
            .topology
            .containers
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect();
        let nodes: HashMap<&str, &Node> = page
            .topology
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n))
            .collect();

        let aws_profile_active = detect_aws_profile(page);

        Self {
            page,
            containers,
            nodes,
            aws_profile_active,
        }
    }

    /// Walks up parent containers starting from `parent_id`, skipping transparent
    /// `ComponentGroup` / `Custom` boxes, to find the nearest typed boundary container.
    pub fn nearest_typed_ancestor(&self, mut parent_id: Option<&'a str>) -> Option<&'a Container> {
        let mut visited = HashSet::new();
        while let Some(pid) = parent_id {
            if !visited.insert(pid) {
                return None;
            }
            let container = self.containers.get(pid)?;
            match container.kind {
                ContainerKind::ComponentGroup | ContainerKind::Custom(_) => {
                    parent_id = container.parent.as_deref();
                }
                _ => return Some(container),
            }
        }
        None
    }

    /// Finds the enclosing `Vpc` container ID for a given starting parent, if any.
    pub fn enclosing_vpc_id(&self, mut parent_id: Option<&'a str>) -> Option<&'a str> {
        let mut visited = HashSet::new();
        while let Some(pid) = parent_id {
            if !visited.insert(pid) {
                return None;
            }
            let container = self.containers.get(pid)?;
            if container.kind == ContainerKind::Vpc {
                return Some(container.id.as_str());
            }
            parent_id = container.parent.as_deref();
        }
        None
    }

    /// Returns whether `parent_id` is inside a container of `target_kind`.
    pub fn is_inside_container_kind(
        &self,
        mut parent_id: Option<&'a str>,
        target_kind: &ContainerKind,
    ) -> bool {
        let mut visited = HashSet::new();
        while let Some(pid) = parent_id {
            if !visited.insert(pid) {
                return false;
            }
            let Some(container) = self.containers.get(pid) else {
                return false;
            };
            if &container.kind == target_kind {
                return true;
            }
            parent_id = container.parent.as_deref();
        }
        false
    }
}

fn detect_aws_profile(page: &ArchitecturePage) -> bool {
    if !page.profiles.is_empty() {
        return page.profiles.iter().any(|p| p.eq_ignore_ascii_case("aws"));
    }

    // If profiles is omitted, activate AWS rules only when AWS boundaries or aws-icons refs exist.
    let has_aws_container = page.topology.containers.iter().any(|c| {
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
    let has_aws_catalog = page.topology.nodes.iter().any(|n| {
        n.catalog_ref
            .as_ref()
            .is_some_and(|r| r.catalog_id == "aws-icons")
    });

    has_aws_container || has_aws_catalog
}
