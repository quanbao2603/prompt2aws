//! Golden SVG & Mermaid export tests: validity, traceability, provenance,
//! determinism, theme presets, and the absolute prohibition on `<foreignObject>`.

use std::collections::BTreeMap;

use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_export::{
    export_mermaid, export_svg, IconAssetProvider, MermaidExportOptions, SvgExportOptions,
    EXPORTER_VERSION,
};
use p2a_layout::{
    layout_page, ApproxTextMeasurer, LayoutOptions, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT,
};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{parse_yaml, CatalogEntryKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct MemoryAssets {
    files: BTreeMap<String, Vec<u8>>,
}

impl MemoryAssets {
    fn empty() -> Self {
        Self {
            files: BTreeMap::new(),
        }
    }

    fn with_svg(mut self, path: &str, body: &str) -> Self {
        self.files
            .insert(path.to_string(), body.as_bytes().to_vec());
        self
    }
}

impl IconAssetProvider for MemoryAssets {
    fn load_svg_bytes(&self, relative_asset_path: &str) -> Option<Vec<u8>> {
        self.files.get(relative_asset_path).cloned()
    }
}

const LAMBDA_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80">
<defs><linearGradient id="grad1"><stop offset="0%" stop-color="#ED7100"/></linearGradient></defs>
<rect width="80" height="80" fill="url(#grad1)"/></svg>"##;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SHORTHAND: &str = include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");
const LOGICAL: &str = include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");

fn export_fixture_output(
    yaml: &str,
    assets: &dyn IconAssetProvider,
    options: &SvgExportOptions,
) -> Result<p2a_export::ExportOutput, Box<dyn std::error::Error>> {
    let doc = parse_yaml(yaml)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    Ok(export_svg(&doc, &layout, &registry, assets, options)?)
}

