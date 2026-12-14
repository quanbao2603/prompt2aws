//! Infrastructure-as-Code (`GenerateTerraform`, `ValidateHcl`, `ImportIaC`) application service (`P0-6`, `P1-2`, `P1-3`).
//!
//! Enforces mandatory validation before Terraform generation and runs offline static HCL
//! security pre-flight (`p2a_iac::validate_hcl_files`) BEFORE invoking any optional external
//! `IacCliValidatorPort`. Pure core (zero OS, network, or runtime dependencies).

use std::collections::BTreeMap;
use std::sync::Arc;

pub use p2a_iac::IacTargetFormat;
use p2a_iac::{
    generate_iac_bundle, generate_terraform_bundle, import_cloudformation_template,
    import_terraform_hcl, import_terraform_json, validate_hcl_files, HclValidationReport, IacError,
    IacImportPreview, TerraformBundle,
};
use p2a_ports::{
    CancellationCheck, IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    PortError,
};
use p2a_schema::ArchitectureDocument;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::catalog_service::CatalogService;
use crate::ApplicationError;

/// Combined result of offline static HCL pre-flight plus sandboxed external CLI validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxHclValidationResult {
    pub offline: HclValidationReport,
    pub cli: IacCliValidationOutcome,
}

/// Application service owning all Terraform & CloudFormation projection/validation/import use cases.
pub struct IacService {
    catalog: Arc<CatalogService>,
    cli_validator: Option<Arc<dyn IacCliValidatorPort>>,
}

impl std::fmt::Debug for IacService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IacService")
            .field("has_cli_validator", &self.cli_validator.is_some())
            .finish()
    }
}

impl IacService {
    pub fn new(
        catalog: Arc<CatalogService>,
        cli_validator: Option<Arc<dyn IacCliValidatorPort>>,
    ) -> Self {
        Self {
            catalog,
            cli_validator,
        }
    }

    /// Generates a deterministic offline Terraform HCL baseline bundle after verifying
    /// 4-layer architecture validation against the live `CatalogService` snapshot.
    pub fn generate_terraform_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError> {
        self.generate_iac_bundle(doc, page_id, IacTargetFormat::Terraform, validator_options)
    }

    /// Generates a deterministic offline IaC bundle (`Terraform`, `CloudFormation`, or `CdkTypeScript`)
    /// after verifying 4-layer architecture validation against the live `CatalogService` snapshot.
    pub fn generate_iac_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        format: IacTargetFormat,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        let report = ArchitectureValidator::new(&snap).validate(doc, validator_options);
        if report.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report });
        }
        if matches!(format, IacTargetFormat::Terraform) {
            generate_terraform_bundle(doc, &snap, page_id, validator_options).map_err(map_iac_error)
        } else {
            generate_iac_bundle(doc, &snap, page_id, format, validator_options)
                .map_err(map_iac_error)
        }
    }

    /// Runs pure offline HCL parser & static security rules (`p2a_iac::validate_hcl_files`).
    pub fn validate_hcl_offline(&self, files: &BTreeMap<String, String>) -> HclValidationReport {
        validate_hcl_files(files)
    }

    /// Generates Terraform HCL from `doc` and immediately validates the generated files offline.
    pub fn generate_and_validate_offline(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        validator_options: ValidatorOptions,
    ) -> Result<(TerraformBundle, HclValidationReport), ApplicationError> {
        let bundle = self.generate_terraform_bundle(doc, page_id, validator_options)?;
        let report = self.validate_hcl_offline(&bundle.files);
        Ok((bundle, report))
    }

    /// Runs mandatory offline static HCL security pre-flight BEFORE delegating to an optional
    /// sandboxed external CLI validator port (`P1-2`). Never runs `apply` or `destroy`.
    pub fn validate_hcl_with_sandbox(
        &self,
        files: &BTreeMap<String, String>,
        cli_override: Option<&dyn IacCliValidatorPort>,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxHclValidationResult, ApplicationError> {
        self.validate_hcl_with_sandbox_with_plugin_dir(files, None, cli_override, cancel)
    }

    /// Runs mandatory offline static HCL security pre-flight BEFORE delegating to an optional
    /// sandboxed external CLI validator port (`P1-2`, `C-P1-3`), forwarding optional read-only
    /// local plugin mirror directory (`-plugin-dir`). Never runs `apply` or `destroy`.
    pub fn validate_hcl_with_sandbox_with_plugin_dir(
        &self,
        files: &BTreeMap<String, String>,
        plugin_dir: Option<&str>,
        cli_override: Option<&dyn IacCliValidatorPort>,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxHclValidationResult, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }

        // Pre-flight static security validation MUST pass before invoking any external process.
        let offline = validate_hcl_files(files);
        if !offline.valid {
            return Err(ApplicationError::InvalidInput {
                code: "IAC_OFFLINE_VALIDATION_FAILED",
                message: format!(
                    "offline HCL static validation failed with {} error(s); sandboxed CLI skipped",
                    offline.error_count()
                ),
            });
        }

        let Some(validator) = cli_override.or(self.cli_validator.as_deref()) else {
            return Err(ApplicationError::Port(PortError::not_configured(
                "sandboxed IaC CLI validator port is not configured",
            )));
        };

        let cli = validator
            .validate_hcl(
                &IacCliValidationRequest {
                    files: files.clone(),
                    plugin_dir: plugin_dir
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    ..Default::default()
                },
                cancel,
            )
            .map_err(ApplicationError::Port)?;

        Ok(SandboxHclValidationResult { offline, cli })
    }

    /// Imports raw Terraform `.tf` HCL files into a canonical preview (`requires_approval = true`).
    pub fn import_terraform_hcl(
        &self,
        source_id: &str,
        files: &BTreeMap<String, String>,
    ) -> IacImportPreview {
        import_terraform_hcl(source_id, files)
    }

    /// Imports `terraform show -json` state/plan JSON into a canonical preview.
    pub fn import_terraform_json(
        &self,
        source_id: &str,
        json_content: &str,
    ) -> Result<IacImportPreview, ApplicationError> {
        import_terraform_json(source_id, json_content).map_err(map_iac_error)
    }

    /// Imports a CloudFormation or CDK synthesized template into a canonical preview.
    pub fn import_cloudformation(
        &self,
        source_id: &str,
        template_content: &str,
    ) -> Result<IacImportPreview, ApplicationError> {
        import_cloudformation_template(source_id, template_content).map_err(map_iac_error)
    }
}

fn map_iac_error(err: IacError) -> ApplicationError {
    match err {
        IacError::ValidationBlocked { report } => ApplicationError::ValidationBlocked { report },
        other => ApplicationError::Iac(other),
    }
}
