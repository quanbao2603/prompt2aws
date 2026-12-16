//! Open-Closed Format Registry for IaC Emitters and Importers (`Wave S3-2`).
//!
//! Decouples `p2a-iac` orchestration (`generate_iac_bundle`, `IacRegistry`) from concrete format
//! implementations (`TerraformHcl`, `TerraformJson`, `CloudFormation`, `CdkTypeScript`).

use std::collections::BTreeMap;
use std::fmt;

use p2a_catalog::CatalogRegistry;
use p2a_schema::ArchitectureDocument;
use p2a_validator::ValidatorOptions;

use crate::cdk_emit::emit_cdk_typescript_bundle;
use crate::cfn_emit::emit_cloudformation_yaml;
use crate::cfn_import::import_cloudformation_template;
use crate::error::IacError;
use crate::hcl_emit::{build_file_header, emit_providers_tf};
use crate::tf_import::{import_terraform_hcl_files, IacImportPreview};
use crate::tf_json_import::import_terraform_json;
use crate::types::{IacBundle, IacSourceFile, IacSourceKind, IacTargetFormat};
use crate::{generate_terraform_page_files, prepare_validated_page, resolve_validated_mapping};

/// Canonical result returned by every [`IacFormatImporter`].
pub type IacImportResult = IacImportPreview;

/// Context passed into [`IacFormatEmitter::emit`].
#[derive(Debug, Clone, Copy)]
pub struct IacEmitContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub catalog: &'a CatalogRegistry,
    pub page_id: Option<&'a str>,
    pub validator_options: ValidatorOptions,
}

/// Open-Closed trait for offline Infrastructure-as-Code bundle emitters.
pub trait IacFormatEmitter: Send + Sync {
    /// Target format emitted by this implementation.
    fn format(&self) -> IacTargetFormat;

    /// Emits a deterministic offline [`IacBundle`] for the validated architecture context.
    fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError>;
}

/// Open-Closed trait for offline Infrastructure-as-Code source importers.
pub trait IacFormatImporter: Send + Sync {
    /// Source format parsed by this implementation.
    fn source_kind(&self) -> IacSourceKind;

    /// Returns `true` when `(path, content)` matches this importer's syntax/extension.
    fn can_parse(&self, path: &str, content: &str) -> bool;

    /// Parses one or more source files into a redacted [`IacImportResult`] preview.
    fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError>;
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
        let default_region = prepared
            .canonical
            .meta
            .default_region
            .as_deref()
            .unwrap_or("us-east-1");
        let provider_ver = prepared
            .canonical
            .profiles
            .iac
            .as_ref()
            .and_then(|i| i.provider_version.as_deref())
            .unwrap_or("~> 5.0");

        let header = build_file_header(&prepared.canonical, &prepared.page, &prepared.topo_fp);
        let mut page_out = generate_terraform_page_files(
            &prepared.canonical,
            &prepared.page,
            ctx.catalog,
            &prepared.topo_fp,
            default_region,
        )?;
        let mut files = BTreeMap::new();
        files.insert(
            "providers.tf".to_string(),
            emit_providers_tf(&header, provider_ver),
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
        let mut cfn_res = emit_cloudformation_yaml(
            &prepared.canonical,
            &prepared.page,
            &prepared.topo_fp,
            &mapping,
        )?;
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
        let mut cdk_res = emit_cdk_typescript_bundle(
            &prepared.canonical,
            &prepared.page,
            &prepared.topo_fp,
            &mapping,
        );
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

/// Built-in Terraform HCL `.tf` source importer.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerraformHclImporter;

impl IacFormatImporter for TerraformHclImporter {
    fn source_kind(&self) -> IacSourceKind {
        IacSourceKind::TerraformHcl
    }

    fn can_parse(&self, path: &str, content: &str) -> bool {
        let path_lower = path.to_ascii_lowercase();
        if path_lower.ends_with(".tf") || path_lower.ends_with(".tf.hcl") {
            return !content.trim().is_empty();
        }
        if path_lower.ends_with(".json")
            || path_lower.ends_with(".yaml")
            || path_lower.ends_with(".yml")
            || path_lower.ends_with(".tfstate")
        {
            return false;
        }
        content.contains("resource \"")
            || content.contains("data \"")
            || content.contains("module \"")
            || content.contains("terraform {")
            || content.contains("provider \"")
    }

    fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
        if files.is_empty() {
            return Err(IacError::InvalidInput {
                reason: "Terraform HCL importer requires at least one source file".to_string(),
            });
        }
        let source_id = first_non_empty_source_id(files, "terraform");
        Ok(import_terraform_hcl_files(source_id, files))
    }
}

/// Built-in Terraform `show -json` state/plan importer.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerraformJsonImporter;

impl IacFormatImporter for TerraformJsonImporter {
    fn source_kind(&self) -> IacSourceKind {
        IacSourceKind::TerraformJson
    }