#[test]
fn golden_fixtures_never_contain_foreign_object_and_include_provenance() -> TestResult {
    for (name, yaml) in [
        ("aws-workload-discovery", GOLDEN_AWS),
        ("shorthand-single-page", SHORTHAND),
        ("logical-architecture", LOGICAL),
    ] {
        let output =
            export_fixture_output(yaml, &MemoryAssets::empty(), &SvgExportOptions::default())?;
        let svg = output.as_str()?;
        assert!(
            !svg.to_ascii_lowercase().contains("<foreignobject"),
            "{name} exported SVG must never contain <foreignObject>"
        );
        assert!(svg.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert_eq!(output.provenance.exporter_version, EXPORTER_VERSION);
        assert!(!output.provenance.topology_fingerprint.is_empty());
        assert!(!output.provenance.full_fingerprint.is_empty());
        assert!(!output.provenance.options_hash.is_empty());
        assert!(output.provenance.catalog_content_hash.is_some());
    }
    Ok(())
}

#[test]
fn exported_svg_embeds_sanitized_symbol_and_trace_attributes() -> TestResult {
    let assets =
        MemoryAssets::empty().with_svg("icons/services/compute/aws-lambda.svg", LAMBDA_SVG);
    let output = export_fixture_output(SHORTHAND, &assets, &SvgExportOptions::default())?;
    let svg = output.as_str()?;

    assert_eq!(output.provenance.icons_embedded, 1);
    assert!(svg.contains("<symbol id=\"sym-"), "symbol must be embedded");
    assert!(
        svg.contains("<use href=\"#sym-"),
        "symbol must be referenced"
    );
    assert!(
        svg.contains("data-p2a-id=\"fn_orders\""),
        "node must carry trace attribute"
    );
    assert!(
        svg.contains("data-p2a-kind=\"node\""),
        "node kind attribute must be present"
    );
    assert!(
        svg.contains("data-p2a-entry-id=\"service:compute:aws-lambda\""),
        "catalog entry id must be traceable"
    );
    assert!(
        svg.contains("id=\"") && !svg.contains("id=\"grad1\""),
        "source icon ids must be namespaced"
    );
    assert!(
        svg.contains("url(#") && !svg.contains("url(#grad1)"),
        "url(#..) references must be rewritten to the namespaced id"
    );
    Ok(())
}

#[test]
fn golden_aws_exports_all_themes_smooth_step_and_mermaid_lossy_projection() -> TestResult {
    let doc = parse_yaml(GOLDEN_AWS)?;
    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    for preset in [
        ThemePreset::AwsOfficial,
        ThemePreset::MinimalBw,
        ThemePreset::Dark,
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &MemoryAssets::empty(),
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::SmoothStep,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert!(svg.contains("data-p2a-id=\"aws_cloud\""));
        assert!(svg.contains("data-p2a-id=\"appsync\""));
        assert!(out.has_warning("EXPORT_ICON_FALLBACK_USED"));
    }

    let mermaid = export_mermaid(&doc, &layout, &MermaidExportOptions::default())?;
    let mmd = mermaid.as_str()?;
    assert_eq!(mermaid.fidelity, ExportFidelity::Lossy);
    assert!(mmd.contains("flowchart LR"));
    assert!(mmd.contains("subgraph aws_cloud"));
    assert!(mmd.contains("appsync"));
    Ok(())
}

#[test]
fn export_is_byte_deterministic_across_repeated_runs() -> TestResult {
    let first = export_fixture_output(
        GOLDEN_AWS,
        &MemoryAssets::empty(),
        &SvgExportOptions::default(),
    )?;
    let second = export_fixture_output(
        GOLDEN_AWS,
        &MemoryAssets::empty(),
        &SvgExportOptions::default(),
    )?;
    assert_eq!(
        first.bytes, second.bytes,
        "SVG export must be byte-deterministic"
    );
    Ok(())
}

#[test]
fn svg_edge_label_chip_matches_rust_outer_rect_and_typography_across_themes() -> TestResult {
    let mut doc = parse_yaml(LOGICAL)?;
    // Give e_cust_api a multi-line truncated label & description to test chip parity & <title>/<desc>.
    if let Some(e) = doc.pages[0]
        .topology
        .edges
        .iter_mut()
        .find(|e| e.id == "e_cust_api")
    {
        e.label = Some(
            "Invoke Bedrock Converse API with strict JSON schema validation & retry".to_string(),
        );
        e.description = Some("Full protocol & IAM details <preserved>".to_string());
    }

    let registry = CatalogRegistry::from_embedded()?;
    let layout = layout_page(
        &doc,
        &doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let route = &layout.edges["e_cust_api"];
    let lr = route
        .label_rect
        .ok_or("expected label_rect on e_cust_api")?;
    assert!(route.label_truncated);
    assert_eq!(route.label_lines.len(), 2);

    for preset in [
        ThemePreset::AwsOfficial,
        ThemePreset::MinimalBw,
        ThemePreset::Dark,
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &MemoryAssets::empty(),
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        // Exact Rust outer chip rect (no -2/+4 ad-hoc padding).
        let expected_rect = format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
            lr.x, lr.y, lr.w, lr.h
        );
        assert!(
            svg.contains(&expected_rect),
            "SVG missing exact chip rect `{expected_rect}` for theme {preset:?}"
        );
        assert!(
            svg.contains(&format!("font-size=\"{EDGE_LABEL_FONT_SIZE}\"")),
            "SVG missing shared EDGE_LABEL_FONT_SIZE={EDGE_LABEL_FONT_SIZE}"
        );
        assert!(
            svg.contains(&format!("dy=\"{EDGE_LABEL_LINE_HEIGHT}\"")),
            "SVG missing shared EDGE_LABEL_LINE_HEIGHT={EDGE_LABEL_LINE_HEIGHT}"
        );
        for line in &route.label_lines {
            let escaped = line.replace('&', "&amp;");
            assert!(
                svg.contains(&escaped),
                "SVG missing Rust-wrapped edge line `{escaped}`"
            );
        }
        assert!(svg.contains("<title>Invoke Bedrock Converse API with strict JSON schema validation &amp; retry</title>"));
        assert!(svg.contains("<desc>Full protocol &amp; IAM details &lt;preserved&gt;</desc>"));
    }
    Ok(())
}

fn tagged_svg(mark_id: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path id="{mark_id}" d="M 4 4 H 28 V 28 H 4 Z" fill="#FF9900"/></svg>"##
    )
}

