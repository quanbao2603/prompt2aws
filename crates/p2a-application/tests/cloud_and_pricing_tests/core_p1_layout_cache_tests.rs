//! Acceptance tests for `CORE-P1-1`: bounded `LruLayoutCache` hit/miss & cancel preservation.

use p2a_application::{
    ApplicationError, ExportArchitectureRequest, ExportArchitectureService, ExportFormat,
    LayoutService, NoIconAssets, RenderArchitectureRequest,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{AtomicCancelFlag, PortErrorCategory};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SAMPLE_YAML: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn lru_layout_cache_produces_byte_identical_svg_and_respects_cancel() -> TestResult {
    let catalog = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(SAMPLE_YAML)?;

    let layout_svc = LayoutService::new(&catalog);
    let export_svc = ExportArchitectureService::new(&catalog);

    // 1. Cold render populates cache; subsequent export hits cache and matches cold SVG byte-for-byte.
    let render_1 = layout_svc.render_architecture(&doc, &RenderArchitectureRequest::default())?;
    let export_1 = export_svc.export(
        &doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NoIconAssets,
    )?;
    let export_2 = export_svc.export(
        &doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NoIconAssets,
    )?;
    assert_eq!(render_1.layouts[0], export_1.layout);
    assert_eq!(export_1.layout, export_2.layout);
    assert_eq!(export_1.output.bytes, export_2.output.bytes);

    // 2. Changing layout options (grid step) misses cache and produces distinct layout options_hash.
    let mut alt_req = ExportArchitectureRequest {
        format: ExportFormat::Svg,
        ..Default::default()
    };
    alt_req.layout_options.grid = 16;
    let export_alt = export_svc.export(&doc, &alt_req, &NoIconAssets)?;
    assert_ne!(export_alt.layout.options_hash, export_1.layout.options_hash);

    // 3. Even when entry is warm in LRU cache, a cancelled flag MUST abort cleanly.
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();
    let cancelled = export_svc.export_cancellable(
        &doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Svg,
            ..Default::default()
        },
        &NoIconAssets,
        &cancel,
    );
    assert!(matches!(
        cancelled,
        Err(ApplicationError::Port(pe)) if pe.category == PortErrorCategory::Cancelled
    ));

    Ok(())
}
