//! Built-in AWS IaC importers (`TerraformHcl`, `TerraformJson`, `CloudFormation`).

use crate::cfn_import::import_cloudformation_template;
use crate::tf_import::json_import::import_terraform_json;
use crate::tf_import::{import_terraform_hcl_files, IacImportPreview};
use crate::types::IacError;
use crate::types::{IacSourceFile, IacSourceKind};

/// Canonical result returned by every [`IacFormatImporter`].
pub type IacImportResult = IacImportPreview;

/// Open-Closed trait for offline Infrastructure-as-Code source importers.
pub trait IacFormatImporter: Send + Sync {
    /// Source format parsed by this implementation.
    fn source_kind(&self) -> IacSourceKind;

    /// Returns `true` when `(path, content)` matches this importer's syntax/extension.
    fn can_parse(&self, path: &str, content: &str) -> bool;

    /// Parses one or more source files into a redacted [`IacImportResult`] preview.
    fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError>;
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
