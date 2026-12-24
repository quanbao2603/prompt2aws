//! Multi-page SVG/PNG bundle preparation with pre-raster PNG pixel budget, uncompressed size cap,
//! deterministic filenames, and manifest generation (`S2-7` #1).
//!
//! Pure core (zero `zip` crate or OS filesystem deps per Gate 1). Callers at the outer layer write
//! [`PreparedMultipageBundle::ordered_entries`] using [`DETERMINISTIC_ZIP_DOS_DATE_TIME`].

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_catalog::CatalogRegistry;
use p2a_export::IconAssetProvider;
use p2a_layout::LayoutOptions;
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use p2a_validator::ValidatorOptions;
use serde::Serialize;

use super::export_service::{ExportArchitectureRequest, ExportArchitectureService, ExportFormat};
use super::layout_cache::LruLayoutCache;
use super::layout_service::LayoutService;
use super::RenderArchitectureRequest;
use crate::ApplicationError;

/// Maximum pages permitted inside a multi-page bundle export (`32`).
pub const MAX_BUNDLE_PAGES: usize = 32;
/// Maximum total uncompressed byte budget across pages + `manifest.json` (`48 MiB`).
pub const MAX_BUNDLE_UNCOMPRESSED_BYTES: usize = 48 * 1024 * 1024;
/// Maximum aggregate decoded pixel count across all PNG pages in one bundle (`64M` pixels).
pub const MAX_BUNDLE_PNG_PIXELS: u64 = 64_000_000;
/// Deterministic DOS timestamp (`1980-01-01 00:00:00 UTC`) for reproducible bundle archives.
pub const DETERMINISTIC_ZIP_DOS_DATE_TIME: (u16, u8, u8, u8, u8, u8) = (1980, 1, 1, 0, 0, 0);

/// Input request for [`MultipageBundleExportService::prepare_bundle`].
#[derive(Debug, Clone)]
pub struct MultipageBundleRequest {
    /// Bundle format string embedded in `manifest.json` (e.g. `"svg-zip"` or `"png-zip"`).
    pub bundle_format_label: String,
    /// Per-page format (`ExportFormat::Svg` or `ExportFormat::Png`).
    pub page_format: ExportFormat,
    /// Per-page file extension (`"svg"` or `"png"`).
    pub file_extension: String,
    pub theme: ThemePreset,
    pub edge_routing: EdgeRoutingStyle,
    pub png_scale: f32,
    pub strict_aws: bool,
    pub generated_by: String,
}

/// Manifest entry describing a single page file inside the multi-page bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreparedBundleManifestPage {
    pub page_id: String,
    pub page_name: String,
    pub filename: String,
    pub byte_len: usize,
}

/// Verified, deterministic multi-page bundle payload ready for streaming or ZIP archival.
#[derive(Debug, Clone)]
pub struct PreparedMultipageBundle {
    pub ordered_entries: Vec<(String, Vec<u8>)>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub manifest_json_bytes: Vec<u8>,
    pub manifest_pages: Vec<PreparedBundleManifestPage>,
    pub warnings: Vec<String>,
    pub fidelity: ExportFidelity,
    pub total_uncompressed_bytes: usize,
    pub total_png_pixels: u64,
}

/// Sanitizes a page name into a deterministic path-safe ASCII slug (`<= 48` chars), falling
/// back to `fallback` and then `"page"`.
pub fn sanitize_bundle_slug(raw: &str, fallback: &str) -> String {
    let mapped: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let collapsed = mapped
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let clipped: String = collapsed.chars().take(48).collect();
    if !clipped.is_empty() {
        return clipped;
    }
    let fb: String = fallback
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if fb.is_empty() {
        "page".to_string()
    } else {
        fb
    }
}

/// Extracts total pixel count `(width * height)` from a PNG IHDR chunk, if present.
pub fn read_png_pixels(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some(u64::from(w).saturating_mul(u64::from(h)))
}

/// Enforces projected PNG pixel budget BEFORE rasterizing a page so huge layouts fail fast.
pub fn validate_png_raster_budget(
    width: f64,
    height: f64,
    scale: f32,
    running_pixels: u64,
) -> Result<(), ApplicationError> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Ok(());
    }
    let s = f64::from(scale.max(1.0));
    let px_w = (width * s).ceil().max(1.0) as u64;
    let px_h = (height * s).ceil().max(1.0) as u64;
    let page_pixels = px_w.saturating_mul(px_h);
    if running_pixels.saturating_add(page_pixels) > MAX_BUNDLE_PNG_PIXELS {
        return Err(ApplicationError::InvalidInput {
            code: "EXPORT_LIMIT_EXCEEDED",
            message: format!(
                "projected bundle PNG pixel count exceeds {MAX_BUNDLE_PNG_PIXELS} pixel limit"
            ),
        });
    }
    Ok(())
}

/// Application service preparing deterministic multi-page SVG/PNG bundle entries & `manifest.json`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MultipageBundleExportService;

