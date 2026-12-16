//! Bounded visual PNG preview export orchestration (`Wave CM-2` / `M2-1`, `S2-3`).
//!
//! Pure core (zero OS, network, or runtime dependencies).

use p2a_catalog::CatalogRegistry;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
#[cfg(feature = "png")]
use p2a_export::SvgExportOptions;
use p2a_export::{ExportOutput, IconAssetProvider};
use p2a_layout::{ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::ValidatorOptions;

use super::layout_cache::LruLayoutCache;
use super::layout_service::{validate_and_layout_page, ValidateAndLayoutPageRequest};
use crate::ApplicationError;

/// Request DTO for bounded visual preview PNG export (`scale` in `[0.5, 2.0]`).
#[derive(Debug, Clone)]
pub struct PngPreviewRequest {
    pub page_id: Option<String>,
    pub validator_options: ValidatorOptions,
    pub layout_options: LayoutOptions,
    pub theme: p2a_schema::layout::ThemePreset,
    pub edge_routing: p2a_schema::layout::EdgeRoutingStyle,
    /// Preview raster scale in `[0.5, 2.0]`.
    pub scale: f32,
    /// Optional pixel ceiling (defaults to `4_000_000`).
    pub max_pixels: Option<u64>,
}

impl Default for PngPreviewRequest {
    fn default() -> Self {
        Self {
            page_id: None,
            validator_options: ValidatorOptions::default(),
            layout_options: LayoutOptions::default(),
            theme: p2a_schema::layout::ThemePreset::AwsOfficial,
            edge_routing: p2a_schema::layout::EdgeRoutingStyle::Orthogonal,
            scale: 1.0,
            max_pixels: None,
        }
    }
}

/// Successful bounded visual preview PNG export result.
#[derive(Debug, Clone)]
pub struct PngPreviewResult {
    pub output: ExportOutput,
    pub layout: LayoutResult,
    pub validation: ValidationReport,
    pub width_px: u32,
    pub height_px: u32,
    pub scale_used: f32,
}

/// Exports one page as a bounded visual preview PNG (`scale` in `[0.5, 2.0]`) without
/// weakening the `[1.0, 4.0]` contract on `export*`.
pub(crate) fn run_png_preview_export(
    catalog: &CatalogRegistry,
    cache: Option<&LruLayoutCache>,
    doc: &ArchitectureDocument,
    request: &PngPreviewRequest,
    assets: &dyn IconAssetProvider,
    cancel: &dyn CancellationCheck,
) -> Result<PngPreviewResult, ApplicationError> {
    if !request.scale.is_finite() || !(0.5..=2.0).contains(&request.scale) {
        return Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_OPTION",
            message: "preview png scale factor must be finite and within 0.5..=2.0".to_string(),
        });
    }
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(PortError::cancelled()));
    }
    let (validation, layout) = validate_and_layout_page(ValidateAndLayoutPageRequest {
        catalog,
        cache,
        doc,
        page_id: request.page_id.as_deref(),
        validator_options: request.validator_options,
        layout_options: &request.layout_options,
        measurer: &ApproxTextMeasurer,
        should_cancel: &|| cancel.is_cancelled(),
    })?;
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(PortError::cancelled()));
    }
    #[cfg(feature = "png")]
    {
        let opts = p2a_export::PngPreviewOptions {
            scale: request.scale,
            max_pixels: request
                .max_pixels
                .unwrap_or(p2a_export::DEFAULT_PREVIEW_MAX_PNG_PIXELS),
            ..Default::default()
        };
        let svg_opts = SvgExportOptions {
            theme: request.theme,
            edge_routing: request.edge_routing,
            include_trace_attributes: false,
        };
        let out =
            p2a_export::export_png_preview_output(doc, &layout, catalog, assets, &svg_opts, &opts)?;
        Ok(PngPreviewResult {
            output: out.export,
            layout,
            validation,
            width_px: out.width_px,
            height_px: out.height_px,
            scale_used: request.scale,
        })
    }
    #[cfg(not(feature = "png"))]
    {
        let _ = (assets, validation, layout);
        Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
    }
}
