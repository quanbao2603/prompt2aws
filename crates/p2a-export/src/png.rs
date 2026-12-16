//! Optional PNG rasterization via `resvg` (MPL-2.0 — E1 approved by project owner).
//!
//! Rasterizes an already-produced pure SVG document; it never re-renders geometry.
//! Input SVG bytes and output pixel counts are bounded to prevent OOM/DoS on hostile inputs,
//! and uses the embedded deterministic font database (`Roboto-Regular.ttf`) by default,
//! cached process-wide via `OnceLock` (`allow_system_font_fallback = false`, `ADR-022`).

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
/// Default maximum SVG input size in bytes for bounded preview PNG rasterization.
pub const DEFAULT_PREVIEW_MAX_SVG_BYTES: usize = 8 * 1024 * 1024;
/// Default pixel ceiling for bounded visual preview PNG rasterization (`4M` pixels).
pub const DEFAULT_PREVIEW_MAX_PNG_PIXELS: u64 = 4_000_000;
/// Minimum allowed preview PNG raster scale (`0.5`).
pub const MIN_PREVIEW_PNG_SCALE: f32 = 0.5;
/// Maximum allowed preview PNG raster scale (`2.0`).
pub const MAX_PREVIEW_PNG_SCALE: f32 = 2.0;

static EMBEDDED_FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
static SYSTEM_FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
const EMBEDDED_FALLBACK_FONT: &[u8] = include_bytes!("../assets/fonts/Roboto-Regular.ttf");

fn build_fontdb_with_fallback(load_system: bool) -> Arc<usvg::fontdb::Database> {
    let mut db = usvg::fontdb::Database::new();
    if load_system {
        db.load_system_fonts();
    }
    let has_system_sans = load_system
        && db
            .query(&usvg::fontdb::Query {
                families: &[usvg::fontdb::Family::SansSerif],
                ..Default::default()
            })
            .is_some();
    db.load_font_data(EMBEDDED_FALLBACK_FONT.to_vec());
    if !has_system_sans {
        db.set_sans_serif_family("Roboto");
    }
    if !load_system {
        db.set_serif_family("Roboto");
        db.set_monospace_family("Roboto");
    }
    Arc::new(db)
}

fn cached_fontdb(allow_system_font_fallback: bool) -> Arc<usvg::fontdb::Database> {
    if allow_system_font_fallback {
        Arc::clone(SYSTEM_FONTDB.get_or_init(|| build_fontdb_with_fallback(true)))
    } else {
        Arc::clone(EMBEDDED_FONTDB.get_or_init(|| build_fontdb_with_fallback(false)))
    }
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
    /// Opt-in host OS system font fallback (defaults to `false` for deterministic
    /// cross-OS rendering using only the embedded font database; `ADR-022`).
    pub allow_system_font_fallback: bool,
}

impl Default for PngExportOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            max_pixels: 32_000_000,
            max_svg_bytes: DEFAULT_MAX_PNG_SVG_BYTES,
            allow_system_font_fallback: false,
        }
    }
}

/// Options for bounded visual preview PNG rasterization (`scale` in `[0.5, 2.0]`).
#[derive(Debug, Clone, PartialEq)]
pub struct PngPreviewOptions {
    /// Preview raster scale in `[0.5, 2.0]`.
    pub scale: f32,
    /// Maximum output pixel count; exceeding it returns `ExportError::LimitExceeded`.
    pub max_pixels: u64,
    /// Maximum SVG input size in bytes before parsing into `usvg`.
    pub max_svg_bytes: usize,
    /// Opt-in host OS system font fallback (defaults to `false` for deterministic
    /// cross-OS rendering using only the embedded font database; `ADR-022`).
    pub allow_system_font_fallback: bool,
}

impl Default for PngPreviewOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            max_pixels: DEFAULT_PREVIEW_MAX_PNG_PIXELS,
            max_svg_bytes: DEFAULT_PREVIEW_MAX_SVG_BYTES,
            allow_system_font_fallback: false,
        }
    }
}

/// Bounded preview PNG rasterization output paired with rendered pixel dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngPreviewOutput {
    pub export: ExportOutput,
    pub width_px: u32,
    pub height_px: u32,
}

struct RasterSpec<'a> {
    scale: f32,
    min_scale: f32,
    max_scale: f32,
    scale_error_reason: &'a str,
    max_pixels: u64,
    max_svg_bytes: usize,
    allow_system_font_fallback: bool,
}

fn rasterize_svg_to_png_bounded(
    svg: &str,
    spec: RasterSpec<'_>,
) -> Result<(Vec<u8>, u32, u32), ExportError> {
    let fontdb = cached_fontdb(spec.allow_system_font_fallback);
    rasterize_svg_to_png_with_fontdb(svg, &spec, fontdb)
}