fn find_g_open(haystack: &str) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find("<g") {
        let abs = offset + pos;
        if matches!(haystack.as_bytes().get(abs + 2), Some(b' ' | b'>')) {
            return Some(abs);
        }
        offset = abs + 2;
    }
    None
}

fn extract_group_by_id<'a>(
    svg: &'a str,
    kind: &str,
    id: &str,
) -> Result<&'a str, Box<dyn std::error::Error>> {
    let needle = format!("data-p2a-id=\"{id}\" data-p2a-kind=\"{kind}\"");
    let attr_pos = svg
        .find(&needle)
        .ok_or_else(|| format!("missing {kind} group '{id}'"))?;
    let start = svg[..attr_pos]
        .rfind("<g")
        .ok_or_else(|| format!("missing opening <g for '{id}'"))?;

    let mut depth = 0usize;
    let mut cursor = start;
    while cursor < svg.len() {
        let rest = &svg[cursor..];
        let next_open = find_g_open(rest);
        let next_close = rest.find("</g>");
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                depth += 1;
                cursor += o + 2;
            }
            (_, Some(c)) => {
                depth = depth.saturating_sub(1);
                let end = cursor + c + 4;
                if depth == 0 {
                    return Ok(&svg[start..end]);
                }
                cursor = end;
            }
            _ => break,
        }
    }
    Err(format!("unclosed <g> for {kind} '{id}'").into())
}

fn parse_attr_i32(tag: &str, attr: &str) -> Result<i32, Box<dyn std::error::Error>> {
    let needle = format!("{attr}=\"");
    let start = tag
        .find(&needle)
        .ok_or_else(|| format!("missing attribute '{attr}' in '{tag}'"))?
        + needle.len();
    let end = tag[start..]
        .find('"')
        .ok_or_else(|| format!("unterminated attribute '{attr}' in '{tag}'"))?;
    Ok(tag[start..start + end].parse::<i32>()?)
}

fn extract_container_title_tag<'a>(
    group_svg: &'a str,
    label: &str,
) -> Result<&'a str, Box<dyn std::error::Error>> {
    let marker = "font-size=\"12\" font-weight=\"600\"";
    let marker_pos = group_svg
        .find(marker)
        .ok_or_else(|| format!("missing title <text> for '{label}' in '{group_svg}'"))?;
    let open = group_svg[..marker_pos]
        .rfind("<text ")
        .ok_or_else(|| format!("missing <text open tag for '{label}'"))?;
    let close = group_svg[open..]
        .find('>')
        .ok_or_else(|| format!("unterminated <text tag for '{label}'"))?
        + open
        + 1;
    let tail_after_close = group_svg[close..]
        .find("</text>")
        .ok_or_else(|| format!("missing </text> for '{label}'"))?;
    let after_title = &group_svg[close + tail_after_close + 7..];
    assert!(
        !after_title.contains("<text"),
        "container subtitle must stay inside header <text>, found extra <text> in '{group_svg}'"
    );
    Ok(&group_svg[open..close])
}

