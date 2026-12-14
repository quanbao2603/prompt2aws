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
mod error;
mod hcl_emit;
pub mod hcl_validate;
mod hygiene;
mod mapping;
mod multipage;
mod network_emit;
mod security_emit;
pub mod tf_import;
pub mod tf_json_import;
mod types;

pub use cfn_import::{import_cloudformation_template, MAX_CFN_RESOURCES};
pub use error::{iac_error_codes, IacError};
pub use hcl_validate::{
    parse_hcl_blocks, validate_hcl_files, HclDiagnostic, HclSeverity, HclValidationReport,
    ParsedHclBlock, MAX_HCL_BYTES, MAX_HCL_DEPTH,
};
pub use mapping::infer_terraform_resource_by_slug;
pub use multipage::{generate_iac_multipage_bundle, generate_terraform_multipage};
pub use tf_import::{import_terraform_hcl, IacImportPreview, OpaqueIacResource};
pub use tf_json_import::{import_terraform_json, MAX_TF_JSON_BYTES};
pub use types::{IacProvenance, IacTargetFormat, IacWarning, TerraformBundle};

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ArchitecturePage,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::cdk_emit::emit_cdk_typescript_bundle;
use crate::cfn_emit::emit_cloudformation_yaml;
use crate::cycles::build_dependency_map;
use crate::hcl_emit::{build_file_header, emit_providers_tf, emit_variables_tf, MainTfEmitter};
use crate::hygiene::scan_secret_hygiene;
use crate::mapping::resolve_node_mappings;
use crate::network_emit::emit_vpc_networking;
use crate::security_emit::emit_security_and_iam;

pub const IAC_GENERATOR_VERSION: &str = "p2a-iac/1";

/// Generates a deterministic offline IaC starter bundle in the requested target format
/// (`Terraform`, `CloudFormation`, or `CdkTypeScript`) for a validated page.
pub fn generate_iac_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
) -> Result<TerraformBundle, IacError> {
    match format {
        IacTargetFormat::Terraform => {
            generate_terraform_bundle(doc, registry, page_id, validator_options)
        }
        IacTargetFormat::CloudFormation | IacTargetFormat::CdkTypeScript => {
            generate_non_tf_bundle(doc, registry, page_id, format, validator_options)
        }
    }
}

/// Generates a deterministic offline Terraform HCL baseline bundle for a validated page.
pub fn generate_terraform_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    validator_options: ValidatorOptions,
) -> Result<TerraformBundle, IacError> {
    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }

    let canonical = canonicalize_document(doc);
    let page = resolve_page(&canonical, page_id)?;
    scan_secret_hygiene(&canonical, page)?;

    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let default_region = canonical
        .meta
        .default_region
        .as_deref()
        .unwrap_or("us-east-1");
    let provider_ver = canonical
        .profiles
        .iac
        .as_ref()
        .and_then(|i| i.provider_version.as_deref())
        .unwrap_or("~> 5.0");

    let resolved_page_id = page.id.clone();
    let header = build_file_header(&canonical, page, &topo_fp);
    let mut page_out =
        generate_terraform_page_files(&canonical, page, registry, &topo_fp, default_region)?;
    let mut files = BTreeMap::new();
    files.insert(
        "providers.tf".to_string(),
        emit_providers_tf(&header, provider_ver),
    );
    files.append(&mut page_out.files);

    Ok(TerraformBundle {
        provenance: IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            page_id: resolved_page_id,
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            catalog_content_hash: registry.catalog().content_hash.clone(),
        },
        files,
        mapped_resources: page_out.mapped_resources,
        unmapped_ids: page_out.unmapped_ids,
        warnings: page_out.warnings,
        requires_approval: true,
    })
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
    let mut sec_out = emit_security_and_iam(
        &header,
        page,
        &mapping.node_tf_type,
        &mapping.bedrock_targets,
        &existing_addrs,
        &emitter.tf_ref_by_element,
    );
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

fn generate_non_tf_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
) -> Result<TerraformBundle, IacError> {
    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }

    let canonical = canonicalize_document(doc);
    let page = resolve_page(&canonical, page_id)?;
    scan_secret_hygiene(&canonical, page)?;

    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;

    let mut tf_ref_by_element = BTreeMap::new();
    let mut mapping = resolve_node_mappings(page, registry, &mut tf_ref_by_element);
    let _deps = build_dependency_map(&page.topology.edges, &tf_ref_by_element)?;

    let (files, mapped_resources) = match format {
        IacTargetFormat::CloudFormation => {
            let mut cfn_res = emit_cloudformation_yaml(&canonical, page, &topo_fp, &mapping)?;
            mapping.warnings.append(&mut cfn_res.warnings);
            mapping.unmapped_ids.append(&mut cfn_res.extra_unmapped_ids);
            let mut f = BTreeMap::new();
            f.insert("template.yaml".to_string(), cfn_res.yaml);
            (f, cfn_res.mapped_resources)
        }
        IacTargetFormat::CdkTypeScript => {
            let (f, mr, mut cdk_warnings) =
                emit_cdk_typescript_bundle(&canonical, page, &topo_fp, &mapping);
            mapping.warnings.append(&mut cdk_warnings);
            (f, mr)
        }
        IacTargetFormat::Terraform => (BTreeMap::new(), Vec::new()),
    };

    let resolved_page_id = page.id.clone();
    Ok(TerraformBundle {
        provenance: IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            page_id: resolved_page_id,
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            catalog_content_hash: registry.catalog().content_hash.clone(),
        },
        files,
        mapped_resources,
        unmapped_ids: mapping.unmapped_ids,
        warnings: mapping.warnings,
        requires_approval: true,
    })
}

fn resolve_page<'a>(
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