fn rasterize_svg_to_png_with_fontdb(
    svg: &str,
    spec: &RasterSpec<'_>,
    fontdb: Arc<usvg::fontdb::Database>,
) -> Result<(Vec<u8>, u32, u32), ExportError> {
    if !spec.scale.is_finite() || !(spec.min_scale..=spec.max_scale).contains(&spec.scale) {
        return Err(ExportError::InvalidInput {
            reason: spec.scale_error_reason.to_string(),
        });
    }
    if svg.len() > spec.max_svg_bytes {
        return Err(ExportError::LimitExceeded {
            limit: "max_svg_bytes",
            actual: svg.len(),
            max: spec.max_svg_bytes,
        });
    }

    let mut opt = usvg::Options {
        fontdb,
        ..usvg::Options::default()
    };
    if !spec.allow_system_font_fallback {
        opt.font_family = "Roboto".to_string();
    }

    let tree = usvg::Tree::from_str(svg, &opt).map_err(|err| ExportError::PngRasterFailed {
        reason: format!("SVG parse failed: {err}"),
    })?;

    let size = tree.size();
    let width_f = (size.width() * spec.scale).round().max(1.0);
    let height_f = (size.height() * spec.scale).round().max(1.0);
    let pixels_f = f64::from(width_f) * f64::from(height_f);
    if !pixels_f.is_finite()
        || width_f > u32::MAX as f32
        || height_f > u32::MAX as f32
        || pixels_f > spec.max_pixels as f64
    {
        return Err(ExportError::LimitExceeded {
            limit: "max_output_pixels",
            actual: if pixels_f.is_finite() && pixels_f <= usize::MAX as f64 {
                pixels_f as usize
            } else {
                usize::MAX
            },
            max: usize::try_from(spec.max_pixels).unwrap_or(usize::MAX),
        });
    }

    let width = width_f as u32;
    let height = height_f as u32;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > spec.max_pixels {
        return Err(ExportError::LimitExceeded {
            limit: "max_output_pixels",
            actual: usize::try_from(pixels).unwrap_or(usize::MAX),
            max: usize::try_from(spec.max_pixels).unwrap_or(usize::MAX),
        });
    }

    let mut pixmap =
        tiny_skia::Pixmap::new(width, height).ok_or_else(|| ExportError::PngRasterFailed {
            reason: "failed to allocate pixel buffer".to_string(),
        })?;

    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(spec.scale, spec.scale),
        &mut pixmap.as_mut(),
    );

    let png_bytes = pixmap
        .encode_png()
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("PNG encoding failed: {err}"),
        })?;
    Ok((png_bytes, width, height))
}

/// Rasterizes a pure SVG string into PNG bytes (`scale` strictly in `[1.0, 4.0]`).
pub fn export_png(svg: &str, options: &PngExportOptions) -> Result<Vec<u8>, ExportError> {
    let (bytes, _, _) = rasterize_svg_to_png_bounded(
        svg,
        RasterSpec {
            scale: options.scale,
            min_scale: 1.0,
            max_scale: 4.0,
            scale_error_reason: "png scale must be a finite value within 1.0..=4.0",
            max_pixels: options.max_pixels,
            max_svg_bytes: options.max_svg_bytes,
            allow_system_font_fallback: options.allow_system_font_fallback,
        },
    )?;
    Ok(bytes)
}

/// Rasterizes a pure SVG string into bounded visual preview PNG bytes and dimensions
/// (`scale` strictly in `[0.5, 2.0]`).
pub fn export_png_preview(
    svg: &str,
    options: &PngPreviewOptions,
) -> Result<(Vec<u8>, u32, u32), ExportError> {
    rasterize_svg_to_png_bounded(
        svg,
        RasterSpec {
            scale: options.scale,
            min_scale: MIN_PREVIEW_PNG_SCALE,
            max_scale: MAX_PREVIEW_PNG_SCALE,
            scale_error_reason: "preview png scale must be a finite value within 0.5..=2.0",
            max_pixels: options.max_pixels,
            max_svg_bytes: options.max_svg_bytes,
            allow_system_font_fallback: options.allow_system_font_fallback,
        },
    )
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

/// Rasterizes an already-rendered pure SVG [`ExportOutput`] into a bounded [`PngPreviewOutput`]
/// (`scale` in `[0.5, 2.0]`, default `max_pixels = 4_000_000`).
pub fn export_png_preview_from_svg(
    svg_output: ExportOutput,
    doc: &ArchitectureDocument,
    page_id: &str,
    preview_options: &PngPreviewOptions,
) -> Result<PngPreviewOutput, ExportError> {
    let svg_text = svg_output
        .as_str()
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("exported SVG is not valid UTF-8: {err}"),
        })?;
    let (png_bytes, width_px, height_px) = export_png_preview(svg_text, preview_options)?;
    let export = finalize_png_export_output(svg_output, png_bytes, doc, page_id);
    Ok(PngPreviewOutput {
        export,
        width_px,
        height_px,
    })
}

