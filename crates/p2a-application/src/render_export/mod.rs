//! Pure validation, layout, export, bundle preparation, and Draw.io import services (`S2-3`, `S2-7`).
//!
//! Zero OS, filesystem, network, ZIP, or Tokio dependencies (Gate 1 pure core).
//! Layout caching is strictly instance-scoped via [`LruLayoutCache`] injected from `AppContainer`
//! — zero global static mutable state.

pub mod document_export;
pub mod export_service;
pub(crate) mod iac_service;
pub mod import_service;
pub mod layout_cache;
pub mod layout_service;
pub mod multipage_bundle;
pub mod options_parser;
pub mod preview;
pub(crate) mod simulation_service;

pub use document_export::{
    validate_document_export_scale, CanonicalExportFormat, DocumentExportRequest,
    DocumentExportResult,
};
pub use export_service::{
    ExportArchitectureRequest, ExportArchitectureResult, ExportArchitectureService, ExportFormat,
};
pub use import_service::{ImportArchitectureResult, ImportArchitectureService};
pub use layout_cache::LruLayoutCache;
pub use layout_service::{LayoutService, RenderArchitectureRequest, RenderArchitectureResult};
pub use multipage_bundle::{
    read_png_pixels, sanitize_bundle_slug, validate_png_raster_budget,
    MultipageBundleExportService, MultipageBundleRequest, PreparedBundleManifestPage,
    PreparedMultipageBundle, DETERMINISTIC_ZIP_DOS_DATE_TIME, MAX_BUNDLE_PAGES,
    MAX_BUNDLE_PNG_PIXELS, MAX_BUNDLE_UNCOMPRESSED_BYTES,
};
pub use options_parser::ExportOptionsParser;
pub use preview::{PngPreviewRequest, PngPreviewResult};
