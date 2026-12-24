//! Regression tests verifying Cloud Discovery and Draw.io import emit canonical `AWS_CATALOG_ID`
//! (`"aws-icons"`) so Layer 2 (Catalog) and Layer 3 (AWS Scope) validation ALWAYS execute (P0-7).

use std::collections::BTreeMap;

use p2a_application::{map_discovered_graph_to_document, merge_discovered_into_existing};
use p2a_catalog::CatalogRegistry;
use p2a_export::{import_drawio, DrawioImportOptions};
use p2a_ports::{CloudTargetKind, DiscoveredGraph, DiscoveredRelation, DiscoveredResource};
use p2a_schema::layout::NodeLayoutOverride;
use p2a_schema::AWS_CATALOG_ID;
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn cloud_discovery_nodes_use_canonical_catalog_id_and_trigger_layer2_and_layer3_validation(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let graph = DiscoveredGraph {
        scan_id: "scan-p0-7".to_string(),
        target_kind: CloudTargetKind::AwsLive,
        region: "us-east-1".to_string(),
        account_alias: Some("prod".to_string()),
        scanned_at_epoch_secs: 1_700_000_000,
        resources: vec![
            DiscoveredResource {
                resource_id: "vpc-1234".to_string(),
                arn: Some("arn:aws:ec2:us-east-1:123456789012:vpc/vpc-1234".to_string()),
                resource_kind: "vpc".to_string(),
                catalog_entry_id: None,
                name: "Prod VPC".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
            DiscoveredResource {
                resource_id: "subnet-priv-1".to_string(),
                arn: Some("arn:aws:ec2:us-east-1:123456789012:subnet/subnet-priv-1".to_string()),
                resource_kind: "subnet".to_string(),
                catalog_entry_id: None,
                name: "Private Subnet A".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1234".to_string()),
                subnet_id: None,
                is_public_subnet: Some(false),
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
            DiscoveredResource {
                resource_id: "bucket-assets".to_string(),
                arn: Some("arn:aws:s3:::bucket-assets".to_string()),
                resource_kind: "s3".to_string(),
                catalog_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
                name: "Assets Bucket".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
            DiscoveredResource {
                resource_id: "db-orders".to_string(),
                arn: Some("arn:aws:rds:us-east-1:123456789012:db:db-orders".to_string()),
                resource_kind: "rds".to_string(),
                catalog_entry_id: Some("service:databases:amazon-rds".to_string()),
                name: "Orders RDS".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1234".to_string()),
                subnet_id: Some("subnet-priv-1".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
        ],
        relations: Vec::new(),
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    };

    let (mut doc, unknown_ids) = map_discovered_graph_to_document(&graph, &registry, "disc-p0-7");
    assert!(unknown_ids.is_empty());

    // Every resolved discovery node must carry canonical `AWS_CATALOG_ID` ("aws-icons").
    for node in &doc.pages[0].topology.nodes {
        let cref = node
            .catalog_ref
            .as_ref()
            .ok_or("expected resolved catalog_ref on discovered node")?;
        assert_eq!(cref.catalog_id, AWS_CATALOG_ID);
    }

    let clean_report = validator.validate(&doc, ValidatorOptions::default());
    assert!(
        !clean_report.has_errors(),
        "valid discovered graph must pass validation: {:?}",
        clean_report.issues
    );
    assert!(
        !clean_report
            .warnings()
            .any(|w| w.code == validator_codes::LEGACY_CATALOG_ID),
        "discovered nodes must not emit LEGACY_CATALOG_ID warnings"
    );

    // Mutate discovered S3 node into the discovered private_subnet -> Layer 3 MUST catch it as
    // a blocking `VALIDATOR_INVALID_AWS_SCOPE` error (never silently bypassed!).
    let priv_sub_id = doc.pages[0]
        .topology
        .containers
        .iter()
        .find(|c| c.kind == p2a_schema::ContainerKind::PrivateSubnet)
        .map(|c| c.id.clone())
        .ok_or("missing private subnet container")?;
    let s3_node = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-simple-storage-service")
        })
        .ok_or("missing discovered S3 node")?;
    s3_node.parent = Some(priv_sub_id);

    // Mutate discovered RDS node's entry_id to an unknown catalog entry -> Layer 2 MUST catch it!
    let rds_node = doc.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|n| {
            n.catalog_ref
                .as_ref()
                .is_some_and(|c| c.slug == "amazon-rds")
        })
        .ok_or("missing discovered RDS node")?;
    if let Some(cref) = rds_node.catalog_ref.as_mut() {
        cref.entry_id = "service:databases:amazon-rds-typo-unknown".to_string();
    }

    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::INVALID_AWS_SCOPE),
        "Layer 3 must reject discovered S3 node placed inside private_subnet: {:?}",
        report.issues
    );
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::UNKNOWN_CATALOG_ENTRY),
        "Layer 2 must reject unknown catalog entry on discovered node: {:?}",
        report.issues
    );
    Ok(())
}

