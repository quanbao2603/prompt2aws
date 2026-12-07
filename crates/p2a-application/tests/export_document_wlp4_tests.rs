//! Application tests for canonical YAML/JSON, multi-page Draw.io export, and IaC layout preview (`WLP-4`).

use std::collections::BTreeMap;

use p2a_application::{
    ApplicationError, CanonicalExportFormat, DocumentExportRequest, PureAppServices,
    MAX_IAC_PREVIEW_BYTES,
};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::PageProjections;
use p2a_schema::{
    fingerprint_topology, parse_json, parse_yaml, ArchitectureDocument, ArchitecturePage,
    CatalogEntryKind, CatalogRef, Container, ContainerKind, DocumentMeta, FlowDirection, Node,
    NodeKind, Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

fn build_doc_with_pages(page_count: usize) -> ArchitectureDocument {
    let pages = (1..=page_count)
        .map(|idx| ArchitecturePage {
            id: format!("page_{idx}"),
            name: format!("Page {idx}"),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers: vec![Container {
                    id: format!("vpc_{idx}"),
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
                nodes: vec![Node {
                    id: format!("fn_{idx}"),
                    kind: NodeKind::Service,
                    label: format!("Lambda {idx}"),
                    subtitle: None,
                    parent: Some(format!("vpc_{idx}")),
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
                }],
                edges: Vec::new(),
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        })
        .collect();

    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 4,
        meta: DocumentMeta {
            id: "doc_wlp4_app".to_string(),
            title: "WLP-4 Canonical Test".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages,
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

#[test]
fn yaml_and_json_export_roundtrip_matches_fingerprint_including_pageless_docs(
) -> Result<(), Box<dyn std::error::Error>> {
    let services = PureAppServices::from_embedded()?;

    // 1. Multi-page document round-trip.
    let doc = build_doc_with_pages(2);
    let expected_fp = fingerprint_topology(&doc)?;

    let yaml_res = services.export_document(
        &doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Yaml,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(yaml_res.output.format, "yaml");
    assert_eq!(yaml_res.output.provenance.page_id, "*");
    assert_eq!(yaml_res.output.provenance.layout_version, 0);
    assert_eq!(yaml_res.validation_gate, "warn");
    let parsed_yaml = parse_yaml(yaml_res.output.as_str()?)?;
    assert_eq!(fingerprint_topology(&parsed_yaml)?, expected_fp);

    let json_res = services.export_document(
        &doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Json,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(json_res.output.format, "json");
    let parsed_json = parse_json(json_res.output.as_str()?)?;
    assert_eq!(fingerprint_topology(&parsed_json)?, expected_fp);

    // 2. Page-less document serializes cleanly under default "warn" gate, blocks when requested.
    let pageless = build_doc_with_pages(0);
    let pageless_fp = fingerprint_topology(&pageless)?;
    let pageless_yaml = services.export_document(
        &pageless,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Yaml,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(pageless_yaml.validation_gate, "warn");
    assert!(pageless_yaml.validation.has_errors());
    assert_eq!(
        fingerprint_topology(&parse_yaml(pageless_yaml.output.as_str()?)?)?,
        pageless_fp
    );

    let blocked = services.export_document(
        &pageless,
        &DocumentExportRequest {
            format: CanonicalExportFormat::Json,
            block_on_errors: true,
            ..Default::default()
        },
        &NeverCancelled,
    );
    assert!(matches!(
        blocked,
        Err(ApplicationError::ValidationBlocked { .. })
    ));
    Ok(())
}

#[test]
fn drawio_multipage_export_document_renders_three_diagrams(
) -> Result<(), Box<dyn std::error::Error>> {
    let services = PureAppServices::from_embedded()?;
    let doc = build_doc_with_pages(3);
    let res = services.export_document(
        &doc,
        &DocumentExportRequest {
            format: CanonicalExportFormat::DrawioMultipage,
            ..Default::default()
        },
        &NeverCancelled,
    )?;
    assert_eq!(res.output.format, "drawio_multipage");
    assert_eq!(res.layouts.len(), 3);
    assert_eq!(res.validation_gate, "block");
    let xml = res.output.as_str()?;
    assert_eq!(xml.matches("<diagram ").count(), 3);

    let pageless = build_doc_with_pages(0);
    let err = services.export_document(
        &pageless,
        &DocumentExportRequest {
            format: CanonicalExportFormat::DrawioMultipage,
            ..Default::default()
        },
        &NeverCancelled,
    );
    assert!(matches!(
        err,
        Err(ApplicationError::InvalidInput {
            code: "EMPTY_PAGES",
            ..
        })
    ));
    Ok(())
}

#[test]
fn iac_import_preview_with_layout_handles_valid_blocked_and_oversized(
) -> Result<(), Box<dyn std::error::Error>> {
    let services = PureAppServices::from_embedded()?;

    let valid_tf = r#"
resource "aws_vpc" "main" {
  cidr_block = "10.0.0.0/16"
}
resource "aws_lambda_function" "api" {
  function_name = "api"
  vpc_config {
    subnet_ids = [aws_vpc.main.id]
  }
}
"#;
    let valid_bundle = services.import_iac_preview_with_layout(
        "terraform",
        "valid_tf",
        valid_tf,
        &NeverCancelled,
    )?;
    assert!(valid_bundle.preview.mapped_count >= 2);
    assert_eq!(valid_bundle.page_layouts.len(), 1);
    assert!(valid_bundle.layout_unavailable_reason.is_none());

    // Orphan subnet placed directly under aws_cloud triggers VALIDATOR_INVALID_CONTAINER_HIERARCHY.
    let blocked_tf = r#"
resource "aws_subnet" "orphan" {
  cidr_block = "10.0.1.0/24"
}
"#;
    let blocked_bundle = services.import_iac_preview_with_layout(
        "terraform",
        "blocked_tf",
        blocked_tf,
        &NeverCancelled,
    )?;
    assert!(blocked_bundle.validation.has_errors());
    assert!(blocked_bundle.page_layouts.is_empty());
    assert!(blocked_bundle.layout_unavailable_reason.is_some());

    let huge = "a".repeat(MAX_IAC_PREVIEW_BYTES + 1);
    let too_big =
        services.import_iac_preview_with_layout("terraform", "huge", &huge, &NeverCancelled);
    assert!(matches!(
        too_big,
        Err(ApplicationError::InvalidInput {
            code: "PREVIEW_SIZE_LIMIT_EXCEEDED",
            ..
        })
    ));
    Ok(())
}