#[test]
fn container_header_title_respects_title_rect_icon_clearance_and_inline_subtitle() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u1_header_clearance", title: "Container Header Clearance" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
          subtitle: "prod-acct"
        - id: "vpc_main"
          kind: "vpc"
          label: "Core VPC"
          subtitle: "10.0.0.0/16"
          parent: "aws_cloud"
        - id: "app_group"
          kind: "component_group"
          label: "Compute Tier"
          subtitle: "Serverless"
          parent: "vpc_main"
      nodes:
        - id: "fn_api"
          label: "API Lambda"
          parent: "app_group"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            slug: "aws-lambda"
            asset: "icons/services/compute/aws-lambda.svg"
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

    let assets = MemoryAssets::empty()
        .with_svg(
            "icons/groups/aws-cloud-logo_dark.svg",
            &tagged_svg("cloud-light"),
        )
        .with_svg(
            "icons/groups/virtual-private-cloud-vpc.svg",
            &tagged_svg("vpc-icon"),
        );

    for (run_name, provider) in [
        ("with_group_icons", &assets as &dyn IconAssetProvider),
        (
            "with_fallback_badges",
            &MemoryAssets::empty() as &dyn IconAssetProvider,
        ),
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            provider,
            &SvgExportOptions::default(),
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));

        for (cid, label, expected_sub) in [
            ("aws_cloud", "AWS Cloud", "(prod-acct)"),
            ("vpc_main", "Core VPC", "(10.0.0.0/16)"),
            ("app_group", "Compute Tier", "(Serverless)"),
        ] {
            let cg = &layout.containers[cid];
            let group_svg = extract_group_by_id(svg, "container", cid)?;
            let title_tag = extract_container_title_tag(group_svg, label)?;
            let title_x = parse_attr_i32(title_tag, "x")?;
            let title_y = parse_attr_i32(title_tag, "y")?;

            assert_eq!(
                title_x, cg.title_rect.x,
                "{run_name}: {cid} title x must equal cg.title_rect.x"
            );
            if let Some(ir) = cg.icon_rect {
                assert!(
                    title_x >= ir.right() + 6,
                    "{run_name}: {cid} title_x ({title_x}) overlapped icon_rect.right() ({})",
                    ir.right()
                );
            } else {
                assert!(
                    title_x >= cg.outer_rect.x + 8,
                    "{run_name}: {cid} iconless title_x ({title_x}) too close to outer_rect.x ({})",
                    cg.outer_rect.x
                );
            }
            assert!(
                title_y >= cg.header_rect.y && title_y < cg.header_rect.bottom(),
                "{run_name}: {cid} title_y ({title_y}) outside header_rect ({:?})",
                cg.header_rect
            );
            assert!(
                title_y < cg.content_rect.y,
                "{run_name}: {cid} title_y ({title_y}) overflowed into content_rect.y ({})",
                cg.content_rect.y
            );
            // P1-1: spacing comes from `dx="4"`, never a collapsible leading space.
            assert!(
                group_svg.contains("<tspan dx=\"4\" ")
                    && group_svg.contains(&format!(">{expected_sub}</tspan>")),
                "{run_name}: {cid} missing inline <tspan dx=\"4\"> subtitle '{expected_sub}'"
            );
            assert!(
                !group_svg.contains("\"> ("),
                "{run_name}: {cid} subtitle <tspan> must not start with whitespace"
            );
        }
    }
    Ok(())
}

#[test]
fn builtin_aws_containers_resolve_group_icons_across_light_and_dark_themes() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u1_builtin_groups", title: "Built-in AWS Group Icons" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - { id: "c_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "c_acct", kind: "aws_account", label: "AWS Account", parent: "c_cloud" }
        - { id: "c_reg", kind: "region", label: "Primary Region", parent: "c_acct" }
        - { id: "c_vpc", kind: "vpc", label: "VPC", parent: "c_reg" }
        - { id: "c_pub", kind: "public_subnet", label: "Public Subnet", parent: "c_vpc" }
        - { id: "c_priv", kind: "private_subnet", label: "Private Subnet", parent: "c_vpc" }
        - { id: "c_asg", kind: "auto_scaling_group", label: "Auto Scaling", parent: "c_priv" }
        - { id: "c_onprem", kind: "on_premises", label: "Corporate DC" }
      nodes:
        - id: "n_ec2"
          label: "App Server"
          parent: "c_asg"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:amazon-ec2"
            kind: "service"
            slug: "amazon-ec2"
            asset: "icons/services/compute/amazon-ec2.svg"