#[test]
fn drawio_import_s3_inside_private_subnet_triggers_layer2_and_layer3_validation() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // Draw.io diagram with fallback `p2a_entry_id` (no `p2a_catalog_id`) placing S3 inside a
    // `private_subnet`, plus a node referencing a nonexistent AWS catalog entry.
    let mxfile = r#"<mxfile version="24.0"><diagram id="d1" name="InvalidAws"><mxGraphModel><root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
        <mxCell id="c_cloud" value="AWS Cloud" style="container=1;p2a_kind=aws_cloud;" vertex="1" parent="1">
            <mxGeometry x="0" y="0" width="600" height="400" as="geometry"/>
        </mxCell>
        <mxCell id="c_vpc" value="VPC" style="container=1;p2a_kind=vpc;" vertex="1" parent="c_cloud">
            <mxGeometry x="20" y="20" width="400" height="300" as="geometry"/>
        </mxCell>
        <mxCell id="c_priv" value="Private Subnet" style="container=1;p2a_kind=private_subnet;" vertex="1" parent="c_vpc">
            <mxGeometry x="20" y="20" width="220" height="160" as="geometry"/>
        </mxCell>
        <mxCell id="n_s3_bad" value="S3 Bucket" style="rounded=1;p2a_entry_id=service:storage:amazon-simple-storage-service;" vertex="1" parent="c_priv">
            <mxGeometry x="30" y="30" width="64" height="64" as="geometry"/>
        </mxCell>
        <mxCell id="n_unknown_svc" value="Unknown Service" style="rounded=1;p2a_entry_id=service:storage:amazon-nonexistent-svc;" vertex="1" parent="c_cloud">
            <mxGeometry x="450" y="50" width="64" height="64" as="geometry"/>
        </mxCell>
    </root></mxGraphModel></diagram></mxfile>"#;

    let imported = import_drawio(mxfile.as_bytes(), &DrawioImportOptions::default())?;
    for node in &imported.document.pages[0].topology.nodes {
        let cref = node
            .catalog_ref
            .as_ref()
            .ok_or("expected catalog_ref on imported node")?;
        assert_eq!(cref.catalog_id, AWS_CATALOG_ID);
    }

    let report = validator.validate(&imported.document, ValidatorOptions::default());
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::INVALID_AWS_SCOPE
                && e.message.contains("n_s3_bad")),
        "Layer 3 must catch imported S3 node placed inside private_subnet: {:?}",
        report.issues
    );
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::UNKNOWN_CATALOG_ENTRY
                && e.message.contains("n_unknown_svc")),
        "Layer 2 must catch unknown catalog entry from Draw.io import: {:?}",
        report.issues
    );
    Ok(())
}

