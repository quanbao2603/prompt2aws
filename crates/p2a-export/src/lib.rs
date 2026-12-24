//! Pure export engine for `prompt2aws` (`p2a-export`).
//!
//! Converts `ArchitectureDocument` + `LayoutResult` (plus catalog metadata and SVG
//! icon bytes) into production SVG, PNG, Draw.io `mxfile` XML, and Mermaid markdown,
//! and imports Draw.io XML back into canonical topology + layout overrides.
//!
//! Architectural invariants:
//! - This crate NEVER lays out geometry, never mutates the canonical document, and
//!   never performs filesystem, network, clock, or OS access. All geometry is read
//!   verbatim from `p2a_layout::LayoutResult`.
//! - `IconAssetProvider` is a pure bytes-in/bytes-out trait, so the crate stays
//!   pure core with zero OS/network/runtime dependencies under `--no-default-features`.
//! - The exported SVG never contains `<foreignObject>` (AGENTS.md §4 / §13.3).

pub mod drawio_export;
pub mod drawio_import;
pub mod error;
pub mod exporters;
pub mod mermaid;
pub mod mermaid_import;
#[cfg(feature = "png")]
pub mod pdf;
#[cfg(feature = "png")]
pub mod png;
#[cfg(feature = "png")]
pub(crate) mod raster;
pub mod registry;
pub mod report;
pub mod sarif;
pub mod style;
pub mod svg;

pub use drawio_export::multipage as drawio_multipage;
pub use style::{palette, theme};
pub use svg::sanitize as svg_sanitize;

/// Contract version baked into every export/import artifact for diffing and audits.
pub const EXPORTER_VERSION: &str = "p2a-export/1";

pub use drawio_export::{export_drawio, DrawioExportOptions};
pub use drawio_import::{import_drawio, DrawioImportOptions, DEFAULT_MAX_DRAWIO_CELLS};
pub use drawio_multipage::export_drawio_multipage;
pub use error::{export_error_codes, ExportError};
#[cfg(feature = "png")]
pub use exporters::PngDiagramExporter;
pub use exporters::{
    DrawioDiagramExporter, DrawioMultipageDiagramExporter, JsonDiagramExporter,
    MermaidDiagramExporter, SvgDiagramExporter, YamlDiagramExporter,
};
#[cfg(feature = "png")]
pub use exporters::{PdfDiagramExporter, PdfMultipageDiagramExporter};
pub use mermaid::{export_mermaid, MermaidExportOptions};
pub use mermaid_import::{
    import_mermaid, MermaidImportOptions, DEFAULT_MAX_MERMAID_ELEMENTS,
    IMPORT_MERMAID_UNMAPPED_NODE, MAX_MERMAID_INPUT_BYTES,
};
pub use palette::{
    annotation_kind_colors, container_colors, drawio_container_stroke, AnnotationKindColors,
};
#[cfg(feature = "png")]
pub use pdf::{export_pdf_multipage, export_pdf_output};
#[cfg(feature = "png")]
pub use png::{
    export_png, export_png_output, export_png_preview, export_png_preview_from_svg,
    export_png_preview_output, PngExportOptions, PngPreviewOptions, PngPreviewOutput,
    DEFAULT_MAX_PNG_SVG_BYTES, DEFAULT_PREVIEW_MAX_PNG_PIXELS, DEFAULT_PREVIEW_MAX_SVG_BYTES,
    MAX_PREVIEW_PNG_SCALE, MIN_PREVIEW_PNG_SCALE,
};
pub use registry::{DiagramExporter, ExportContext, ExportFormatId, ExportRegistry};
pub use report::{
    finalize_png_export_output, AssetProvenance, ExportOutput, ExportWarning, ImportOutput,
    ImportSummary, WarningSeverity, EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED,
};
pub use sarif::{
    build_batch_sarif_report, build_sarif_report, build_sarif_report_with_budget, doc_artifact_uri,
    sanitize_relative_artifact_uri, sarif_level, sarif_result_kind, SarifArtifactLocation,
    SarifBatchItem, SarifBatchReview, SarifBudgetSummary, SarifDefaultConfiguration, SarifDriver,
    SarifLevel, SarifLocation, SarifLogicalLocation, SarifPhysicalLocation, SarifReport,
    SarifResult, SarifResultKind, SarifResultProperties, SarifReviewInput, SarifRule,
    SarifRuleProperties, SarifRun, SarifSuppression, SarifSuppressionProperties, SarifText,
    SarifTool, SARIF_BATCH_READ_ERROR_RULE_ID, SARIF_SCHEMA_URI, SARIF_TOOL_NAME, SARIF_VERSION,
};
pub use svg::{export_svg, SvgExportOptions};
pub use theme::Theme;

pub use p2a_schema::layout::ThemePreset;

/// Pure, zero-I/O provider of raw SVG icon bytes keyed by catalog-relative asset path.
///
/// Implementations MUST NOT touch the network. A filesystem-backed implementation
/// lives in the CLI adapter; a browser implementation would use an in-memory map.
pub trait IconAssetProvider {
    /// Returns raw SVG bytes for a catalog-relative asset path (e.g. `icons/services/x.svg`).
    ///
    /// Returns `None` when running metadata-only or when the asset is missing; callers
    /// then render a deterministic fallback badge and emit `EXPORT_ICON_FALLBACK_USED`.
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>>;
}

/// Convenience provider for tests and metadata-only runs: always yields no asset.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoIconAssets;

impl IconAssetProvider for NoIconAssets {
    fn load_svg_bytes(&self, _relative_asset_path: &str) -> Option<Vec<u8>> {
        None
    }
}
