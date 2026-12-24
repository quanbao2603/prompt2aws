//! Pure deterministic PDF 1.4 exporter (single-page and multi-page) rasterizing SVG via `resvg`.
//!
//! Pure core (zero OS, network, clock, or runtime dependencies; reuses `flate2` + `resvg`).
//! Uses the embedded deterministic font database (`Roboto-Regular.ttf`) only.

use std::fmt::Write as _;
use std::io::Write as _;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::layout::ThemePreset;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::ArchitectureDocument;

use crate::error::ExportError;
use crate::png::{rasterize_svg_to_pixmap_for_pdf, PngExportOptions};
use crate::report::{AssetProvenance, ExportOutput};
use crate::svg::{export_svg, SvgExportOptions};
use crate::{IconAssetProvider, EXPORTER_VERSION};

const MAX_MULTIPAGE_PDF_PIXELS: u64 = 64_000_000;
const PX_TO_PT_SCALE: f32 = 0.75;

fn background_rgb_for_preset(preset: ThemePreset) -> [u8; 3] {
    match preset {
        ThemePreset::Dark => [15, 23, 42],
        ThemePreset::AwsOfficial | ThemePreset::MinimalBw => [255, 255, 255],
    }
}

fn composite_premultiplied_rgba_to_rgb24(
    data: &[u8],
    bg: [u8; 3],
    out: &mut Vec<u8>,
) -> Result<(), ExportError> {
    if !data.len().is_multiple_of(4) {
        return Err(ExportError::PngRasterFailed {
            reason: "invalid premultiplied RGBA buffer length".to_string(),
        });
    }
    out.clear();
    out.reserve((data.len() / 4) * 3);
    let bg_r = u32::from(bg[0]);
    let bg_g = u32::from(bg[1]);
    let bg_b = u32::from(bg[2]);
    for px in data.as_chunks::<4>().0 {
        let inv_a = u32::from(255u8.saturating_sub(px[3]));
        let r = (u32::from(px[0]) + ((bg_r * inv_a + 127) / 255)).min(255) as u8;
        let g = (u32::from(px[1]) + ((bg_g * inv_a + 127) / 255)).min(255) as u8;
        let b = (u32::from(px[2]) + ((bg_b * inv_a + 127) / 255)).min(255) as u8;
        out.push(r);
        out.push(g);
        out.push(b);
    }
    Ok(())
}

fn deflate_zlib(raw: &[u8]) -> Result<Vec<u8>, ExportError> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw)
        .map_err(|err| ExportError::PngRasterFailed {
            reason: format!("PDF deflate write failed: {err}"),
        })?;
    enc.finish().map_err(|err| ExportError::PngRasterFailed {
        reason: format!("PDF deflate finish failed: {err}"),
    })
}

struct PdfPageImage {
    width: u32,
    height: u32,
    compressed_rgb: Vec<u8>,
}