    fn can_parse(&self, path: &str, content: &str) -> bool {
        let path_lower = path.to_ascii_lowercase();
        if path_lower.ends_with(".tf")
            || path_lower.ends_with(".yaml")
            || path_lower.ends_with(".yml")
        {
            return false;
        }
        is_tf_json_payload(content)
    }

    fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
        let (source_id, file) = single_file_source(files, "Terraform JSON", "terraform-json")?;
        import_terraform_json(source_id, &file.content)
    }
}

/// Built-in CloudFormation & CDK synthesized YAML/JSON template importer.
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFormationImporter;

impl IacFormatImporter for CloudFormationImporter {
    fn source_kind(&self) -> IacSourceKind {
        IacSourceKind::CloudFormation
    }

    fn can_parse(&self, path: &str, content: &str) -> bool {
        let path_lower = path.to_ascii_lowercase();
        if path_lower.ends_with(".tf")
            || path_lower.ends_with(".tf.hcl")
            || path_lower.ends_with(".tf.json")
            || path_lower.ends_with(".tfstate")
            || is_tf_json_payload(content)
        {
            return false;
        }
        content.contains("AWSTemplateFormatVersion")
            || (content.contains("Resources")
                && (content.contains("AWS::")
                    || path_lower.ends_with(".yaml")
                    || path_lower.ends_with(".yml")
                    || path_lower.ends_with(".template")
                    || path_lower.ends_with(".json")))
    }

    fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
        let (source_id, file) = single_file_source(files, "CloudFormation", "cloudformation")?;
        import_cloudformation_template(source_id, &file.content)
    }
}

/// Runtime registry of [`IacFormatEmitter`] and [`IacFormatImporter`] plugins.
pub struct IacRegistry {
    emitters: BTreeMap<IacTargetFormat, Box<dyn IacFormatEmitter>>,
    importers: BTreeMap<IacSourceKind, Box<dyn IacFormatImporter>>,
}

