use p2a_catalog::CatalogRegistry;
use p2a_export::{
    drawio_container_stroke, export_drawio, export_mermaid, export_svg, DiagramExporter,
    DrawioExportOptions, ExportContext, ExportError, ExportFormatId, ExportOutput, ExportRegistry,
    MermaidExportOptions, NoIconAssets, SvgExportOptions, Theme, ThemePreset, EXPORTER_VERSION,
};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{parse_yaml, ContainerKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

struct CustomDotExporter;

impl DiagramExporter for CustomDotExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Custom("dot".to_string())
    }

    fn format_name(&self) -> &str {
        "dot"
    }

    fn mime_type(&self) -> &str {
        "text/vnd.graphviz"
    }

    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.layout.ok_or_else(|| ExportError::InvalidInput {
            reason: "dot requires layout".to_string(),
        })?;
        let dot = format!(
            "digraph \"{}\" {{ /* {} */ }}",
            ctx.doc.meta.id, layout.page_id
        );
        Ok(ExportOutput {
            format: "dot".to_string(),
            mime_type: self.mime_type().to_string(),
            bytes: dot.into_bytes(),
            fidelity: ExportFidelity::Lossy,
            provenance: p2a_export::AssetProvenance {
                exporter_version: EXPORTER_VERSION.to_string(),
                document_id: ctx.doc.meta.id.clone(),
                document_revision: ctx.doc.document_revision,
                page_id: layout.page_id.clone(),
                topology_fingerprint: layout.topology_fingerprint.clone(),
                full_fingerprint: String::new(),
                layout_version: 1,
                options_hash: "dot".to_string(),
                catalog_content_hash: None,
                asset_mode: ctx.registry.asset_mode().as_str().to_string(),
                icons_embedded: 0,
                icons_fallback: 0,
            },
            warnings: Vec::new(),
        })
    }
}

#[test]
fn export_registry_dispatches_builtin_and_custom_exporters_deterministically() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let catalog = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let layouts = std::slice::from_ref(&layout);

    let mut reg = ExportRegistry::default_built_in();
    let formats = reg.supported_formats();
    assert!(formats.contains(&ExportFormatId::Svg));
    assert!(formats.contains(&ExportFormatId::Drawio));
    assert!(formats.contains(&ExportFormatId::DrawioMultipage));
    assert!(formats.contains(&ExportFormatId::Mermaid));
    assert!(formats.contains(&ExportFormatId::Json));
    assert!(formats.contains(&ExportFormatId::Yaml));

    let ctx = ExportContext::new(&doc, &catalog, &NoIconAssets)
        .with_layout(&layout)
        .with_layouts(layouts);

    let svg_via_reg = reg.export(&ExportFormatId::Svg, &ctx)?;
    let svg_direct = export_svg(
        &doc,
        &layout,
        &catalog,
        &NoIconAssets,
        &SvgExportOptions::default(),
    )?;
    assert_eq!(svg_via_reg.bytes, svg_direct.bytes);

    let drawio_via_reg = reg.export(&ExportFormatId::Drawio, &ctx)?;
    let drawio_direct = export_drawio(&doc, &layout, &catalog, &DrawioExportOptions::default())?;
    assert_eq!(drawio_via_reg.bytes, drawio_direct.bytes);

    let mermaid_via_reg = reg.export(&ExportFormatId::Mermaid, &ctx)?;
    let mermaid_direct = export_mermaid(&doc, &layout, &MermaidExportOptions::default())?;
    assert_eq!(mermaid_via_reg.bytes, mermaid_direct.bytes);

    let json_out = reg.export(&ExportFormatId::Json, &ctx)?;
    assert_eq!(json_out.fidelity, ExportFidelity::Lossless);
    let yaml_out = reg.export(&ExportFormatId::Yaml, &ctx)?;
    assert_eq!(yaml_out.fidelity, ExportFidelity::Lossless);

    reg.register(CustomDotExporter);
    let dot_id = ExportFormatId::Custom("dot".to_string());
    let dot_out = reg.export(&dot_id, &ctx)?;
    assert_eq!(dot_out.format, "dot");
    assert!(dot_out.as_str()?.contains("digraph"));
    Ok(())
}

#[test]
fn unified_palette_drives_both_svg_theme_and_drawio_container_strokes() {
    let aws_theme = Theme::for_preset(ThemePreset::AwsOfficial);
    for kind in [
        ContainerKind::AwsCloud,
        ContainerKind::AwsAccount,
        ContainerKind::Region,
        ContainerKind::Vpc,
        ContainerKind::AvailabilityZone,
        ContainerKind::PublicSubnet,
        ContainerKind::PrivateSubnet,
        ContainerKind::SecurityGroup,
        ContainerKind::AutoScalingGroup,
        ContainerKind::OnPremises,
        ContainerKind::ExternalZone,
    ] {
        assert_eq!(
            aws_theme.kind_style(&kind, None).stroke,
            drawio_container_stroke(&kind),
            "SVG Theme and Draw.io stroke diverged for {kind:?}"
        );
    }
}
