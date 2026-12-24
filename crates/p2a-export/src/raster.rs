//! Shared deterministic `resvg`/`usvg` SVG-to-pixmap rasterizer reused by `png.rs` and `pdf.rs`.
//!
//! Defaults to the embedded `Roboto-Regular.ttf` font database owned by `png.rs` with
//! `allow_system_font_fallback = false` (`ADR-022` / Gate 1).

use std::sync::Arc;

use resvg::tiny_skia;
use resvg::usvg;

use crate::error::ExportError;

pub(crate) struct RasterSpec<'a> {
    pub(crate) scale: f32,
    pub(crate) min_scale: f32,
    pub(crate) max_scale: f32,
    pub(crate) scale_error_reason: &'a str,
    pub(crate) max_pixels: u64,
    pub(crate) max_svg_bytes: usize,
    pub(crate) allow_system_font_fallback: bool,
}

impl<'a> RasterSpec<'a> {
    pub(crate) fn standard<'b>(
        scale: f32,
        scale_error_reason: &'b str,
        max_pixels: u64,
        max_svg_bytes: usize,
        allow_system_font_fallback: bool,
    ) -> RasterSpec<'b> {
        RasterSpec {
            scale,
            min_scale: 1.0,
            max_scale: 4.0,
            scale_error_reason,
            max_pixels,
            max_svg_bytes,
            allow_system_font_fallback,
        }
    }
}

pub(crate) fn rasterize_svg_to_pixmap_with_fontdb(
    svg: &str,
    spec: &RasterSpec<'_>,
    fontdb: Arc<usvg::fontdb::Database>,
) -> Result<(tiny_skia::Pixmap, u32, u32), ExportError> {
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

    Ok((pixmap, width, height))
}

pub(crate) fn rasterize_svg_to_png_with_fontdb(
    svg: &str,
    spec: &RasterSpec<'_>,
    fontdb: Arc<usvg::fontdb::Database>,
) -> Result<(Vec<u8>, u32, u32), ExportError> {
    let (pixmap, width, height) = rasterize_svg_to_pixmap_with_fontdb(svg, spec, fontdb)?;
    let png_bytes = pixmap
        .encode_png()
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("PNG encoding failed: {err}"),
        })?;
    Ok((png_bytes, width, height))
}
