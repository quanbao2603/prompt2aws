//! PNG rasterization tests under opt-in feature `png` (`resvg` MPL-2.0 — E1 approved).

#![cfg(feature = "png")]

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_png, export_png_output, export_png_preview, export_svg, ExportError, IconAssetProvider,
    NoIconAssets, PngExportOptions, PngPreviewOptions, SvgExportOptions, ThemePreset,
};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SHORTHAND: &str = include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");
const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn read_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

#[test]
fn exports_valid_png_with_expected_magic_bytes_and_scaled_dimensions() -> TestResult {
    let doc = parse_yaml(SHORTHAND)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let svg_out = export_svg(
        &doc,
        &layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    let svg = svg_out.as_str()?;

    let png_1x = export_png(svg, &PngExportOptions::default())?;
    let (w1, h1) = read_png_dimensions(&png_1x).ok_or("invalid PNG header at 1x")?;
    assert!(w1 > 0 && h1 > 0);

    let png_2x = export_png(
        svg,
        &PngExportOptions {
            scale: 2.0,
            ..PngExportOptions::default()
        },
    )?;
    let (w2, h2) = read_png_dimensions(&png_2x).ok_or("invalid PNG header at 2x")?;
    assert_eq!(w2, w1 * 2);
    assert_eq!(h2, h1 * 2);
    Ok(())
}

#[test]
fn golden_aws_rasterizes_and_enforces_max_pixels_and_scale_bounds() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let svg_out = export_svg(
        &doc,
        &layout,
        &registry,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    let svg = svg_out.as_str()?;

    // 1x Golden #1 succeeds within default 32M pixel cap.
    let png = export_png(svg, &PngExportOptions::default())?;
    let (w, h) = read_png_dimensions(&png).ok_or("invalid PNG header on Golden #1")?;
    assert!(w > 1000 && h > 500);

    // Tiny max_pixels cap rejects cleanly with LimitExceeded (anti-OOM).
    let Err(err) = export_png(
        svg,
        &PngExportOptions {
            scale: 1.0,
            max_pixels: 100,
            ..PngExportOptions::default()
        },
    ) else {
        return Err("expected max_pixels rejection".into());
    };
    assert_eq!(err.error_code(), "EXPORT_LIMIT_EXCEEDED");

    // Explicit max_svg_bytes cap rejects oversized SVG BEFORE parsing into usvg.
    let Err(svg_cap_err) = export_png(
        svg,
        &PngExportOptions {
            max_svg_bytes: 64,
            ..PngExportOptions::default()
        },
    ) else {
        return Err("expected max_svg_bytes rejection".into());
    };
    assert!(matches!(
        svg_cap_err,
        ExportError::LimitExceeded {
            limit: "max_svg_bytes",
            max: 64,
            ..
        }
    ));
    assert_eq!(svg_cap_err.error_code(), "EXPORT_LIMIT_EXCEEDED");
    assert!(!svg_cap_err.is_retryable());

    // Out-of-range or NaN scale rejected cleanly.
    for bad_scale in [0.5_f32, 5.0_f32, f32::NAN] {
        let Err(err) = export_png(
            svg,
            &PngExportOptions {
                scale: bad_scale,
                ..PngExportOptions::default()
            },
        ) else {
            return Err("expected invalid scale rejection".into());
        };
        assert!(matches!(err, ExportError::InvalidInput { .. }));
    }
    Ok(())
}

struct PngMemoryAssets(BTreeMap<String, Vec<u8>>);

impl PngMemoryAssets {
    fn new() -> Self {
        Self(BTreeMap::new())
    }

    fn with_svg(mut self, path: &str, body: &str) -> Self {
        self.0.insert(path.to_string(), body.as_bytes().to_vec());
        self
    }
}

impl IconAssetProvider for PngMemoryAssets {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        self.0.get(relative_asset_path).cloned()
    }
}

#[test]
fn u1_container_headers_group_icons_and_actor_external_glyphs_rasterize_in_light_and_dark_themes(
) -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u1_png_theme_parity", title: "U1 PNG Light and Dark" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - { id: "c_cloud", kind: "aws_cloud", label: "AWS Cloud", subtitle: "prod" }
        - { id: "c_acct", kind: "aws_account", label: "AWS Account", parent: "c_cloud" }
        - { id: "c_reg", kind: "region", label: "Primary Region", subtitle: "us-east-1", parent: "c_acct" }
        - { id: "c_grp", kind: "component_group", label: "Compute", subtitle: "Serverless", parent: "c_reg" }
      nodes:
        - id: "fn_handler"
          label: "Orchestrator"
          parent: "c_grp"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
        - id: "human_reviewer"
          kind: "actor"
          label: "Human Reviewer"
        - id: "github_repo"
          kind: "external_system"
          label: "GitHub Repository"
        - id: "partner_api"
          kind: "external_system"
          label: "Partner API"
      edges:
        - { id: "e_1", from: "fn_handler", to: "github_repo", label: "Open PR" }
        - { id: "e_2", from: "github_repo", to: "human_reviewer", label: "Review" }
        - { id: "e_3", from: "fn_handler", to: "partner_api", label: "Webhook" }
