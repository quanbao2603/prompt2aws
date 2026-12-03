//! Optional PNG rasterization via `resvg` (MPL-2.0 — E1 approved by project owner).
//!
//! Rasterizes an already-produced pure SVG document; it never re-renders geometry.
//! Output size is bounded by `max_pixels` to prevent OOM on hostile inputs.

use resvg::tiny_skia;
use resvg::usvg;

use crate::error::ExportError;

/// Options for PNG rasterization.
#[derive(Debug, Clone, PartialEq)]
pub struct PngExportOptions {
    /// Raster scale in `[1.0, 4.0]`.
    pub scale: f32,
    /// Maximum output pixel count; exceeding it returns `ExportError::LimitExceeded`.
    pub max_pixels: u64,
}

impl Default for PngExportOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            max_pixels: 32_000_000,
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

    let mut fontdb = resvg::usvg::fontdb::Database::new();
    fontdb.load_system_fonts();

    let opt = usvg::Options {
        fontdb: std::sync::Arc::new(fontdb),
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