fn build_pdf_from_pixmaps(
    pages: &[(&resvg::tiny_skia::Pixmap, f32)],
    bg_rgb: [u8; 3],
) -> Result<Vec<u8>, ExportError> {
    if pages.is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "PDF export requires at least one page".to_string(),
        });
    }
    let mut page_images = Vec::with_capacity(pages.len());
    let mut rgb_buf = Vec::new();
    for &(pixmap, scale) in pages {
        let mut opt_pixmap = resvg::tiny_skia::Pixmap::new(pixmap.width(), pixmap.height())
            .ok_or_else(|| ExportError::PngRasterFailed {
                reason: "failed to allocate scaled PDF pixel buffer".to_string(),
            })?;
        if (scale - 1.0).abs() > f32::EPSILON {
            opt_pixmap.draw_pixmap(
                0,
                0,
                pixmap.as_ref(),
                &resvg::tiny_skia::PixmapPaint::default(),
                resvg::tiny_skia::Transform::from_scale(scale, scale),
                None,
            );
        } else {
            opt_pixmap.data_mut().copy_from_slice(pixmap.data());
        }
        composite_premultiplied_rgba_to_rgb24(opt_pixmap.data(), bg_rgb, &mut rgb_buf)?;
        let compressed_rgb = deflate_zlib(&rgb_buf)?;
        page_images.push(PdfPageImage {
            width: opt_pixmap.width(),
            height: opt_pixmap.height(),
            compressed_rgb,
        });
    }

    let total_objects = 2 + page_images.len() * 3;
    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = vec![0usize; total_objects + 1];
    let begin_obj = |buf: &mut Vec<u8>, id: usize, body: &[u8]| {
        let offset = buf.len();
        let header = format!("{id} 0 obj\n");
        buf.extend_from_slice(header.as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
        offset
    };

    offsets[1] = begin_obj(&mut out, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..page_images.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect();
    offsets[2] = begin_obj(
        &mut out,
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_images.len()
        )
        .as_bytes(),
    );

    for (idx, img) in page_images.iter().enumerate() {
        let page_id = 3 + idx * 3;
        let img_id = page_id + 1;
        let content_id = page_id + 2;
        let pt_w = ((img.width as f32) * PX_TO_PT_SCALE).round().max(1.0);
        let pt_h = ((img.height as f32) * PX_TO_PT_SCALE).round().max(1.0);
        let page_body = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pt_w:.2} {pt_h:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>"
        );
        offsets[page_id] = begin_obj(&mut out, page_id, page_body.as_bytes());

        let img_offset = out.len();
        offsets[img_id] = img_offset;
        let img_header = format!(
            "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
            img.width,
            img.height,
            img.compressed_rgb.len()
        );
        out.extend_from_slice(img_header.as_bytes());
        out.extend_from_slice(&img.compressed_rgb);
        out.extend_from_slice(b"\nendstream\nendobj\n");

        let content_stream = format!("q {pt_w:.2} 0 0 {pt_h:.2} 0 0 cm /Im0 Do Q");
        let content_body = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content_stream}\nendstream\nendobj\n",
            content_stream.len()
        );
        offsets[content_id] = out.len();
        out.extend_from_slice(content_body.as_bytes());
    }

    let xref_offset = out.len();
    let mut xref = String::new();
    let _ = writeln!(xref, "xref");
    let _ = writeln!(xref, "0 {}", total_objects + 1);
    let _ = writeln!(xref, "0000000000 65535 f ");
    for &off in &offsets[1..=total_objects] {
        let _ = writeln!(xref, "{off:010} 00000 n ");
    }
    let _ = writeln!(xref, "trailer");
    let _ = writeln!(xref, "<< /Size {} /Root 1 0 R >>", total_objects + 1);
    let _ = writeln!(xref, "startxref");
    let _ = writeln!(xref, "{xref_offset}");
    let _ = writeln!(xref, "%%EOF");
    out.extend_from_slice(xref.as_bytes());
    Ok(out)
}

/// Exports one page as a deterministic PDF 1.4 [`ExportOutput`].
pub fn export_pdf_output(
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
    let (pixmap, _, _) = rasterize_svg_to_pixmap_for_pdf(svg_text, png_options)?;
    let bg = background_rgb_for_preset(svg_options.theme);
    let pdf_bytes = build_pdf_from_pixmaps(&[(&pixmap, 1.0)], bg)?;
    Ok(ExportOutput {
        format: "pdf".to_string(),
        mime_type: "application/pdf".to_string(),
        bytes: pdf_bytes,
        fidelity: ExportFidelity::Lossy,
        provenance: svg_output.provenance,
        warnings: svg_output.warnings,
    })
}

