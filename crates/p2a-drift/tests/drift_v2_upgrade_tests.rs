//! Unit tests for Drift v2 upgrades: container/edge sync, safe parent mapping, and suggested matches.

use std::collections::BTreeMap;

use p2a_drift::{
    compare_diagram_with_source, normalize_document_to_source_graph,
    propose_source_to_diagram_patch, ArchitectureSourceKind, DriftKind, PatchActor,
    SourceOfTruthPolicy,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, EdgeRelation, FlowDirection, Node, NodeIacSlot, NodeKind, Topology,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyOperation};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;

fn base_doc(
    id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) -> ArchitectureDocument {
    let mut all_containers = vec![Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: "AWS Cloud".to_string(),
        subtitle: None,
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }];
    all_containers.extend(containers);
    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: id.to_string(),
            title: "Drift V2 Test".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers: all_containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        extensions: BTreeMap::new(),
    }
}

fn make_node(id: &str, label: &str, parent: Option<&str>, tf_type: &str, tf_name: &str) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: Some(NodeIacSlot {
            resource_type: Some(tf_type.to_string()),
            resource_name: Some(tf_name.to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn make_container(id: &str, kind: ContainerKind, label: &str, parent: Option<&str>) -> Container {
    Container {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

#[test]
fn source_to_diagram_adds_vpc_subnet_before_nodes_with_valid_parent_and_adds_edges(
) -> Result<(), Box<dyn std::error::Error>> {
    let diagram = base_doc("diag_empty", Vec::new(), Vec::new(), Vec::new());

    // Intentionally list Subnet BEFORE Vpc in source containers to verify topological parent-first ordering.
    let source = base_doc(
        "src_net",
        vec![
            make_container(
                "sg_pub",
                ContainerKind::PublicSubnet,
                "Public Subnet",
                Some("vpc_main"),
            ),
            make_container(
                "vpc_main",
                ContainerKind::Vpc,
                "Main VPC",
                Some("aws_cloud"),
            ),
        ],
        vec![
            make_node("alb_main", "Public ALB", Some("sg_pub"), "aws_lb", "main"),
            make_node(
                "rds_main",
                "Primary RDS",
                Some("sg_pub"),
                "aws_db_instance",
                "primary",
            ),
        ],
        vec![Edge {
            id: "edge_alb_rds".to_string(),
            from: "alb_main".to_string(),
            to: "rds_main".to_string(),
            label: Some("SQL".to_string()),
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(EdgeRelation::Traffic),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        }],
    );

    let src_graph = normalize_document_to_source_graph(
        &source,
        ArchitectureSourceKind::TerraformSource,
        "net.tf",
        "2026-12-22T00:00:00Z",
    )?;
    let drift = compare_diagram_with_source(
        &diagram,
        &src_graph,
        SourceOfTruthPolicy::ManualApprovalMerge,
    )?;

    let prop = propose_source_to_diagram_patch(&diagram, &source, &drift, PatchActor::Canvas)?;
    let ops = &prop.topology_patch.operations;

    let vpc_pos = ops
        .iter()
        .position(|op| matches!(op, TopologyOperation::AddContainer { container } if container.id == "vpc_main"))
        .ok_or("expected AddContainer for vpc_main")?;
    let subnet_pos = ops
        .iter()
        .position(|op| matches!(op, TopologyOperation::AddContainer { container } if container.id == "sg_pub"))
        .ok_or("expected AddContainer for sg_pub")?;
    let first_node_pos = ops
        .iter()
        .position(|op| matches!(op, TopologyOperation::AddNode { .. }))
        .ok_or("expected AddNode")?;
    let edge_pos = ops
        .iter()
        .position(|op| matches!(op, TopologyOperation::AddEdge { .. }))
        .ok_or("expected AddEdge")?;

    assert!(
        vpc_pos < subnet_pos,
        "VPC container must be added before child Subnet"
    );
    assert!(
        subnet_pos < first_node_pos,
        "Containers must be added before nodes"
    );
    assert!(
        first_node_pos < edge_pos,
        "Nodes must be added before edges"
    );

    let applied = apply_topology_patch(&diagram, &prop.topology_patch)?;
    let next_doc = match applied {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    let page = next_doc.pages.first().ok_or("missing page")?;
    let vpc = page
        .topology
        .containers
        .iter()
        .find(|c| c.id == "vpc_main")
        .ok_or("vpc missing")?;
    assert_eq!(vpc.parent.as_deref(), Some("aws_cloud"));
    let subnet = page
        .topology
        .containers
        .iter()
        .find(|c| c.id == "sg_pub")
        .ok_or("subnet missing")?;
    assert_eq!(subnet.parent.as_deref(), Some("vpc_main"));
    let alb = page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == "alb_main")
        .ok_or("alb missing")?;
    assert_eq!(alb.parent.as_deref(), Some("sg_pub"));
    let edge = page
        .topology
        .edges
        .iter()
        .find(|e| e.id == "edge_alb_rds")
        .ok_or("edge missing")?;
    assert_eq!(edge.from, "alb_main");
    assert_eq!(edge.to, "rds_main");
    Ok(())
}

#[test]
fn source_to_diagram_clears_dangling_parent_when_parent_container_missing(
) -> Result<(), Box<dyn std::error::Error>> {
    let diagram = base_doc("diag_empty", Vec::new(), Vec::new(), Vec::new());
    let source = base_doc(
        "src_dangling",
        Vec::new(),
        vec![make_node(
            "orphan_lambda",
            "Worker Lambda",
            Some("missing_subnet_99"),
            "aws_lambda_function",
            "worker",
        )],
        Vec::new(),
    );
    let src_graph = normalize_document_to_source_graph(
        &source,
        ArchitectureSourceKind::TerraformSource,
        "malformed.tf",
        "2026-12-22T00:00:00Z",
    )?;
    let drift = compare_diagram_with_source(
        &diagram,
        &src_graph,
        SourceOfTruthPolicy::ManualApprovalMerge,
    )?;
    let prop = propose_source_to_diagram_patch(&diagram, &source, &drift, PatchActor::Canvas)?;
    let node = prop
        .topology_patch
        .operations
        .iter()
        .find_map(|op| match op {
            TopologyOperation::AddNode { node } => Some(node),
            _ => None,
        })
        .ok_or("missing added node")?;
    assert_eq!(
        node.parent, None,
        "dangling parent must be cleared to avoid validator error"
    );
    Ok(())
}

#[test]
fn compare_emits_advisory_suggested_matches_for_alias_and_slug_diagrams(
) -> Result<(), Box<dyn std::error::Error>> {
    let diagram = base_doc(
        "diag_handdrawn",
        Vec::new(),
        vec![
            make_node("alb_1", "Main ALB", None, "alb", "alb_1"),
            make_node("rds_1", "Primary RDS", None, "rds", "rds_1"),
        ],
        Vec::new(),
    );
    let source = base_doc(
        "src_tf",
        Vec::new(),
        vec![
            make_node("tf_aws_lb_main", "main", None, "aws_lb", "main"),
            make_node(
                "tf_aws_db_instance_primary",
                "primary",
                None,
                "aws_db_instance",
                "primary",
            ),
        ],
        Vec::new(),
    );
    let src_graph = normalize_document_to_source_graph(
        &source,
        ArchitectureSourceKind::TerraformSource,
        "main.tf",
        "2026-12-22T00:00:00Z",
    )?;
    let drift = compare_diagram_with_source(
        &diagram,
        &src_graph,
        SourceOfTruthPolicy::ManualApprovalMerge,
    )?;

    // Advisory-only: stale_candidates and item count must not be altered by suggestions.
    assert_eq!(drift.stale_candidates.len(), 2);
    assert_eq!(drift.items.len(), 4);
    assert!(drift
        .items
        .iter()
        .any(|i| i.kind == DriftKind::AddedInSource));
    assert!(drift
        .items
        .iter()
        .any(|i| i.kind == DriftKind::RemovedFromSource));

    let alb_match = drift
        .suggested_matches
        .iter()
        .find(|m| m.diagram_element_id == "alb_1")
        .ok_or("alb suggestion missing")?;
    assert_eq!(alb_match.source_element_id, "tf_aws_lb_main");
    assert_eq!(
        alb_match.suggested_terraform_address.as_deref(),
        Some("aws_lb.main")
    );
    assert_eq!(alb_match.confidence, "high");

    let rds_match = drift
        .suggested_matches
        .iter()
        .find(|m| m.diagram_element_id == "rds_1")
        .ok_or("rds suggestion missing")?;
    assert_eq!(rds_match.source_element_id, "tf_aws_db_instance_primary");
    assert_eq!(
        rds_match.suggested_terraform_address.as_deref(),
        Some("aws_db_instance.primary")
    );
    Ok(())
}