"#,
    )?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let group_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="2" y="2" width="28" height="28" rx="4" fill="#147EBA"/></svg>"##;
    let assets = PngMemoryAssets::new()
        .with_svg("icons/groups/aws-cloud-logo_dark.svg", group_svg)
        .with_svg("icons/groups/aws-cloud-logo.svg", group_svg)
        .with_svg("icons/groups/aws-account.svg", group_svg)
        .with_svg("icons/groups/region.svg", group_svg)
        .with_svg("icons/services/compute/aws-lambda.svg", group_svg);

    for preset in [ThemePreset::AwsOfficial, ThemePreset::Dark] {
        let svg_opts = SvgExportOptions {
            theme: preset,
            edge_routing: EdgeRoutingStyle::SmoothStep,
            include_trace_attributes: true,
        };
        let svg_out = export_svg(&doc, &layout, &registry, &assets, &svg_opts)?;
        let svg = svg_out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert_eq!(svg_out.provenance.icons_embedded, 4);
        assert_eq!(svg_out.provenance.icons_fallback, 3);
        assert!(svg.contains("data-p2a-glyph=\"actor\""));
        assert!(svg.contains("data-p2a-glyph=\"code\""));
        assert!(svg.contains("data-p2a-glyph=\"external_system\""));

        for cid in ["c_cloud", "c_acct", "c_reg", "c_grp"] {
            let cg = &layout.containers[cid];
            let title_x_attr = format!("<text x=\"{}\" ", cg.title_rect.x);
            assert!(
                svg.contains(&title_x_attr),
                "{cid} missing title <text x=\"{}\">",
                cg.title_rect.x
            );
            if let Some(ir) = cg.icon_rect {
                assert!(cg.title_rect.x >= ir.right() + 6);
            } else {
                assert!(cg.title_rect.x >= cg.outer_rect.x + 8);
            }
        }

        let png_out = export_png_output(
            &doc,
            &layout,
            &registry,
            &assets,
            &svg_opts,
            &PngExportOptions::default(),
        )?;
        let (w, h) = read_png_dimensions(&png_out.bytes)
            .ok_or("expected valid PNG output for U1 light/dark parity")?;
        assert!(w > 200 && h > 100);
    }
    Ok(())
}

#[test]
fn default_png_export_is_deterministic_independent_of_os_fonts_and_supports_vietnamese(
) -> TestResult {
    let default_opts = PngExportOptions::default();
    let default_preview = PngPreviewOptions::default();
    assert!(!default_opts.allow_system_font_fallback);
    assert!(!default_preview.allow_system_font_fallback);

    // SVGs naming OS-specific fonts (Arial, Helvetica, Segoe UI, Liberation Sans) MUST resolve
    // identically to bare `sans-serif` under default embedded-only Roboto rendering.
    let svg_os_named = r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="80"><rect width="520" height="80" fill="#ffffff"/><text x="16" y="48" font-family="Arial, Helvetica, Segoe UI, Liberation Sans, sans-serif" font-size="20" fill="#111111">Kiến trúc Đám mây Độc lập Ước lượng ₫</text></svg>"##;
    let svg_generic = r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="80"><rect width="520" height="80" fill="#ffffff"/><text x="16" y="48" font-family="sans-serif" font-size="20" fill="#111111">Kiến trúc Đám mây Độc lập Ước lượng ₫</text></svg>"##;
    let svg_ascii = r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="80"><rect width="520" height="80" fill="#ffffff"/><text x="16" y="48" font-family="sans-serif" font-size="20" fill="#111111">Kien truc Dam may Doc lap Uoc luong d</text></svg>"##;
    let svg_blank = r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="80"><rect width="520" height="80" fill="#ffffff"/></svg>"##;

    let png_os_named = export_png(svg_os_named, &default_opts)?;
    let png_generic_a = export_png(svg_generic, &default_opts)?;
    let png_generic_b = export_png(svg_generic, &default_opts)?;
    let png_ascii = export_png(svg_ascii, &default_opts)?;
    let png_blank = export_png(svg_blank, &default_opts)?;

    assert_eq!(png_generic_a, png_generic_b);
    assert_eq!(
        png_os_named, png_generic_a,
        "default PNG export must ignore host OS system font names and use embedded Roboto deterministically"
    );
    assert_ne!(png_generic_a, png_blank);
    assert_ne!(
        png_generic_a, png_ascii,
        "embedded Roboto must render distinct Vietnamese diacritic glyphs instead of dropping accents"
    );

    let (prev_os_named, pw1, ph1) = export_png_preview(svg_os_named, &default_preview)?;
    let (prev_generic, pw2, ph2) = export_png_preview(svg_generic, &default_preview)?;
    assert_eq!((pw1, ph1), (520, 80));
    assert_eq!((pw1, ph1), (pw2, ph2));
    assert_eq!(prev_os_named, prev_generic);
    Ok(())
}
