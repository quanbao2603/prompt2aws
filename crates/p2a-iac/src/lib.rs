//! Pure deterministic Terraform HCL baseline generator (`p2a-iac`, `AGENTS.md` §4 & §8).
//!
//! Architectural invariants:
//! - 100% offline & `wasm32-unknown-unknown` clean (never shells out to `terraform`,
//!   never executes `terraform apply` or `terraform destroy`).
//! - Blocks generation on blocking `p2a-validator` errors or plaintext secrets in variables/custom_args.
//! - Emits deterministic `providers.tf`, `variables.tf`, `main.tf`, `outputs.tf` with provenance
//!   and explicit `requires_approval = true`.

pub mod cfn_import;
mod cycles;
mod error;
mod hcl_emit;
pub mod hcl_validate;
mod hygiene;
mod mapping;
pub mod tf_import;
pub mod tf_json_import;
mod types;

pub use cfn_import::{import_cloudformation_template, MAX_CFN_RESOURCES};
pub use error::{iac_error_codes, IacError};
pub use hcl_validate::{
    parse_hcl_blocks, validate_hcl_files, HclDiagnostic, HclSeverity, HclValidationReport,
    ParsedHclBlock, MAX_HCL_BYTES, MAX_HCL_DEPTH,
};
pub use tf_import::{import_terraform_hcl, IacImportPreview, OpaqueIacResource};
pub use tf_json_import::{import_terraform_json, MAX_TF_JSON_BYTES};
pub use types::{IacProvenance, IacWarning, TerraformBundle};

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ArchitecturePage,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::cycles::build_dependency_map;
use crate::hcl_emit::{build_file_header, emit_providers_tf, emit_variables_tf, MainTfEmitter};
use crate::hygiene::scan_secret_hygiene;
use crate::mapping::resolve_node_mappings;

pub const IAC_GENERATOR_VERSION: &str = "p2a-iac/1";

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

    let header = build_file_header(&canonical, page, &topo_fp);
    let providers_tf = emit_providers_tf(&header, provider_ver);
    let variables_tf = emit_variables_tf(&header, &canonical, default_region);

    let mut emitter = MainTfEmitter::new(&header);
    emitter.emit_containers(page);
    let mapping = resolve_node_mappings(page, registry, &mut emitter.tf_ref_by_element);
    let deps_by_node = build_dependency_map(&page.topology.edges, &emitter.tf_ref_by_element)?;
    emitter.emit_nodes(page, &mapping.node_tf_type, &deps_by_node);

    let resolved_page_id = page.id.clone();
    let mut files = BTreeMap::new();
    files.insert("providers.tf".to_string(), providers_tf);
    files.insert("variables.tf".to_string(), variables_tf);
    files.insert("main.tf".to_string(), emitter.main_tf);
    files.insert("outputs.tf".to_string(), emitter.outputs_tf);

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
        mapped_resources: emitter.mapped_resources,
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
