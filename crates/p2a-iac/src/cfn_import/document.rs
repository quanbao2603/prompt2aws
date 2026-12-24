//! Document builder for CloudFormation/CDK import previews.

use std::collections::BTreeMap;

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, DocumentMeta, Edge, FlowDirection, Node,
    Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;

use crate::model_helpers::sanitize_stable_id;

pub(super) fn build_cfn_document(
    source_id: &str,
    is_cdk: bool,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: sanitize_stable_id("cfn_import_", source_id),
            title: format!(
                "{} Import — {source_id}",
                if is_cdk { "AWS CDK" } else { "CloudFormation" }
            ),
            description: Some(
                "Read-only offline CloudFormation/CDK template import preview".to_string(),
            ),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec![
                if is_cdk { "cdk" } else { "cloudformation" }.to_string(),
                "import".to_string(),
            ],
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Imported Stack".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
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
