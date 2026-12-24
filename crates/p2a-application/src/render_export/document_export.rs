//! Canonical YAML/JSON and multi-page Draw.io document export orchestration (`WLP-4`, `S2-3`).
//!
//! Pure core (zero OS, network, or runtime dependencies). Unified single dispatch with zero
//! unreachable match arms.

use p2a_catalog::CatalogRegistry;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
use p2a_export::{
    export_drawio_multipage, AssetProvenance, DrawioExportOptions, ExportOutput, IconAssetProvider,
    EXPORTER_VERSION,
};
#[cfg(feature = "png")]
use p2a_export::{export_pdf_multipage, PngExportOptions, SvgExportOptions};
use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, to_canonical_json,
    to_canonical_yaml, ArchitectureDocument, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::ApplicationError;

/// Document-level canonical or multi-page export format (`WLP-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalExportFormat {
    Yaml,
    Json,
    DrawioMultipage,
    PdfMultipage,
}

impl CanonicalExportFormat {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Json => "json",
            Self::DrawioMultipage => "drawio_multipage",
            Self::PdfMultipage => "pdf_multipage",
        }
    }
}

/// Request DTO for `ExportArchitectureService::export_document` (`WLP-4`).
#[derive(Debug, Clone)]
pub struct DocumentExportRequest {
    pub format: CanonicalExportFormat,
    pub theme: p2a_schema::layout::ThemePreset,
    pub strict_aws: bool,
    pub block_on_errors: bool,
    pub scale: f32,
}

impl Default for DocumentExportRequest {
    fn default() -> Self {
        Self {
            format: CanonicalExportFormat::Yaml,
            theme: p2a_schema::layout::ThemePreset::AwsOfficial,
            strict_aws: false,
            block_on_errors: false,
            scale: 1.0,
        }
    }
}

/// Result DTO for `ExportArchitectureService::export_document` (`WLP-4`).
#[derive(Debug, Clone)]
pub struct DocumentExportResult {
    pub output: ExportOutput,
    pub layouts: Vec<LayoutResult>,
    pub validation: ValidationReport,
    pub validation_gate: &'static str,
}

pub fn validate_document_export_scale(scale: f32) -> Result<(), ApplicationError> {
    if !scale.is_finite() || (scale - 1.0).abs() > f32::EPSILON {
        return Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            message: "scale factor is supported only for png exports".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn run_document_export(
    catalog: &CatalogRegistry,
    doc: &ArchitectureDocument,
    req: &DocumentExportRequest,
    assets: &dyn IconAssetProvider,
    cancel: &dyn CancellationCheck,
) -> Result<DocumentExportResult, ApplicationError> {
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(PortError::cancelled()));
    }
    if req.format == CanonicalExportFormat::DrawioMultipage
        && req.theme != p2a_schema::layout::ThemePreset::AwsOfficial
    {
        return Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            message: "drawio_multipage currently supports only the default aws-official theme"
                .to_string(),
        });
    }
    if req.format != CanonicalExportFormat::PdfMultipage {
        validate_document_export_scale(req.scale)?;
    }

    let validation = ArchitectureValidator::new(catalog).validate(
        doc,
        ValidatorOptions {
            strict_aws: req.strict_aws,
            include_best_practices: true,
        },
    );

    match req.format {
        CanonicalExportFormat::Yaml => export_canonical_text(
            catalog,
            doc,
            &validation,
            req.block_on_errors || req.strict_aws,
            ("yaml", "application/yaml", "canonical-yaml"),
            to_canonical_yaml,
        ),
        CanonicalExportFormat::Json => export_canonical_text(
            catalog,
            doc,
            &validation,
            req.block_on_errors || req.strict_aws,
            ("json", "application/json", "canonical-json"),
            to_canonical_json,
        ),
        CanonicalExportFormat::DrawioMultipage => {
            if doc.pages.is_empty() {
                return Err(ApplicationError::InvalidInput {
                    code: "EMPTY_PAGES",
                    message: "document must contain at least one page for drawio_multipage export"
                        .to_string(),
                });
            }
            if validation.has_errors() {
                return Err(ApplicationError::ValidationBlocked { report: validation });
            }
            let layouts =
                layout_document(doc, &LayoutOptions::default(), &ApproxTextMeasurer, &|| {
                    cancel.is_cancelled()
                })?;
            let output =
                export_drawio_multipage(doc, &layouts, catalog, &DrawioExportOptions::default())?;
            Ok(DocumentExportResult {
                output,
                layouts,
                validation,
                validation_gate: "block",
            })
        }
        CanonicalExportFormat::PdfMultipage => {
            #[cfg(feature = "png")]
            {
                if doc.pages.is_empty() {
                    return Err(ApplicationError::InvalidInput {
                        code: "EMPTY_PAGES",
                        message: "document must contain at least one page for pdf_multipage export"
                            .to_string(),
                    });
                }
                if validation.has_errors() {
                    return Err(ApplicationError::ValidationBlocked { report: validation });
                }
                let layouts =
                    layout_document(doc, &LayoutOptions::default(), &ApproxTextMeasurer, &|| {
                        cancel.is_cancelled()
                    })?;
                let output = export_pdf_multipage(
                    doc,
                    &layouts,
                    catalog,
                    assets,
                    &SvgExportOptions {
                        theme: req.theme,
                        ..Default::default()
                    },
                    &PngExportOptions {
                        scale: req.scale.clamp(1.0, 2.0),
                        ..Default::default()
                    },
                )?;
                Ok(DocumentExportResult {
                    output,
                    layouts,
                    validation,
                    validation_gate: "block",
                })
            }
            #[cfg(not(feature = "png"))]
            {
                let _ = assets;
                Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
            }
        }
    }
}

fn export_canonical_text(
    catalog: &CatalogRegistry,
    doc: &ArchitectureDocument,
    validation: &ValidationReport,
    enforce_block: bool,
    format_meta: (&'static str, &'static str, &'static str),
    serializer: fn(&ArchitectureDocument) -> Result<String, p2a_schema::SchemaError>,
) -> Result<DocumentExportResult, ApplicationError> {
    if enforce_block && validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked {
            report: validation.clone(),
        });
    }
    let validation_gate = if enforce_block { "block" } else { "warn" };
    let canonical = canonicalize_document(doc);
    let topology_fingerprint = fingerprint_topology(&canonical)?;
    let full_fingerprint = fingerprint_full(&canonical)?;
    let payload = serializer(&canonical)?;
    let (format, mime_type, asset_mode) = format_meta;

    let output = ExportOutput {
        format: format.to_string(),
        mime_type: mime_type.to_string(),
        bytes: payload.into_bytes(),
        fidelity: ExportFidelity::Lossless,
        provenance: AssetProvenance {
            exporter_version: EXPORTER_VERSION.to_string(),
            document_id: canonical.meta.id.clone(),
            document_revision: canonical.document_revision,
            page_id: "*".to_string(),
            topology_fingerprint,
            full_fingerprint,
            layout_version: 0,
            options_hash: String::new(),
            catalog_content_hash: Some(catalog.catalog().content_hash.clone()),
            asset_mode: asset_mode.to_string(),
            icons_embedded: 0,
            icons_fallback: 0,
        },
        warnings: Vec::new(),
    };

    Ok(DocumentExportResult {
        output,
        layouts: Vec::new(),
        validation: validation.clone(),
        validation_gate,
    })
}
