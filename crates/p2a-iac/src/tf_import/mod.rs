//! Pure offline Terraform HCL source importer (`ECA-4`, §6 C1).
//!
//! Parses Terraform `.tf` files into a canonical preview `ArchitectureDocument` with stable
//! Terraform-address identities (`tf:<type>.<name>`), catalog mapping across core AWS
//! resource types, and opaque preservation (`IAC_UNKNOWN_RESOURCE`) for unrecognized types.

mod builder;
mod edge;
mod genai_containers;
mod hcl_context;
mod mapping;
mod module_mapper;
mod serverless;

use std::collections::BTreeMap;

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, DocumentMeta, Edge, FlowDirection, Node,
    Topology,
};
use p2a_schema::profiles::{DocumentProfiles, IacProfileConfig};
use p2a_schema::projection::PageProjections;
use p2a_security_core::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::hcl_validate::{
    parse_hcl_blocks, validate_hcl_files, HclValidationReport, ParsedHclBlock,
};
use crate::IacWarning;
use builder::{ParsedTfResource, TfImportBuilder};
use hcl_context::{
    expand_body_with_aliases, extract_hcl_context, redacted_iac_variables, register_data_source,
    resolve_attrs_with_context, strip_quotes, ParsedTfModule, TfHclContext,
};
use module_mapper::{register_tf_module, wire_module_references};

pub(crate) use mapping::{map_terraform_resource_type, TfMapping};

/// Preview output returned by Terraform HCL, Terraform JSON, and CloudFormation/CDK importers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IacImportPreview {
    pub source_kind: String,
    pub source_id: String,
    pub document: ArchitectureDocument,
    pub mapped_count: usize,
    pub unknown_resources: Vec<OpaqueIacResource>,
    pub warnings: Vec<IacWarning>,
    pub validation: Option<HclValidationReport>,
    pub requires_approval: bool,
}

/// Raw/opaque representation of an IaC resource that could not be mapped without guessing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpaqueIacResource {
    pub address: String,
    pub resource_type: String,
    pub raw_summary: String,
}

pub(crate) fn sanitize_stable_id(prefix: &str, raw: &str) -> String {
    let mut out = String::from(prefix);
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.len() <= 64 {
        return out;
    }
    let mut h = Sha256::new();
    h.update(prefix.as_bytes());
    h.update(b":");
    h.update(raw.as_bytes());
    let digest = hex::encode(h.finalize());
    let head: String = out.chars().take(55).collect();
    format!("{head}_{}", &digest[..8])
}

/// Imports one or more Terraform `.tf` source files offline into a preview `ArchitectureDocument`.
pub fn import_terraform_hcl(source_id: &str, files: &BTreeMap<String, String>) -> IacImportPreview {
    let validation = validate_hcl_files(files);
    let mut all_blocks: Vec<ParsedHclBlock> = Vec::new();
    for (fname, content) in files {
        let (blocks, _) = parse_hcl_blocks(fname, content);
        all_blocks.extend(blocks);
    }
    let ctx = extract_hcl_context(&all_blocks);
    let (parsed_resources, parsed_modules, mut addr_to_id) =
        collect_parsed_tf_blocks(&all_blocks, &ctx);

    let mut builder = TfImportBuilder::new(source_id);
    let mut module_node_ids = BTreeMap::new();
    let redactor = Redactor::new();
    for m in &parsed_modules {
        register_tf_module(
            m,
            &mut builder,
            &mut addr_to_id,
            &mut module_node_ids,
            &redactor,
        );
    }
    for res in &parsed_resources {
        if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
            if res.is_data {
                register_data_source(res, stable_id, &mut builder);
            } else {
                builder.register_resource(res, stable_id);
            }
        }
    }
    let mut edge_seen = builder.wire_references(&parsed_resources, &addr_to_id);
    wire_module_references(
        &parsed_modules,
        &module_node_ids,
        &addr_to_id,
        &mut builder,
        &mut edge_seen,
    );

    let mapped_count = builder.containers.len().saturating_sub(1) + builder.nodes.len();
    let doc = build_tf_document(
        source_id,
        builder.containers,
        builder.nodes,
        builder.edges,
        &builder.unknown_resources,
        &ctx,
        &redactor,
    );

    IacImportPreview {
        source_kind: "terraform_source".to_string(),
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources: builder.unknown_resources,
        warnings: builder.warnings,
        validation: Some(validation),
        requires_approval: true,
    }
}