"#,
    )?;

    let layout = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    let assets = MemoryAssets::empty()
        .with_svg(
            "icons/groups/aws-cloud-logo_dark.svg",
            &tagged_svg("mark-cloud-light"),
        )
        .with_svg(
            "icons/groups/aws-cloud-logo.svg",
            &tagged_svg("mark-cloud-dark"),
        )
        .with_svg("icons/groups/aws-account.svg", &tagged_svg("mark-account"))
        .with_svg("icons/groups/region.svg", &tagged_svg("mark-region"))
        .with_svg(
            "icons/groups/virtual-private-cloud-vpc.svg",
            &tagged_svg("mark-vpc"),
        )
        .with_svg(
            "icons/groups/virtual-private-cloud-vpc_dark.svg",
            &tagged_svg("mark-vpc-dark"),
        )
        .with_svg(
            "icons/groups/public-subnet.svg",
            &tagged_svg("mark-public-subnet"),
        )
        .with_svg(
            "icons/groups/private-subnet.svg",
            &tagged_svg("mark-private-subnet"),
        )
        .with_svg(
            "icons/groups/auto-scaling-group.svg",
            &tagged_svg("mark-asg"),
        )
        .with_svg(
            "icons/groups/corporate-data-center.svg",
            &tagged_svg("mark-onprem"),
        )
        .with_svg("icons/services/compute/amazon-ec2.svg", LAMBDA_SVG);

    let embedded_reg = CatalogRegistry::from_embedded()?;
    for (preset, expect_cloud, reject_cloud) in [
        (
            ThemePreset::AwsOfficial,
            "mark-cloud-light",
            "mark-cloud-dark",
        ),
        (
            ThemePreset::MinimalBw,
            "mark-cloud-light",
            "mark-cloud-dark",
        ),
        (ThemePreset::Dark, "mark-cloud-dark", "mark-cloud-light"),
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &embedded_reg,
            &assets,
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert_eq!(
            out.provenance.icons_embedded, 9,
            "all 8 built-in containers + EC2 must embed on {preset:?}"
        );
        assert_eq!(out.provenance.icons_fallback, 0);
        assert!(!out.has_warning("EXPORT_ICON_FALLBACK_USED"));
        assert!(svg.contains(expect_cloud));
        assert!(!svg.contains(reject_cloud));

        for cid in [
            "c_cloud", "c_acct", "c_reg", "c_vpc", "c_pub", "c_priv", "c_asg", "c_onprem",
        ] {
            let group_svg = extract_group_by_id(svg, "container", cid)?;
            assert!(
                group_svg.contains("<use href=\"#sym-"),
                "{cid} must render embedded group symbol on {preset:?}"
            );
            assert!(
                !group_svg.contains("<circle"),
                "{cid} must not fall back to badge circle on {preset:?}"
            );
        }
    }

    // Also verify explicit registry `group:aws-cloud-logo` + dark variant selection on VPC.
    let mut custom_catalog = embedded_reg.catalog().clone();
    custom_catalog.icons.push(CatalogIconEntry {
        id: "group:aws-cloud-logo".to_string(),
        kind: CatalogEntryKind::Group,
        name: "AWS Cloud Logo".to_string(),
        full_name: None,
        slug: "aws-cloud-logo".to_string(),
        category: None,
        service_entry_id: None,
        aka: None,
        asset: "icons/groups/aws-cloud-logo.svg".to_string(),
        asset_dark: Some("icons/groups/aws-cloud-logo_dark.svg".to_string()),
    });
    if let Some(vpc_entry) = custom_catalog
        .icons
        .iter_mut()
        .find(|i| i.id == "group:virtual-private-cloud-vpc")
    {
        vpc_entry.asset_dark = Some("icons/groups/virtual-private-cloud-vpc_dark.svg".to_string());
    }
    let custom_reg = CatalogRegistry::from_parts(
        custom_catalog,
        embedded_reg.rules().clone(),
        CatalogAssetMode::WithAssets,
    )?;

    let dark_out = export_svg(
        &doc,
        &layout,
        &custom_reg,
        &assets,
        &SvgExportOptions {
            theme: ThemePreset::Dark,
            edge_routing: EdgeRoutingStyle::Orthogonal,
            include_trace_attributes: true,
        },
    )?;
    let dark_svg = dark_out.as_str()?;
    assert!(dark_svg.contains("mark-cloud-dark"));
    assert!(!dark_svg.contains("mark-cloud-light"));
    assert!(dark_svg.contains("mark-vpc-dark"));
    assert!(!dark_svg.contains("mark-vpc\""));
    Ok(())
}

