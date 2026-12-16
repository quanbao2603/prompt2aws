//! Pure deterministic Terraform HCL baseline generator (`p2a-iac`, `AGENTS.md` §4 & §8).
//!
//! Architectural invariants:
//! - 100% offline pure core (zero OS, network, or runtime dependencies; never shells out to `terraform`,
//!   never executes `terraform apply` or `terraform destroy`).
//! - Blocks generation on blocking `p2a-validator` errors or plaintext secrets in variables/custom_args.
//! - Emits deterministic `providers.tf`, `variables.tf`, `main.tf`, `outputs.tf` with provenance
//!   and explicit `requires_approval = true`.

mod cdk_emit;
mod cfn_emit;
pub mod cfn_import;
mod cycles;
mod descriptors;
mod error;
mod hcl_emit;
pub mod hcl_validate;
mod hygiene;
mod mapping;
mod model_helpers;
mod multipage;
mod network_emit;
mod node_args;
pub mod registry;
mod security_emit;
pub mod tf_import;
pub mod tf_json_import;
mod types;

pub use cfn_import::{import_cloudformation_template, MAX_CFN_RESOURCES};
pub use descriptors::{
    by_cfn_type, by_tf_type, descriptor, AwsResourceDescriptor, AwsResourceKey, CatalogMappingMeta,
    CdkConstructSpec, CdkTemplateKind, CfnResourceTemplate, CfnStaticProp, DefaultResourceProps,
    HclResourceTemplate, IamDefaultActions, ResourceKindClass, SecurityPattern, SecurityTier,
    AWS_RESOURCE_DESCRIPTORS,
};
pub use error::{iac_error_codes, IacError};
pub use hcl_validate::{
    parse_hcl_blocks, validate_hcl_files, HclDiagnostic, HclSeverity, HclValidationReport,
    ParsedHclBlock, MAX_HCL_BYTES, MAX_HCL_DEPTH,
};
pub use mapping::infer_terraform_resource_by_slug;
pub use multipage::{generate_iac_multipage_bundle, generate_terraform_multipage};
pub use registry::{
    CdkTypeScriptEmitter, CloudFormationEmitter, CloudFormationImporter, IacEmitContext,
    IacFormatEmitter, IacFormatImporter, IacImportResult, IacRegistry, TerraformHclEmitter,
    TerraformHclImporter, TerraformJsonImporter,
};
pub use tf_import::{import_terraform_hcl, IacImportPreview, OpaqueIacResource};
pub use tf_json_import::{import_terraform_json, MAX_TF_JSON_BYTES};
pub use types::{
    IacBundle, IacProvenance, IacSourceFile, IacSourceKind, IacTargetFormat, IacWarning,
    TerraformBundle,
};

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ArchitecturePage,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::cycles::build_dependency_map;
use crate::hcl_emit::{build_file_header, emit_variables_tf, MainTfEmitter};
use crate::hygiene::scan_secret_hygiene;
use crate::mapping::{resolve_node_mappings, NodeMappingResult};
use crate::network_emit::emit_vpc_networking;
use crate::security_emit::{emit_security_and_iam, SecurityEmitRequest};

pub const IAC_GENERATOR_VERSION: &str = "p2a-iac/1";

/// Generates a deterministic offline IaC starter bundle in the requested target format
/// (`Terraform`, `CloudFormation`, or `CdkTypeScript`) for a validated page.
pub fn generate_iac_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
) -> Result<IacBundle, IacError> {
    let ctx = IacEmitContext {
        doc,
        catalog: registry,
        page_id,
        validator_options,
    };
    IacRegistry::builtin().emit(format, &ctx)
}

/// Generates a deterministic offline Terraform HCL baseline bundle for a validated page.
pub fn generate_terraform_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    validator_options: ValidatorOptions,
) -> Result<IacBundle, IacError> {
    generate_iac_bundle(
        doc,
        registry,
        page_id,
        IacTargetFormat::Terraform,
        validator_options,
    )
}

pub(crate) struct PageTfFiles {
    pub(crate) files: BTreeMap<String, String>,
    pub(crate) mapped_resources: Vec<String>,
    pub(crate) unmapped_ids: Vec<String>,
    pub(crate) warnings: Vec<IacWarning>,
}

