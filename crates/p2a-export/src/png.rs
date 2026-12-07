//! Optional PNG rasterization via `resvg` (MPL-2.0 — E1 approved by project owner).
//!
//! Rasterizes an already-produced pure SVG document; it never re-renders geometry.
//! Input SVG bytes and output pixel counts are bounded to prevent OOM/DoS on hostile inputs,
//! and the system font database is cached process-wide via `OnceLock`.

use std::sync::{Arc, OnceLock};

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::ArchitectureDocument;
use resvg::tiny_skia;
use resvg::usvg;

use crate::error::ExportError;
use crate::report::{finalize_png_export_output, ExportOutput};
use crate::svg::{export_svg, SvgExportOptions};
use crate::IconAssetProvider;

/// Default maximum SVG input size in bytes before parsing into `usvg`.
pub const DEFAULT_MAX_PNG_SVG_BYTES: usize = 16 * 1024 * 1024;

static SYSTEM_FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();

fn cached_system_fontdb() -> Arc<usvg::fontdb::Database> {
    Arc::clone(SYSTEM_FONTDB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }))
}

/// Options for PNG rasterization.
#[derive(Debug, Clone, PartialEq)]
pub struct PngExportOptions {
    /// Raster scale in `[1.0, 4.0]`.
    pub scale: f32,
    /// Maximum output pixel count; exceeding it returns `ExportError::LimitExceeded`.
    pub max_pixels: u64,
    /// Maximum SVG input size in bytes before parsing into `usvg`; exceeding it returns `ExportError::LimitExceeded`.
    pub max_svg_bytes: usize,
}

impl Default for PngExportOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            max_pixels: 32_000_000,
            max_svg_bytes: DEFAULT_MAX_PNG_SVG_BYTES,
        }
    }
}

/// Rasterizes a pure SVG string into PNG bytes.
pub fn export_png(svg: &str, options: &PngExportOptions) -> Result<Vec<u8>, ExportError> {
    if !options.scale.is_finite() || !(1.0..=4.0).contains(&options.scale) {
        return Err(ExportError::InvalidInput {
            reason: "png scale must be a finite value within 1.0..=4.0".to_string(),
        });
    }
    if svg.len() > options.max_svg_bytes {
        return Err(ExportError::LimitExceeded {
            limit: "max_svg_bytes",
            actual: svg.len(),
            max: options.max_svg_bytes,
        });
    }

    let opt = usvg::Options {
        fontdb: cached_system_fontdb(),
        ..usvg::Options::default()
    };

    let tree = usvg::Tree::from_str(svg, &opt).map_err(|err| ExportError::PngRasterFailed {
        reason: format!("SVG parse failed: {err}"),
    })?;

    let size = tree.size();
    let width = (size.width() * options.scale).round().max(1.0);
    let height = (size.height() * options.scale).round().max(1.0);
    let pixels = u64::from(width as u32) * u64::from(height as u32);
    if pixels > options.max_pixels {
        return Err(ExportError::LimitExceeded {
            limit: "max_output_pixels",
            actual: usize::try_from(pixels).unwrap_or(usize::MAX),
            max: usize::try_from(options.max_pixels).unwrap_or(usize::MAX),
        });
    }

    let mut pixmap = tiny_skia::Pixmap::new(width as u32, height as u32).ok_or_else(|| {
        ExportError::PngRasterFailed {
            reason: "failed to allocate pixel buffer".to_string(),
        }
    })?;

    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(options.scale, options.scale),
        &mut pixmap.as_mut(),
    );

    pixmap
        .encode_png()
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("PNG encoding failed: {err}"),
        })
}

/// Exports one page as a complete PNG [`ExportOutput`], rasterizing pure SVG and
/// emitting [`crate::report::EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED`] (with
/// `ExportFidelity::Lossy`) whenever any edge carries a non-empty `description`.
pub fn export_png_output(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    registry: &CatalogRegistry,
    assets: &dyn IconAssetProvider,
    svg_options: &SvgExportOptions,
    png_options: &PngExportOptions,
) -> Result<ExportOutput, ExportError> {
    let svg_output = export_svg(doc, layout, registry, assets, svg_options)?;
    let svg_text = svg_output
        .as_str()
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("exported SVG is not valid UTF-8: {err}"),
        })?;
    let png_bytes = export_png(svg_text, png_options)?;
    Ok(finalize_png_export_output(
        svg_output,
        png_bytes,
        doc,
        &layout.page_id,
    ))
}
