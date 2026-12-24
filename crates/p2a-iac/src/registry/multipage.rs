//! Multi-page IaC projection generating per-page Terraform modules or per-page bundles (`CORE-P2-2`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::checks::scan_secret_hygiene;
use crate::hcl_emit::{build_file_header, emit_providers_tf, emit_variables_tf};
use crate::registry::{IacEmitContext, IacRegistry};
use crate::{
    generate_iac_bundle_with_overrides, generate_terraform_page_files, IacBundle, IacEmitOverrides,
    IacError, IacProvenance, IacTargetFormat, IAC_GENERATOR_VERSION,
};

fn sanitize_module_dir(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "page".to_string()
    } else {
        out
    }
}

/// Generates a deterministic offline IaC bundle across all pages of `doc` (`Terraform` emits
/// per-page child modules under `modules/<page_id>/` wired from root `main.tf`).
pub fn generate_iac_multipage_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
) -> Result<IacBundle, IacError> {
    generate_iac_multipage_bundle_with_overrides(doc, registry, format, validator_options, None)
}

/// Generates a multi-page IaC bundle with optional user overrides applied to root and page files.
pub fn generate_iac_multipage_bundle_with_overrides(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
    overrides: Option<&IacEmitOverrides>,
) -> Result<IacBundle, IacError> {
    match format {
        IacTargetFormat::Terraform => {
            generate_terraform_multipage_with_overrides(doc, registry, validator_options, overrides)
        }
        other => generate_non_tf_multipage(doc, registry, other, validator_options, overrides),
    }
}

/// Generates a multi-page Terraform HCL bundle with root composition + per-page modules under `modules/<page_id>/`.
pub fn generate_terraform_multipage(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    validator_options: ValidatorOptions,
) -> Result<IacBundle, IacError> {
    generate_terraform_multipage_with_overrides(doc, registry, validator_options, None)
}

fn generate_terraform_multipage_with_overrides(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    validator_options: ValidatorOptions,
    overrides: Option<&IacEmitOverrides>,
) -> Result<IacBundle, IacError> {
    if doc.pages.len() <= 1 {
        return generate_iac_bundle_with_overrides(
            doc,
            registry,
            None,
            IacTargetFormat::Terraform,
            validator_options,
            overrides,
        );
    }

    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }

    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let sanitized = overrides.map(|o| o.sanitized());
    let ov = sanitized.as_ref().filter(|o| !o.is_empty());
    let default_region = ov.and_then(|o| o.region.as_deref()).unwrap_or_else(|| {
        canonical
            .meta
            .default_region
            .as_deref()
            .unwrap_or("us-east-1")
    });
    let provider_ver = ov
        .and_then(|o| o.provider_version.as_deref())
        .or_else(|| {
            canonical
                .profiles
                .iac
                .as_ref()
                .and_then(|i| i.provider_version.as_deref())
        })
        .unwrap_or("~> 5.0");

    let first_page = canonical
        .pages
        .first()
        .ok_or_else(|| IacError::PageNotFound {
            page_id: "<first>".to_string(),
        })?;
    let root_header = build_file_header(&canonical, first_page, &topo_fp);
    let mut files = BTreeMap::new();
    files.insert(
        "providers.tf".to_string(),
        emit_providers_tf(&root_header, provider_ver, ov),
    );
    files.insert(
        "variables.tf".to_string(),
        emit_variables_tf(
            &root_header,
            &canonical,
            first_page,
            &BTreeMap::new(),
            &BTreeMap::new(),
            default_region,
            ov,
        ),
    );

    let mut root_main = format!(
        "{root_header}\n# Multi-page Terraform root composition ({} pages)\n\n",
        canonical.pages.len()
    );
    let mut root_outputs = format!("{root_header}\n");
    let mut mapped_resources = Vec::new();
    let mut unmapped_ids = Vec::new();
    let mut warnings = Vec::new();
    let pass_env = ov.is_some_and(|o| o.has_tag_overrides());

    for page in &canonical.pages {
        scan_secret_hygiene(&canonical, page)?;
        let mod_slug = sanitize_module_dir(&page.id);
        let page_out = generate_terraform_page_files(
            &canonical,
            page,
            registry,
            &topo_fp,
            default_region,
            ov,
        )?;
        for (fname, content) in page_out.files {
            if fname == "providers.tf" {
                continue;
            }
            files.insert(format!("modules/{mod_slug}/{fname}"), content);
        }
        mapped_resources.extend(page_out.mapped_resources);
        unmapped_ids.extend(page_out.unmapped_ids);
        warnings.extend(page_out.warnings);

        let env_line = if pass_env {
            "  environment  = var.environment\n"
        } else {
            ""
        };
        root_main.push_str(&format!(
            "module \"page_{mod_slug}\" {{\n  source       = \"./modules/{mod_slug}\"\n  aws_region   = var.aws_region\n  project_name = var.project_name\n{env_line}}}\n\n"
        ));
        root_outputs.push_str(&format!(
            "output \"page_{mod_slug}_vpc_info\" {{\n  description = \"Module marker for page {}\"\n  value       = \"./modules/{mod_slug}\"\n}}\n\n",
            page.id
        ));
    }

    files.insert("main.tf".to_string(), root_main);
    files.insert("outputs.tf".to_string(), root_outputs);

    Ok(IacBundle {
        provenance: IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            page_id: "*all*".to_string(),
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            catalog_content_hash: registry.catalog().content_hash.clone(),
        },
        files,
        mapped_resources,
        unmapped_ids,
        warnings,
        requires_approval: true,
    })
}

fn generate_non_tf_multipage(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    format: IacTargetFormat,
    validator_options: ValidatorOptions,
    overrides: Option<&IacEmitOverrides>,
) -> Result<IacBundle, IacError> {
    let iac_registry = IacRegistry::builtin();
    if doc.pages.len() <= 1 {
        let ctx = IacEmitContext {
            doc,
            catalog: registry,
            page_id: None,
            validator_options,
            overrides,
        };
        return iac_registry.emit(format, &ctx);
    }
    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;

    let mut files = BTreeMap::new();
    let mut mapped_resources = Vec::new();
    let mut unmapped_ids = Vec::new();
    let mut warnings = Vec::new();

    for page in &canonical.pages {
        let ctx = IacEmitContext {
            doc: &canonical,
            catalog: registry,
            page_id: Some(&page.id),
            validator_options,
            overrides,
        };
        let single = iac_registry.emit(format, &ctx)?;
        let dir = sanitize_module_dir(&page.id);
        for (fname, content) in single.files {
            files.insert(format!("pages/{dir}/{fname}"), content);
        }
        mapped_resources.extend(single.mapped_resources);
        unmapped_ids.extend(single.unmapped_ids);
        warnings.extend(single.warnings);
    }

    Ok(IacBundle {
        provenance: IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            page_id: "*all*".to_string(),
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            catalog_content_hash: registry.catalog().content_hash.clone(),
        },
        files,
        mapped_resources,
        unmapped_ids,
        warnings,
        requires_approval: true,
    })
}