pub(crate) fn generate_terraform_page_files(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
    registry: &CatalogRegistry,
    topo_fp: &str,
    default_region: &str,
) -> Result<PageTfFiles, IacError> {
    let header = build_file_header(canonical, page, topo_fp);
    let mut emitter = MainTfEmitter::new(&header);
    emitter.emit_containers(page);
    let mut mapping = resolve_node_mappings(page, registry, &mut emitter.tf_ref_by_element);
    let variables_tf = emit_variables_tf(
        &header,
        canonical,
        page,
        &mapping.node_tf_type,
        &emitter.tf_ref_by_element,
        default_region,
    );
    let deps_by_node = build_dependency_map(&page.topology.edges, &emitter.tf_ref_by_element)?;
    emitter.emit_nodes(page, &mapping.node_tf_type, &deps_by_node);
    mapping.warnings.append(&mut emitter.warnings);

    let mut existing_addrs: BTreeSet<String> = emitter.mapped_resources.iter().cloned().collect();
    for addr in emitter.tf_ref_by_element.values() {
        existing_addrs.insert(addr.clone());
    }
    let net_out = emit_vpc_networking(&header, page, &existing_addrs, &emitter.tf_ref_by_element);
    for addr in &net_out.emitted_resources {
        existing_addrs.insert(addr.clone());
        emitter.mapped_resources.push(addr.clone());
    }
    let mut sec_out = emit_security_and_iam(&SecurityEmitRequest {
        header: &header,
        page,
        node_tf_type: &mapping.node_tf_type,
        bedrock_targets: &mapping.bedrock_targets,
        existing_addrs: &existing_addrs,
        tf_ref_by_element: &emitter.tf_ref_by_element,
    });
    for addr in &sec_out.emitted_resources {
        emitter.mapped_resources.push(addr.clone());
    }
    mapping.warnings.append(&mut sec_out.warnings);

    let mut files = BTreeMap::new();
    files.insert("variables.tf".to_string(), variables_tf);
    files.insert("main.tf".to_string(), emitter.main_tf);
    files.insert("outputs.tf".to_string(), emitter.outputs_tf);
    if !net_out.emitted_resources.is_empty() {
        files.insert("network.tf".to_string(), net_out.network_tf);
    }
    if !sec_out.emitted_resources.is_empty() {
        files.insert("security.tf".to_string(), sec_out.security_tf);
    }

    Ok(PageTfFiles {
        files,
        mapped_resources: emitter.mapped_resources,
        unmapped_ids: mapping.unmapped_ids,
        warnings: mapping.warnings,
    })
}

pub(crate) struct PreparedEmitPage {
    pub(crate) canonical: ArchitectureDocument,
    pub(crate) page: ArchitecturePage,
    pub(crate) topo_fp: String,
    pub(crate) full_fp: String,
}

impl PreparedEmitPage {
    pub(crate) fn provenance(&self, catalog: &CatalogRegistry) -> IacProvenance {
        IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: self.canonical.meta.id.clone(),
            document_revision: self.canonical.document_revision,
            page_id: self.page.id.clone(),
            topology_fingerprint: self.topo_fp.clone(),
            full_fingerprint: self.full_fp.clone(),
            catalog_content_hash: catalog.catalog().content_hash.clone(),
        }
    }
}

pub(crate) fn prepare_validated_page(
    ctx: &IacEmitContext<'_>,
) -> Result<PreparedEmitPage, IacError> {
    let validator = ArchitectureValidator::new(ctx.catalog);
    let report = validator.validate(ctx.doc, ctx.validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }
    let canonical = canonicalize_document(ctx.doc);
    let page = resolve_page(&canonical, ctx.page_id)?.clone();
    scan_secret_hygiene(&canonical, &page)?;

    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    Ok(PreparedEmitPage {
        canonical,
        page,
        topo_fp,
        full_fp,
    })
}

pub(crate) fn resolve_validated_mapping(
    ctx: &IacEmitContext<'_>,
    prepared: &PreparedEmitPage,
) -> Result<NodeMappingResult, IacError> {
    let mut tf_ref_by_element = BTreeMap::new();
    let mapping = resolve_node_mappings(&prepared.page, ctx.catalog, &mut tf_ref_by_element);
    let _deps = build_dependency_map(&prepared.page.topology.edges, &tf_ref_by_element)?;
    Ok(mapping)
}

pub(crate) fn resolve_page<'a>(
    canonical: &'a ArchitectureDocument,
    page_id: Option<&str>,
) -> Result<&'a ArchitecturePage, IacError> {
    match page_id {
        Some(pid) => {
            canonical
                .pages
                .iter()
                .find(|p| p.id == pid)
                .ok_or_else(|| IacError::PageNotFound {
                    page_id: pid.to_string(),
                })
        }
        None => canonical
            .pages
            .first()
            .ok_or_else(|| IacError::PageNotFound {
                page_id: "<first>".to_string(),
            }),
    }
}