/// Exports one page as a bounded visual preview [`PngPreviewOutput`] (`scale` in `[0.5, 2.0]`).
pub fn export_png_preview_output(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    registry: &CatalogRegistry,
    assets: &dyn IconAssetProvider,
    svg_options: &SvgExportOptions,
    preview_options: &PngPreviewOptions,
) -> Result<PngPreviewOutput, ExportError> {
    let svg_output = export_svg(doc, layout, registry, assets, svg_options)?;
    export_png_preview_from_svg(svg_output, doc, &layout.page_id, preview_options)
}

#[cfg(test)]
mod tests {
    use super::{
        export_png, export_png_preview, PngExportOptions, PngPreviewOptions,
        DEFAULT_PREVIEW_MAX_PNG_PIXELS,
    };
    use crate::ExportError;

    const MINI_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#fff"/></svg>"##;

    #[test]
    fn standard_export_png_keeps_strict_one_to_four_scale_contract() {
        for bad in [0.5_f32, 0.99, 4.01, f32::NAN] {
            let err = export_png(
                MINI_SVG,
                &PngExportOptions {
                    scale: bad,
                    ..Default::default()
                },
            );
            assert!(
                matches!(err, Err(ExportError::InvalidInput { .. })),
                "export_png must keep rejecting scale {bad}"
            );
        }
        let ok = export_png(MINI_SVG, &PngExportOptions::default());
        assert!(ok
            .as_ref()
            .is_ok_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")));
    }

    #[test]
    fn preview_png_allows_half_to_two_scale_and_enforces_pixel_cap() {
        assert_eq!(DEFAULT_PREVIEW_MAX_PNG_PIXELS, 4_000_000);
        for ok_scale in [0.5_f32, 0.75, 1.0, 2.0] {
            let res = export_png_preview(
                MINI_SVG,
                &PngPreviewOptions {
                    scale: ok_scale,
                    ..Default::default()
                },
            );
            assert!(
                res.as_ref()
                    .is_ok_and(|(b, w, h)| b.starts_with(b"\x89PNG\r\n\x1a\n") && *w > 0 && *h > 0),
                "preview scale {ok_scale} should succeed"
            );
        }
        for bad in [0.49_f32, 2.01, f32::INFINITY] {
            let err = export_png_preview(
                MINI_SVG,
                &PngPreviewOptions {
                    scale: bad,
                    ..Default::default()
                },
            );
            assert!(matches!(err, Err(ExportError::InvalidInput { .. })));
        }
        let capped = export_png_preview(
            MINI_SVG,
            &PngPreviewOptions {
                scale: 1.0,
                max_pixels: 100,
                ..Default::default()
            },
        );
        assert!(matches!(
            capped,
            Err(ExportError::LimitExceeded {
                limit: "max_output_pixels",
                ..
            })
        ));
    }

    #[test]
    fn embedded_fallback_font_renders_text_pixels_without_system_fonts() {
        let svg_with_text = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="60"><rect width="160" height="60" fill="#ffffff"/><text x="20" y="38" font-family="sans-serif" font-size="24" fill="#111111">AWS</text></svg>"##;
        let fontdb = super::build_fontdb_with_fallback(false);
        assert_eq!(fontdb.faces().count(), 1);
        let spec = super::RasterSpec {
            scale: 1.0,
            min_scale: 1.0,
            max_scale: 4.0,
            scale_error_reason: "scale",
            max_pixels: 1_000_000,
            max_svg_bytes: 1_000_000,
            allow_system_font_fallback: false,
        };
        let (png_bytes, w, h) =
            super::rasterize_svg_to_png_with_fontdb(svg_with_text, &spec, fontdb)
                .ok()
                .unwrap_or_else(|| unreachable!());
        assert_eq!((w, h), (160, 60));
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Default export_png() MUST match embedded-only fontdb output byte-for-byte.
        let default_bytes = export_png(svg_with_text, &PngExportOptions::default())
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(default_bytes, png_bytes);

        // Compare against blank white SVG of same size — rendered text MUST produce distinct bytes!
        let blank_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="60"><rect width="160" height="60" fill="#ffffff"/></svg>"##;
        let (blank_bytes, _, _) = super::rasterize_svg_to_png_with_fontdb(
            blank_svg,
            &spec,
            super::build_fontdb_with_fallback(false),
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
        assert_ne!(
            png_bytes, blank_bytes,
            "embedded fallback font must rasterize visible text glyphs without system fonts"
        );
    }
}