#[test]
fn actor_and_external_system_emit_pure_svg_vector_glyphs_while_unknown_service_keeps_badge(
) -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u1_actor_external_glyphs", title: "Actor and ExternalSystem Glyphs" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - id: "human_reviewer"
          kind: "actor"
          label: "Human Reviewer"
        - id: "test_caller"
          kind: "actor"
          label: "Test Caller"
          subtitle: "Developer / script"
        - id: "reviewer_ext"
          kind: "external_system"
          label: "Human Reviewer"
        - id: "github_repo"
          kind: "external_system"
          label: "GitHub Repository"
          subtitle: "Branch + Pull Request"
        - id: "partner_api"
          kind: "external_system"
          label: "Partner API"
        - id: "unknown_aws"
          kind: "service"
          label: "Custom AWS Service"
      edges:
        - { id: "e_0", from: "test_caller", to: "unknown_aws" }
        - { id: "e_1", from: "human_reviewer", to: "github_repo" }
        - { id: "e_2", from: "github_repo", to: "unknown_aws" }
        - { id: "e_3", from: "unknown_aws", to: "partner_api" }
        - { id: "e_4", from: "github_repo", to: "reviewer_ext" }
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

    for preset in [
        ThemePreset::AwsOfficial,
        ThemePreset::MinimalBw,
        ThemePreset::Dark,
    ] {
        let out = export_svg(
            &doc,
            &layout,
            &registry,
            &MemoryAssets::empty(),
            &SvgExportOptions {
                theme: preset,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                include_trace_attributes: true,
            },
        )?;
        let svg = out.as_str()?;
        assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));
        assert_eq!(out.provenance.icons_embedded, 0);
        assert_eq!(out.provenance.icons_fallback, 6);
        assert!(out.has_warning("EXPORT_ICON_FALLBACK_USED"));
        assert!(out.has_warning("EXPORT_ICON_FALLBACK_SUMMARY"));

        for uid in ["human_reviewer", "test_caller", "reviewer_ext"] {
            let actor_g = extract_group_by_id(svg, "node", uid)?;
            assert!(
                actor_g.contains("data-p2a-glyph=\"actor\""),
                "{uid} should render actor/user glyph"
            );
            assert!(actor_g.contains("<path") && actor_g.contains("<circle"));
            assert!(!actor_g.contains(">HR</text>") && !actor_g.contains(">TC</text>"));
        }

        let code_g = extract_group_by_id(svg, "node", "github_repo")?;
        assert!(code_g.contains("data-p2a-glyph=\"code\""));
        assert!(code_g.contains("<rect") && code_g.contains("M 17 17 L 10 24 L 17 31"));
        assert!(!code_g.contains(">GR</text>"));

        let ext_g = extract_group_by_id(svg, "node", "partner_api")?;
        assert!(ext_g.contains("data-p2a-glyph=\"external_system\""));
        assert!(
            ext_g.contains("<rect")
                && ext_g.contains("<circle")
                && ext_g.contains("M 21 16.5 H 34")
        );
        assert!(!ext_g.contains(">PA</text>"));

        let svc_g = extract_group_by_id(svg, "node", "unknown_aws")?;
        assert!(!svc_g.contains("data-p2a-glyph"));
        assert!(svc_g.contains("<circle") && svc_g.contains(">CAS</text>"));
    }

    // When an explicit SVG asset IS provided for an Actor, the symbol overrides the fallback glyph.
    let golden_doc = parse_yaml(GOLDEN_AWS)?;
    let golden_layout = layout_page(
        &golden_doc,
        &golden_doc.pages[0].id,
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let with_users =
        MemoryAssets::empty().with_svg("icons/resources/general-icons/users.svg", LAMBDA_SVG);
    let golden_out = export_svg(
        &golden_doc,
        &golden_layout,
        &registry,
        &with_users,
        &SvgExportOptions::default(),
    )?;
    let golden_svg = golden_out.as_str()?;
    let users_g = extract_group_by_id(golden_svg, "node", "users")?;
    assert!(users_g.contains("<use href=\"#sym-"));
    assert!(!users_g.contains("data-p2a-glyph"));
    Ok(())
}