#[test]
fn merge_discovered_into_existing_remaps_and_preserves_discovered_edges() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;

    // Initial scan: existing doc has custom node ID `my_custom_rds` bound to the same ARN as `db-orders`,
    // plus a user-pinned layout override that MUST be preserved.
    let initial_graph = DiscoveredGraph {
        scan_id: "scan-1".to_string(),
        target_kind: CloudTargetKind::AwsLive,
        region: "us-east-1".to_string(),
        account_alias: Some("prod".to_string()),
        scanned_at_epoch_secs: 1_700_000_000,
        resources: vec![
            DiscoveredResource {
                resource_id: "vpc-1".to_string(),
                arn: Some("arn:aws:ec2:us-east-1:123456789012:vpc/vpc-1".to_string()),
                resource_kind: "vpc".to_string(),
                catalog_entry_id: None,
                name: "Prod VPC".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: None,
                subnet_id: None,
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
            DiscoveredResource {
                resource_id: "subnet-priv-1".to_string(),
                arn: Some("arn:aws:ec2:us-east-1:123456789012:subnet/subnet-priv-1".to_string()),
                resource_kind: "subnet".to_string(),
                catalog_entry_id: None,
                name: "Private Subnet".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: None,
                is_public_subnet: Some(false),
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
            DiscoveredResource {
                resource_id: "db-orders".to_string(),
                arn: Some("arn:aws:rds:us-east-1:123456789012:db:db-orders".to_string()),
                resource_kind: "rds".to_string(),
                catalog_entry_id: Some("service:databases:amazon-rds".to_string()),
                name: "Orders RDS".to_string(),
                region: "us-east-1".to_string(),
                vpc_id: Some("vpc-1".to_string()),
                subnet_id: Some("subnet-priv-1".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            },
        ],
        relations: Vec::new(),
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    };

    let (mut existing, _) = map_discovered_graph_to_document(&initial_graph, &registry, "doc-edge");
    existing.pages[0].id = "page_custom_prod".to_string();
    let rds_node = existing.pages[0]
        .topology
        .nodes
        .iter_mut()
        .find(|n| n.id.contains("db-orders"))
        .ok_or("missing rds node")?;
    rds_node.id = "my_custom_rds".to_string();
    existing.pages[0].layout_overrides.nodes.insert(
        "my_custom_rds".to_string(),
        NodeLayoutOverride {
            x: Some(420.0),
            y: Some(280.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );

    // Second scan discovers a new EC2/ECS service connected to `db-orders` via a discovered edge.
    let mut next_graph = initial_graph;
    next_graph.scan_id = "scan-2".to_string();
    next_graph.resources.push(DiscoveredResource {
        resource_id: "ecs-api".to_string(),
        arn: Some("arn:aws:ecs:us-east-1:123456789012:service/ecs-api".to_string()),
        resource_kind: "ecs".to_string(),
        catalog_entry_id: Some("service:containers:amazon-elastic-container-service".to_string()),
        name: "Orders API".to_string(),
        region: "us-east-1".to_string(),
        vpc_id: Some("vpc-1".to_string()),
        subnet_id: Some("subnet-priv-1".to_string()),
        is_public_subnet: None,
        tags: BTreeMap::new(),
        attributes: BTreeMap::new(),
    });
    next_graph.relations.push(DiscoveredRelation {
        from_resource_id: "ecs-api".to_string(),
        to_resource_id: "db-orders".to_string(),
        label: Some("PostgreSQL 5432".to_string()),
        protocol: Some("tcp".to_string()),
    });

    let (discovered, _) = map_discovered_graph_to_document(&next_graph, &registry, "doc-edge");
    assert_eq!(discovered.pages[0].topology.edges.len(), 1);

    let (merged, summary) = merge_discovered_into_existing(&existing, &discovered);
    assert_eq!(summary.matched_existing_nodes, vec!["my_custom_rds"]);
    assert_eq!(summary.added_nodes.len(), 1);
    assert_eq!(summary.preserved_pinned_overrides, 1);

    let merged_edges = &merged.pages[0].topology.edges;
    assert_eq!(
        merged_edges.len(),
        1,
        "discovered edge must be merged and remapped onto existing custom node ID"
    );
    assert_eq!(merged_edges[0].from, summary.added_nodes[0]);
    assert_eq!(merged_edges[0].to, "my_custom_rds");
    assert_eq!(merged_edges[0].label.as_deref(), Some("PostgreSQL 5432"));

    // Merging the same scan a second time MUST NOT duplicate the edge.
    let (merged_again, _) = merge_discovered_into_existing(&merged, &discovered);
    assert_eq!(merged_again.pages[0].topology.edges.len(), 1);
    Ok(())
}
