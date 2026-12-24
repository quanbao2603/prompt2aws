//! Built-in AWS IaC emitters (`TerraformHcl`, `CloudFormation`, `CdkTypeScript`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::ArchitectureDocument;
use p2a_validator::ValidatorOptions;

use crate::cdk_emit::emit_cdk_typescript_bundle;
use crate::cfn_emit::emit_cloudformation_yaml;
use crate::hcl_emit::{build_file_header, emit_providers_tf};
use crate::types::IacError;
use crate::types::{IacBundle, IacEmitOverrides, IacTargetFormat};
use crate::{
    generate_terraform_page_files, prepare_validated_page, resolve_validated_mapping,
    PreparedEmitPage,
};

/// Context passed into [`IacFormatEmitter::emit`].
#[derive(Debug, Clone, Copy)]
pub struct IacEmitContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub catalog: &'a CatalogRegistry,
    pub page_id: Option<&'a str>,
    pub validator_options: ValidatorOptions,
    pub overrides: Option<&'a IacEmitOverrides>,
}

/// Open-Closed trait for offline Infrastructure-as-Code bundle emitters.
pub trait IacFormatEmitter: Send + Sync {
    /// Target format emitted by this implementation.
    fn format(&self) -> IacTargetFormat;

    /// Emits a deterministic offline [`IacBundle`] for the validated architecture context.
    fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError>;
}

fn apply_doc_overrides(
    prepared: &PreparedEmitPage,
    overrides: Option<&IacEmitOverrides>,
) -> ArchitectureDocument {
    let sanitized = overrides.map(|o| o.sanitized());
    let ov = sanitized.as_ref().filter(|o| !o.is_empty());
    let mut effective_doc = prepared.canonical.clone();
    if let Some(o) = ov {
        if let Some(ref region) = o.region {
            effective_doc.meta.default_region = Some(region.clone());
        }
        if let Some(ref proj) = o.project_name {
            effective_doc.meta.id = proj.clone();
        }
    }
    effective_doc
}

fn format_override_comment(prefix: &str, o: &IacEmitOverrides) -> String {
    let mut comment = String::from(prefix);
    if let Some(ref env) = o.environment {
        comment.push_str(&format!(" Environment={env}"));
    }
    for (k, v) in &o.extra_tags {
        comment.push_str(&format!(" {k}={v}"));
    }
    comment.push('\n');
    comment
}

/// Built-in Terraform HCL emitter (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`, ...).
#[derive(Debug, Default, Clone, Copy)]
pub struct TerraformHclEmitter;

impl IacFormatEmitter for TerraformHclEmitter {
    fn format(&self) -> IacTargetFormat {
        IacTargetFormat::Terraform
    }

    fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError> {
        let prepared = prepare_validated_page(ctx)?;
        let sanitized = ctx.overrides.map(|o| o.sanitized());
        let ov = sanitized.as_ref().filter(|o| !o.is_empty());
        let default_region = ov
            .and_then(|o| o.region.as_deref())
            .or(prepared.canonical.meta.default_region.as_deref())
            .unwrap_or("us-east-1");
        let provider_ver = ov
            .and_then(|o| o.provider_version.as_deref())
            .or_else(|| {
                prepared
                    .canonical
                    .profiles
                    .iac
                    .as_ref()
                    .and_then(|i| i.provider_version.as_deref())
            })
            .unwrap_or("~> 5.0");

        let header = build_file_header(&prepared.canonical, &prepared.page, &prepared.topo_fp);
        let mut page_out = generate_terraform_page_files(
            &prepared.canonical,
            &prepared.page,
            ctx.catalog,
            &prepared.topo_fp,
            default_region,
            ov,
        )?;
        let mut files = BTreeMap::new();
        files.insert(
            "providers.tf".to_string(),
            emit_providers_tf(&header, provider_ver, ov),
        );
        files.append(&mut page_out.files);

        Ok(IacBundle {
            provenance: prepared.provenance(ctx.catalog),
            files,
            mapped_resources: page_out.mapped_resources,
            unmapped_ids: page_out.unmapped_ids,
            warnings: page_out.warnings,
            requires_approval: true,
        })
    }
}

/// Built-in AWS CloudFormation YAML emitter (`template.yaml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFormationEmitter;

impl IacFormatEmitter for CloudFormationEmitter {
    fn format(&self) -> IacTargetFormat {
        IacTargetFormat::CloudFormation
    }

    fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError> {
        let prepared = prepare_validated_page(ctx)?;
        let mut mapping = resolve_validated_mapping(ctx, &prepared)?;
        let sanitized = ctx.overrides.map(|o| o.sanitized());
        let ov = sanitized.as_ref().filter(|o| !o.is_empty());
        let effective_doc = apply_doc_overrides(&prepared, ctx.overrides);
        let mut cfn_res =
            emit_cloudformation_yaml(&effective_doc, &prepared.page, &prepared.topo_fp, &mapping)?;
        if let Some(o) = ov.filter(|o| o.has_tag_overrides()) {
            let comment = format_override_comment("# prompt2aws overrides:", o);
            cfn_res.yaml = format!("{comment}{}", cfn_res.yaml);
        }
        mapping.warnings.append(&mut cfn_res.warnings);
        mapping.unmapped_ids.append(&mut cfn_res.extra_unmapped_ids);
        let mut files = BTreeMap::new();
        files.insert("template.yaml".to_string(), cfn_res.yaml);

        Ok(IacBundle {
            provenance: prepared.provenance(ctx.catalog),
            files,
            mapped_resources: cfn_res.mapped_resources,
            unmapped_ids: mapping.unmapped_ids,
            warnings: mapping.warnings,
            requires_approval: true,
        })
    }
}

/// Built-in AWS CDK v2 TypeScript emitter (`cdk.json`, `package.json`, `bin/app.ts`, `lib/architecture-stack.ts`).
#[derive(Debug, Default, Clone, Copy)]
pub struct CdkTypeScriptEmitter;

impl IacFormatEmitter for CdkTypeScriptEmitter {
    fn format(&self) -> IacTargetFormat {
        IacTargetFormat::CdkTypeScript
    }

    fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError> {
        let prepared = prepare_validated_page(ctx)?;
        let mut mapping = resolve_validated_mapping(ctx, &prepared)?;
        let sanitized = ctx.overrides.map(|o| o.sanitized());
        let ov = sanitized.as_ref().filter(|o| !o.is_empty());
        let effective_doc = apply_doc_overrides(&prepared, ctx.overrides);
        let mut cdk_res =
            emit_cdk_typescript_bundle(&effective_doc, &prepared.page, &prepared.topo_fp, &mapping);
        if let Some(o) = ov.filter(|o| o.has_tag_overrides()) {
            if let Some(stack) = cdk_res.files.get_mut("lib/architecture-stack.ts") {
                let comment = format_override_comment("// prompt2aws overrides:", o);
                *stack = format!("{comment}{stack}");
            }
        }
        mapping.warnings.append(&mut cdk_res.warnings);
        mapping.unmapped_ids.append(&mut cdk_res.extra_unmapped_ids);

        Ok(IacBundle {
            provenance: prepared.provenance(ctx.catalog),
            files: cdk_res.files,
            mapped_resources: cdk_res.mapped_resources,
            unmapped_ids: mapping.unmapped_ids,
            warnings: mapping.warnings,
            requires_approval: true,
        })
    }
}
