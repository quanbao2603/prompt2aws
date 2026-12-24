//! Multi-page Draw.io export unit & integration tests (`WLP-4`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_export::{export_drawio_multipage, DrawioExportOptions};
use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::PageProjections;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

fn build_multi_page_doc() -> ArchitectureDocument {
    let make_page = |idx: usize| -> ArchitecturePage {
        let vpc_id = format!("vpc_{idx}");
        let node_id = format!("lambda_{idx}");
        let sqs_id = format!("sqs_{idx}");
        ArchitecturePage {
            id: format!("page_{idx}"),
            name: format!("Workload Page {idx}"),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers: vec![Container {
                    id: vpc_id.clone(),
                    kind: ContainerKind::Vpc,
                    label: format!("VPC {idx}"),
                    subtitle: None,
                    parent: None,
                    icon_ref: None,
                    border_style: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    aws_ref: None,
                }],
                nodes: vec![
                    Node {
                        id: node_id.clone(),
                        kind: NodeKind::Service,
                        label: format!("Worker {idx}"),
                        subtitle: None,
                        parent: Some(vpc_id.clone()),
                        catalog_ref: Some(CatalogRef {
                            catalog_id: "aws".to_string(),
                            entry_id: "service:compute:aws-lambda".to_string(),
                            kind: CatalogEntryKind::Service,
                            category: Some("compute".to_string()),
                            slug: "aws-lambda".to_string(),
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
                    },
                    Node {
                        id: sqs_id.clone(),
                        kind: NodeKind::Queue,
                        label: format!("Queue {idx}"),
                        subtitle: None,
                        parent: Some(vpc_id),
                        catalog_ref: Some(CatalogRef {
                            catalog_id: "aws".to_string(),
                            entry_id: "service:app-integration:amazon-simple-queue-service"
                                .to_string(),
                            kind: CatalogEntryKind::Service,
                            category: Some("app-integration".to_string()),
                            slug: "amazon-simple-queue-service".to_string(),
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
                    },
                ],
                edges: vec![Edge {
                    id: format!("edge_{idx}"),
                    from: node_id,
                    to: sqs_id,
                    label: Some("send".to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                }],
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }
    };

    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 3,
        meta: DocumentMeta {
            id: "doc_multipage_drawio".to_string(),
            title: "Multi Page Architecture".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![make_page(1), make_page(2), make_page(3)],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

#[test]
fn drawio_multipage_emits_three_diagrams_and_document_provenance(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = build_multi_page_doc();
    let layouts = layout_document(
        &doc,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(layouts.len(), 3);

    let out = export_drawio_multipage(&doc, &layouts, &registry, &DrawioExportOptions::default())?;
    assert_eq!(out.format, "drawio_multipage");
    assert_eq!(out.mime_type, "application/vnd.jgraph.mxfile");
    assert_eq!(out.provenance.page_id, "*");
    assert_eq!(out.provenance.document_id, "doc_multipage_drawio");
    assert_eq!(out.provenance.document_revision, 3);

    let xml = out.as_str()?;
    assert!(xml.starts_with("<mxfile host=\"app.diagrams.net\""));
    assert_eq!(xml.matches("<diagram ").count(), 3);
    assert_eq!(xml.matches("</diagram>").count(), 3);
    assert!(xml.contains("name=\"Workload Page 1\""));
    assert!(xml.contains("name=\"Workload Page 2\""));
    assert!(xml.contains("name=\"Workload Page 3\""));
    assert!(xml.contains("</mxfile>"));
    Ok(())
}

#[test]
fn drawio_multipage_rejects_empty_or_mismatched_layouts() -> Result<(), Box<dyn std::error::Error>>
{
    let registry = CatalogRegistry::from_embedded()?;
    let doc = build_multi_page_doc();
    let layouts = layout_document(
        &doc,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let mismatch = export_drawio_multipage(
        &doc,
        &layouts[..2],
        &registry,
        &DrawioExportOptions::default(),
    );
    assert!(mismatch.is_err());

    let mut empty_doc = doc;
    empty_doc.pages.clear();
    let empty_res =
        export_drawio_multipage(&empty_doc, &[], &registry, &DrawioExportOptions::default());
    assert!(empty_res.is_err());
    Ok(())
}