#[test]
fn semantic_fallback_glyphs_respect_word_boundaries_precedence_and_aws_service_badge() -> TestResult
{
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "semantic_fallback_edge_cases", title: "Semantic Fallback Edge Cases" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - id: "code_reviewer"
          kind: "external_system"
          label: "Code Reviewer"
        - id: "source_code"
          kind: "external_system"
          label: "Source Code"
        - id: "terraform_cloud"
          kind: "external_system"
          label: "Terraform Cloud"
        - id: "error_report"
          kind: "external_system"
          label: "Error Report"
        - id: "digital_twin"
          kind: "external_system"
          label: "Digital Twin"
        - id: "codecommit"
          kind: "service"
          label: "AWS CodeCommit"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:developer-tools:aws-codecommit"
            kind: "service"
            slug: "aws-codecommit"
            asset: "icons/services/developer-tools/aws-codecommit.svg"
        - id: "client_vpn"
          kind: "service"
          label: "AWS Client VPN"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:networking-content-delivery:aws-client-vpn"
            kind: "service"
            slug: "aws-client-vpn"
            asset: "icons/services/networking-content-delivery/aws-client-vpn.svg"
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
    let out = export_svg(
        &doc,
        &layout,
        &registry,
        &MemoryAssets::empty(),
        &SvgExportOptions::default(),
    )?;
    let svg = out.as_str()?;
    assert!(!svg.to_ascii_lowercase().contains("<foreignobject"));

    assert!(extract_group_by_id(svg, "node", "code_reviewer")?.contains("data-p2a-glyph=\"actor\""));
    assert!(extract_group_by_id(svg, "node", "source_code")?.contains("data-p2a-glyph=\"code\""));
    assert!(
        extract_group_by_id(svg, "node", "terraform_cloud")?.contains("data-p2a-glyph=\"code\"")
    );
    assert!(extract_group_by_id(svg, "node", "error_report")?
        .contains("data-p2a-glyph=\"external_system\""));
    assert!(extract_group_by_id(svg, "node", "digital_twin")?
        .contains("data-p2a-glyph=\"external_system\""));
    let cc_g = extract_group_by_id(svg, "node", "codecommit")?;
    assert!(!cc_g.contains("data-p2a-glyph"));
    assert!(cc_g.contains("<circle") && cc_g.contains(">AC</text>"));
    let vpn_g = extract_group_by_id(svg, "node", "client_vpn")?;
    assert!(!vpn_g.contains("data-p2a-glyph"));
    assert!(vpn_g.contains("<circle") && vpn_g.contains("</text>"));
    Ok(())
}