fn collect_parsed_tf_blocks(
    blocks: &[ParsedHclBlock],
    ctx: &TfHclContext,
) -> (
    Vec<ParsedTfResource>,
    Vec<ParsedTfModule>,
    BTreeMap<String, String>,
) {
    let mut addr_to_id = BTreeMap::new();
    let mut parsed_resources = Vec::new();
    let mut parsed_modules = Vec::new();
    for b in blocks {
        if b.block_type == "resource" && b.labels.len() >= 2 {
            let rtype = b.labels[0].clone();
            let rname = b.labels[1].clone();
            let addr = format!("{rtype}.{rname}");
            let stable_id = sanitize_stable_id("tf_", &addr);
            addr_to_id.insert(addr.clone(), stable_id);
            parsed_resources.push(ParsedTfResource {
                addr,
                rtype,
                rname,
                is_data: false,
                attrs: resolve_attrs_with_context(&b.attributes, ctx),
                body: expand_body_with_aliases(&b.raw_body, ctx),
            });
        } else if b.block_type == "data" && b.labels.len() >= 2 {
            let rtype = b.labels[0].clone();
            let rname = b.labels[1].clone();
            let addr = format!("data.{rtype}.{rname}");
            let stable_id = sanitize_stable_id("tf_data_", &format!("{rtype}.{rname}"));
            addr_to_id.insert(addr.clone(), stable_id);
            parsed_resources.push(ParsedTfResource {
                addr,
                rtype,
                rname,
                is_data: true,
                attrs: resolve_attrs_with_context(&b.attributes, ctx),
                body: expand_body_with_aliases(&b.raw_body, ctx),
            });
        } else if b.block_type == "module" && !b.labels.is_empty() {
            let name = b.labels[0].clone();
            let addr = format!("module.{name}");
            let attrs = resolve_attrs_with_context(&b.attributes, ctx);
            let source = attrs
                .get("source")
                .map(|s| strip_quotes(s))
                .unwrap_or_default();
            parsed_modules.push(ParsedTfModule {
                addr,
                name,
                source,
                attrs,
                body: expand_body_with_aliases(&b.raw_body, ctx),
            });
        }
    }
    (parsed_resources, parsed_modules, addr_to_id)
}

fn build_tf_document(
    source_id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    unknown_resources: &[OpaqueIacResource],
    ctx: &TfHclContext,
    redactor: &Redactor,
) -> ArchitectureDocument {
    let mut extensions: BTreeMap<String, Value> = BTreeMap::new();
    if !unknown_resources.is_empty() {
        extensions.insert(
            "x-iac-opaque-resources".to_string(),
            serde_json::to_value(unknown_resources).unwrap_or_else(|_| json!([])),
        );
    }
    let mut profiles = DocumentProfiles::default();
    if !ctx.variables.is_empty() {
        profiles.iac = Some(IacProfileConfig {
            target: Some("terraform".to_string()),
            provider_version: None,
            variables: redacted_iac_variables(&ctx.variables, redactor),
        });
    }

    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: sanitize_stable_id("tf_import_", source_id),
            title: format!("Terraform Import — {source_id}"),
            description: Some("Read-only offline Terraform HCL import preview".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["terraform".to_string(), "import".to_string()],
        },
        profiles,
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Imported Terraform".to_string(),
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
        extensions,
    }
}