impl MultipageBundleExportService {
    /// Validates page bounds, checks pre-raster PNG pixel limits before rasterizing each page,
    /// exports all pages deterministically, and generates canonical `manifest.json`.
    pub fn prepare_bundle(
        catalog: &CatalogRegistry,
        cache: Option<&Arc<LruLayoutCache>>,
        doc: &ArchitectureDocument,
        assets: &dyn IconAssetProvider,
        req: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError> {
        if doc.pages.is_empty() {
            return Err(ApplicationError::InvalidInput {
                code: "EXPORT_INVALID_INPUT",
                message: "document must contain at least one page for bundle export".to_string(),
            });
        }
        if doc.pages.len() > MAX_BUNDLE_PAGES {
            return Err(ApplicationError::InvalidInput {
                code: "EXPORT_LIMIT_EXCEEDED",
                message: format!(
                    "page count {} exceeds bundle limit {MAX_BUNDLE_PAGES}",
                    doc.pages.len()
                ),
            });
        }
        let topology_fp = fingerprint_topology(doc)?;
        let full_fp = fingerprint_full(doc)?;
        let layout_svc = match cache {
            Some(c) => LayoutService::with_cache(catalog, Arc::clone(c)),
            None => LayoutService::new(catalog),
        };
        let export_svc = match cache {
            Some(c) => ExportArchitectureService::with_cache(catalog, Arc::clone(c)),
            None => ExportArchitectureService::new(catalog),
        };

        let mut ordered_entries = Vec::with_capacity(doc.pages.len() + 1);
        let mut files = BTreeMap::new();
        let mut manifest_pages = Vec::with_capacity(doc.pages.len());
        let mut total_bytes: usize = 0;
        let mut total_pixels: u64 = 0;
        let mut warnings = Vec::new();
        let mut fidelity = ExportFidelity::Lossless;

        for (idx, page) in doc.pages.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(ApplicationError::Port(PortError::cancelled()));
            }
            if req.page_format == ExportFormat::Png {
                let mut layout_req = RenderArchitectureRequest {
                    page_id: Some(page.id.clone()),
                    layout_options: LayoutOptions::default(),
                    validator_options: ValidatorOptions {
                        strict_aws: req.strict_aws,
                        include_best_practices: true,
                    },
                };
                layout_req.validator_options.strict_aws = req.strict_aws;
                let pre_layout =
                    layout_svc.render_architecture_cancellable(doc, &layout_req, cancel)?;
                if let Some(layout) = pre_layout.layouts.first() {
                    validate_png_raster_budget(
                        f64::from(layout.bounds.w),
                        f64::from(layout.bounds.h),
                        req.png_scale,
                        total_pixels,
                    )?;
                }
            }

            let export_req = ExportArchitectureRequest {
                format: req.page_format,
                page_id: Some(page.id.clone()),
                theme: req.theme,
                edge_routing: req.edge_routing,
                png_scale: req.png_scale,
                validator_options: ValidatorOptions {
                    strict_aws: req.strict_aws,
                    include_best_practices: true,
                },
                layout_options: LayoutOptions::default(),
            };
            let res = export_svc.export_cancellable(doc, &export_req, assets, cancel)?;
            total_bytes = total_bytes.saturating_add(res.output.bytes.len());
            if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
                return Err(ApplicationError::InvalidInput {
                    code: "EXPORT_LIMIT_EXCEEDED",
                    message: "bundle uncompressed size exceeds 48 MiB limit".to_string(),
                });
            }
            if req.page_format == ExportFormat::Png {
                total_pixels =
                    total_pixels.saturating_add(read_png_pixels(&res.output.bytes).unwrap_or(0));
                if total_pixels > MAX_BUNDLE_PNG_PIXELS {
                    return Err(ApplicationError::InvalidInput {
                        code: "EXPORT_LIMIT_EXCEEDED",
                        message: "bundle total PNG pixel count exceeds 64M limit".to_string(),
                    });
                }
            }
            if res.output.fidelity == ExportFidelity::OpaquePreserved {
                fidelity = ExportFidelity::OpaquePreserved;
            }
            warnings.extend(res.output.warnings.into_iter().map(|w| w.message));
            let filename = format!(
                "page-{:02}-{}.{}",
                idx + 1,
                sanitize_bundle_slug(&page.name, &page.id),
                req.file_extension
            );
            let byte_len = res.output.bytes.len();
            files.insert(filename.clone(), res.output.bytes.clone());
            ordered_entries.push((filename.clone(), res.output.bytes));
            manifest_pages.push(PreparedBundleManifestPage {
                page_id: page.id.clone(),
                page_name: page.name.clone(),
                filename,
                byte_len,
            });
        }

        let manifest = serde_json::json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "topology_fingerprint": topology_fp,
            "full_fingerprint": full_fp,
            "format": req.bundle_format_label,
            "pages": manifest_pages,
            "warnings": warnings,
            "fidelity": fidelity,
            "generated_by": req.generated_by,
        });
        let manifest_json_bytes =
            serde_json::to_vec_pretty(&manifest).map_err(|err| ApplicationError::InvalidInput {
                code: "EXPORT_MANIFEST_ERROR",
                message: format!("failed serializing bundle manifest: {err}"),
            })?;
        total_bytes = total_bytes.saturating_add(manifest_json_bytes.len());
        if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            return Err(ApplicationError::InvalidInput {
                code: "EXPORT_LIMIT_EXCEEDED",
                message: "bundle uncompressed size exceeds 48 MiB limit".to_string(),
            });
        }
        files.insert("manifest.json".to_string(), manifest_json_bytes.clone());
        ordered_entries.push(("manifest.json".to_string(), manifest_json_bytes.clone()));

        Ok(PreparedMultipageBundle {
            ordered_entries,
            files,
            manifest_json_bytes,
            manifest_pages,
            warnings,
            fidelity,
            total_uncompressed_bytes: total_bytes,
            total_png_pixels: total_pixels,
        })
    }
}