impl Default for IacRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl fmt::Debug for IacRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IacRegistry")
            .field("emitters", &self.emitters.keys().collect::<Vec<_>>())
            .field("importers", &self.importers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl IacRegistry {
    /// Creates an empty [`IacRegistry`] with no built-in emitters or importers.
    pub fn new() -> Self {
        Self {
            emitters: BTreeMap::new(),
            importers: BTreeMap::new(),
        }
    }

    /// Creates an [`IacRegistry`] pre-populated with all built-in emitters and importers.
    pub fn builtin() -> Self {
        let mut reg = Self::new();
        reg.register_emitter(TerraformHclEmitter)
            .register_emitter(CloudFormationEmitter)
            .register_emitter(CdkTypeScriptEmitter)
            .register_importer(TerraformHclImporter)
            .register_importer(TerraformJsonImporter)
            .register_importer(CloudFormationImporter);
        reg
    }

    /// Registers (or replaces) an [`IacFormatEmitter`] keyed by its [`IacFormatEmitter::format`].
    pub fn register_emitter(&mut self, emitter: impl IacFormatEmitter + 'static) -> &mut Self {
        self.emitters.insert(emitter.format(), Box::new(emitter));
        self
    }

    /// Registers (or replaces) an [`IacFormatImporter`] keyed by its [`IacFormatImporter::source_kind`].
    pub fn register_importer(&mut self, importer: impl IacFormatImporter + 'static) -> &mut Self {
        self.importers
            .insert(importer.source_kind(), Box::new(importer));
        self
    }

    /// Looks up a registered emitter for `format`.
    pub fn emitter(&self, format: IacTargetFormat) -> Option<&dyn IacFormatEmitter> {
        self.emitters.get(&format).map(AsRef::as_ref)
    }

    /// Looks up a registered importer for `kind`.
    pub fn importer(&self, kind: IacSourceKind) -> Option<&dyn IacFormatImporter> {
        self.importers.get(&kind).map(AsRef::as_ref)
    }

    /// Finds the first registered importer able to parse every file in `files`.
    pub fn detect_importer(&self, files: &[IacSourceFile]) -> Option<&dyn IacFormatImporter> {
        if files.is_empty() {
            return None;
        }
        self.importers
            .values()
            .find(|imp| files.iter().all(|f| imp.can_parse(&f.path, &f.content)))
            .map(AsRef::as_ref)
    }

    /// Emits an [`IacBundle`] via the registered [`IacFormatEmitter`] for `format`.
    pub fn emit(
        &self,
        format: IacTargetFormat,
        ctx: &IacEmitContext<'_>,
    ) -> Result<IacBundle, IacError> {
        let emitter = self.emitter(format).ok_or_else(|| IacError::InvalidInput {
            reason: format!("no IaC emitter registered for format {format:?}"),
        })?;
        emitter.emit(ctx)
    }

    /// Imports `files` using the registered [`IacFormatImporter`] for `kind`.
    pub fn import(
        &self,
        kind: IacSourceKind,
        files: &[IacSourceFile],
    ) -> Result<IacImportResult, IacError> {
        let importer = self.importer(kind).ok_or_else(|| IacError::InvalidInput {
            reason: format!("no IaC importer registered for source kind {kind:?}"),
        })?;
        importer.import(files)
    }

    /// Detects an importer matching `files` and parses them into an [`IacImportResult`].
    pub fn import_auto(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
        let importer = self
            .detect_importer(files)
            .ok_or_else(|| IacError::InvalidInput {
                reason: "unable to detect an IaC importer for the provided source files"
                    .to_string(),
            })?;
        importer.import(files)
    }

    /// Returns all currently registered target output formats.
    pub fn supported_formats(&self) -> Vec<IacTargetFormat> {
        self.emitters.keys().copied().collect()
    }

    /// Returns all currently registered import source kinds.
    pub fn supported_sources(&self) -> Vec<IacSourceKind> {
        self.importers.keys().copied().collect()
    }
}

fn is_tf_json_payload(content: &str) -> bool {
    let trimmed = content.trim_start();
    trimmed.starts_with('{')
        && (trimmed.contains("\"planned_values\"")
            || trimmed.contains("\"terraform_version\"")
            || trimmed.contains("\"prior_state\"")
            || (trimmed.contains("\"format_version\"") && trimmed.contains("\"root_module\"")))
}

fn single_file_source<'a>(
    files: &'a [IacSourceFile],
    label: &str,
    fallback: &'a str,
) -> Result<(&'a str, &'a IacSourceFile), IacError> {
    let [file] = files else {
        return Err(IacError::InvalidInput {
            reason: format!("{label} importer expects exactly one file"),
        });
    };
    let source_id = if file.path.trim().is_empty() {
        fallback
    } else {
        file.path.as_str()
    };
    Ok((source_id, file))
}

fn first_non_empty_source_id<'a>(files: &'a [IacSourceFile], fallback: &'a str) -> &'a str {
    files
        .iter()
        .map(|f| f.path.trim())
        .find(|p| !p.is_empty())
        .unwrap_or(fallback)
}
