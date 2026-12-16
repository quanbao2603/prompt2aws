//! Wave S0 acceptance tests for `p2a-iac`:
//! - CDK emitter never fabricates `AWS::CloudFormation::WaitConditionHandle` into `mapped_resources`
//! - CFN emitter never fabricates `AWS::CloudFormation::CustomResource` into `mapped_resources`
//! - Both record unmapped resources in `unmapped_ids` with explicit `IAC_UNMAPPED_RESOURCE_TYPE` warning
//! - `infer_terraform_resource_by_slug("amazon-s3")` resolves `"aws_s3_bucket"`

use std::collections::BTreeMap;
use std::error::Error;

use p2a_catalog::CatalogRegistry;
use p2a_iac::{generate_iac_bundle, infer_terraform_resource_by_slug, IacTargetFormat};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, EdgeRelation, FlowDirection, Node, NodeIacSlot, NodeKind,
    Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_validator::ValidatorOptions;

fn doc_with_unmapped_nodes() -> ArchitectureDocument {
    let containers = vec![Container {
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

    let s3_node = Node {
        id: "s3_assets".to_string(),
        kind: NodeKind::Service,
        label: "Assets Bucket".to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: "service:storage:amazon-simple-storage-service".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("storage".to_string()),
            slug: "amazon-simple-storage-service".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    };

    // Node with a valid TF type that has no CDK construct or CFN resource mapping.
    let unmapped_node = Node {
        id: "dx_link".to_string(),
        kind: NodeKind::Service,
        label: "Direct Connect".to_string(),
        subtitle: None,
        parent: Some("aws_cloud".to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: "service:networking-content-delivery:aws-direct-connect".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("networking-content-delivery".to_string()),
            slug: "aws-direct-connect".to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: Some(NodeIacSlot {
            resource_type: Some("aws_dx_connection".to_string()),
            resource_name: Some("dx_link".to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    };

    let edge = Edge {
        id: "e_s3_dx".to_string(),
        from: "s3_assets".to_string(),
        to: "dx_link".to_string(),
        label: None,
        description: None,
        direction: EdgeDirection::OneWay,
        relation: Some(EdgeRelation::DataRead),
        style: None,
        iac_dependency: None,
        simulation_action: None,
    };

    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: "s0_unmapped_iac".to_string(),
            title: "S0 Unmapped IaC Test".to_string(),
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
                containers,
                nodes: vec![s3_node, unmapped_node],
                edges: vec![edge],
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        extensions: BTreeMap::new(),
    }
}

#[test]
fn cdk_and_cfn_never_emit_fake_waitcondition_or_custom_resource_and_warn_honestly(
) -> Result<(), Box<dyn Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = doc_with_unmapped_nodes();

    // 1. CDK TypeScript: never emits WaitConditionHandle or cdk:CfnResource for unmapped node.
    let cdk = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CdkTypeScript,
        ValidatorOptions::default(),
    )?;
    let stack_ts = cdk
        .files
        .get("lib/architecture-stack.ts")
        .ok_or("missing lib/architecture-stack.ts")?;
    assert!(!stack_ts.contains("WaitConditionHandle"));
    assert!(
        !cdk.mapped_resources
            .iter()
            .any(|r| r.contains("CfnResource") || r.contains("WaitConditionHandle")),
        "CDK mapped_resources must not contain fake CfnResource/WaitConditionHandle: {:?}",
        cdk.mapped_resources
    );
    assert!(
        cdk.mapped_resources
            .iter()
            .any(|r| r == "cdk:s3.Bucket.s3_assets"),
        "expected s3_assets to stay mapped"
    );
    assert!(
        cdk.unmapped_ids.contains(&"dx_link".to_string()),
        "CDK unmapped_ids must contain dx_link: {:?}",
        cdk.unmapped_ids
    );
    assert!(
        cdk.warnings
            .iter()
            .any(|w| w.code == "IAC_UNMAPPED_RESOURCE_TYPE" && w.element_id == "dx_link"),
        "CDK warnings must include IAC_UNMAPPED_RESOURCE_TYPE for dx_link: {:?}",
        cdk.warnings
    );

    // 2. CloudFormation: never emits AWS::CloudFormation::CustomResource for unmapped node.
    let cfn = generate_iac_bundle(
        &doc,
        &registry,
        None,
        IacTargetFormat::CloudFormation,
        ValidatorOptions::default(),
    )?;
    let yaml = cfn
        .files
        .get("template.yaml")
        .ok_or("missing template.yaml")?;
    assert!(!yaml.contains("AWS::CloudFormation::CustomResource"));
    assert!(
        !cfn.mapped_resources
            .iter()
            .any(|r| r.contains("CustomResource")),
        "CFN mapped_resources must not contain CustomResource: {:?}",
        cfn.mapped_resources
    );
    assert!(
        cfn.mapped_resources
            .iter()
            .any(|r| r.starts_with("AWS::S3::Bucket.")),
        "expected S3 bucket to stay mapped"
    );
    assert!(
        cfn.unmapped_ids.contains(&"dx_link".to_string()),
        "CFN unmapped_ids must contain dx_link: {:?}",
        cfn.unmapped_ids
    );
    assert!(
        cfn.warnings
            .iter()
            .any(|w| w.code == "IAC_UNMAPPED_RESOURCE_TYPE" && w.element_id == "dx_link"),
        "CFN warnings must include IAC_UNMAPPED_RESOURCE_TYPE for dx_link: {:?}",
        cfn.warnings
    );
    // Edge to unmapped node must not leave a broken DependsOn pointing at missing logical ID.
    assert!(!yaml.contains("DependsOn:"));
    Ok(())
}

#[test]
fn infer_terraform_resource_by_slug_maps_amazon_s3_to_aws_s3_bucket() {
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-s3"),
        Some("aws_s3_bucket")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-simple-storage-service"),
        Some("aws_s3_bucket")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("unknown-custom-widget"),
        None
    );
}