/// Exports all pages of `doc` into a single deterministic multi-page PDF 1.4 [`ExportOutput`].
pub fn export_pdf_multipage(
    doc: &ArchitectureDocument,
    layouts: &[LayoutResult],
    registry: &CatalogRegistry,
    assets: &dyn IconAssetProvider,
    svg_options: &SvgExportOptions,
    png_options: &PngExportOptions,
) -> Result<ExportOutput, ExportError> {
    if doc.pages.is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "document has no pages to export to PDF".to_string(),
        });
    }
    let mut pixmaps: Vec<resvg::tiny_skia::Pixmap> = Vec::with_capacity(doc.pages.len());
    let mut warnings = Vec::new();
    let mut total_pixels: u64 = 0;
    for page in &doc.pages {
        let layout = layouts
            .iter()
            .find(|l| l.page_id == page.id)
            .ok_or_else(|| ExportError::LayoutMismatch {
                reason: format!(
                    "missing LayoutResult for page '{}' in multi-page PDF export",
                    page.id
                ),
            })?;
        let svg_output = export_svg(doc, layout, registry, assets, svg_options)?;
        warnings.extend(svg_output.warnings.clone());
        let svg_text = svg_output
            .as_str()
            .map_err(|err| ExportError::PngRasterFailed {
                reason: format!("exported SVG is not valid UTF-8: {err}"),
            })?;
        let (pixmap, w, h) = rasterize_svg_to_pixmap_for_pdf(svg_text, png_options)?;
        let page_pixels = u64::from(w).saturating_mul(u64::from(h));
        total_pixels = total_pixels.saturating_add(page_pixels);
        if total_pixels > MAX_MULTIPAGE_PDF_PIXELS {
            return Err(ExportError::LimitExceeded {
                limit: "max_multipage_pdf_pixels",
                actual: usize::try_from(total_pixels).unwrap_or(usize::MAX),
                max: usize::try_from(MAX_MULTIPAGE_PDF_PIXELS).unwrap_or(usize::MAX),
            });
        }
        pixmaps.push(pixmap);
    }

    let refs: Vec<(&resvg::tiny_skia::Pixmap, f32)> = pixmaps.iter().map(|p| (p, 1.0)).collect();
    let bg = background_rgb_for_preset(svg_options.theme);
    let pdf_bytes = build_pdf_from_pixmaps(&refs, bg)?;

    let first_page_id = doc
        .pages
        .first()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| "*".to_string());
    let provenance = AssetProvenance {
        exporter_version: EXPORTER_VERSION.to_string(),
        document_id: doc.meta.id.clone(),
        document_revision: doc.document_revision,
        page_id: if doc.pages.len() == 1 {
            first_page_id
        } else {
            "*".to_string()
        },
        topology_fingerprint: p2a_schema::fingerprint_topology(doc).map_err(|err| {
            ExportError::InvalidInput {
                reason: format!("failed to fingerprint document for PDF export: {err}"),
            }
        })?,
        full_fingerprint: p2a_schema::fingerprint_full(doc).map_err(|err| {
            ExportError::InvalidInput {
                reason: format!("failed to compute full fingerprint for PDF export: {err}"),
            }
        })?,
        layout_version: 0,
        options_hash: "pdf".to_string(),
        catalog_content_hash: Some(registry.catalog().content_hash.clone()),
        asset_mode: registry.asset_mode().as_str().to_string(),
        icons_embedded: 0,
        icons_fallback: 0,
    };

    Ok(ExportOutput {
        format: "pdf_multipage".to_string(),
        mime_type: "application/pdf".to_string(),
        bytes: pdf_bytes,
        fidelity: ExportFidelity::Lossy,
        provenance,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use p2a_catalog::CatalogRegistry;
    use p2a_layout::{
        IntRect, LayoutQualityMetrics, LayoutResult, LayoutStats, LAYOUT_ENGINE_VERSION,
    };
    use p2a_schema::profiles::DocumentProfiles;
    use p2a_schema::{
        ArchitectureDocument, ArchitecturePage, DocumentMeta, FlowDirection, Topology,
        CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
    };

    use super::{export_pdf_multipage, export_pdf_output};
    use crate::{NoIconAssets, PngExportOptions, SvgExportOptions};

    fn make_doc(two_pages: bool) -> ArchitectureDocument {
        let make_page = |id: &str, name: &str| ArchitecturePage {
            id: id.to_string(),
            name: name.to_string(),
            direction: FlowDirection::Lr,
            profiles: Vec::new(),
            topology: Topology::default(),
            layout_overrides: Default::default(),
            projections: Default::default(),
        };
        let mut pages = vec![make_page("page_1", "Main")];
        if two_pages {
            pages.push(make_page("page_2", "Secondary"));
        }
        ArchitectureDocument {
            schema_version: CURRENT_SCHEMA_VERSION,
            spec_revision: CURRENT_SPEC_REVISION.to_string(),
            document_revision: 1,
            meta: DocumentMeta {
                id: "pdf_doc".to_string(),
                title: "PDF Doc".to_string(),
                description: None,
                default_region: None,
                aws_account_alias: None,
                catalog_ref: None,
                tags: Vec::new(),
            },
            pages,
            profiles: DocumentProfiles::default(),
            extensions: BTreeMap::new(),
        }
    }

    fn make_layout(doc: &ArchitectureDocument, page_id: &str) -> LayoutResult {
        LayoutResult {
            page_id: page_id.to_string(),
            layout_version: LAYOUT_ENGINE_VERSION,
            options_hash: "test".to_string(),
            topology_fingerprint: p2a_schema::fingerprint_topology(doc).unwrap_or_default(),
            full_fingerprint: p2a_schema::fingerprint_full(doc).unwrap_or_default(),
            bounds: IntRect {
                x: 0,
                y: 0,
                w: 120,
                h: 80,
            },
            containers: BTreeMap::new(),
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            annotations: BTreeMap::new(),
            hidden_ids: BTreeSet::new(),
            diagnostics: Vec::new(),
            stats: LayoutStats::default(),
            quality: LayoutQualityMetrics::default(),
        }
    }

    #[test]
    fn pdf_single_and_multipage_export_are_deterministic_and_valid_pdf14(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let reg = CatalogRegistry::from_embedded()?;
        let doc = make_doc(false);
        let layout = make_layout(&doc, "page_1");
        let svg_opts = SvgExportOptions::default();
        let png_opts = PngExportOptions::default();

        let single = export_pdf_output(&doc, &layout, &reg, &NoIconAssets, &svg_opts, &png_opts)?;
        assert_eq!(single.format, "pdf");
        assert_eq!(single.mime_type, "application/pdf");
        assert!(single.bytes.starts_with(b"%PDF-1.4"));
        assert!(single.bytes.windows(b"%%EOF".len()).any(|w| w == b"%%EOF"));
        assert!(single
            .bytes
            .windows(b"/FlateDecode".len())
            .any(|w| w == b"/FlateDecode"));
        assert!(single
            .bytes
            .windows(b"/Count 1".len())
            .any(|w| w == b"/Count 1"));

        // Deterministic repeated run
        let single2 = export_pdf_output(&doc, &layout, &reg, &NoIconAssets, &svg_opts, &png_opts)?;
        assert_eq!(single.bytes, single2.bytes);

        // Multi-page PDF
        let doc2 = make_doc(true);
        let l1 = make_layout(&doc2, "page_1");
        let l2 = make_layout(&doc2, "page_2");
        let multi =
            export_pdf_multipage(&doc2, &[l1, l2], &reg, &NoIconAssets, &svg_opts, &png_opts)?;
        assert_eq!(multi.format, "pdf_multipage");
        assert!(multi.bytes.starts_with(b"%PDF-1.4"));
        assert!(multi
            .bytes
            .windows(b"/Count 2".len())
            .any(|w| w == b"/Count 2"));
        Ok(())
    }
}
