//! SVG container frame and annotation callout rendering.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::layout::ThemePreset;
use p2a_schema::{AnnotationKind, Container, ContainerKind};

use crate::svg_sanitize::{escape_attr, escape_text};
use crate::theme::Theme;
use crate::IconAssetProvider;

use super::defs::{render_icon, resolve_icon, FallbackIconKind, IconRequest};
use super::{render_lines, Ctx, SvgExportOptions, TextBlock};

fn push_unique_candidate(out: &mut Vec<String>, path: impl Into<String>) {
    let candidate = path.into();
    if !candidate.is_empty() && !out.contains(&candidate) {
        out.push(candidate);
    }
}

fn theme_group_asset(entry: &CatalogIconEntry, preset: ThemePreset) -> &str {
    match preset {
        ThemePreset::Dark => entry.asset_dark.as_deref().unwrap_or(&entry.asset),
        ThemePreset::AwsOfficial | ThemePreset::MinimalBw => &entry.asset,
    }
}

fn builtin_group_spec(kind: &ContainerKind) -> Option<(&'static str, &'static str)> {
    match kind {
        ContainerKind::AwsAccount => Some(("group:aws-account", "icons/groups/aws-account.svg")),
        ContainerKind::Region => Some(("group:region", "icons/groups/region.svg")),
        ContainerKind::Vpc => Some((
            "group:virtual-private-cloud-vpc",
            "icons/groups/virtual-private-cloud-vpc.svg",
        )),
        ContainerKind::PublicSubnet => {
            Some(("group:public-subnet", "icons/groups/public-subnet.svg"))
        }
        ContainerKind::PrivateSubnet => {
            Some(("group:private-subnet", "icons/groups/private-subnet.svg"))
        }
        ContainerKind::AutoScalingGroup => Some((
            "group:auto-scaling-group",
            "icons/groups/auto-scaling-group.svg",
        )),
        _ => None,
    }
}

fn append_registry_group_entry(
    out: &mut Vec<String>,
    registry: &CatalogRegistry,
    entry_id: &str,
    preset: ThemePreset,
) {
    if let Some(entry) = registry.get(entry_id) {
        push_unique_candidate(out, theme_group_asset(entry, preset));
        if preset == ThemePreset::Dark {
            push_unique_candidate(out, &entry.asset);
        }
    }
}

fn resolve_builtin_group_candidates(
    kind: &ContainerKind,
    preset: ThemePreset,
    registry: &CatalogRegistry,
) -> Vec<String> {
    let mut out = Vec::new();
    let is_dark = preset == ThemePreset::Dark;
    match kind {
        ContainerKind::AwsCloud => {
            // Official AWS icon archive names the dark cloud logo (for light UI)
            // `aws-cloud-logo_dark.svg` and the white logo (for dark UI) `aws-cloud-logo.svg`.
            if let Some(entry) = registry.get("group:aws-cloud-logo") {
                let chosen = if is_dark {
                    entry.asset.as_str()
                } else {
                    entry.asset_dark.as_deref().unwrap_or(&entry.asset)
                };
                push_unique_candidate(&mut out, chosen);
            } else {
                let default_logo = if is_dark {
                    "icons/groups/aws-cloud-logo.svg"
                } else {
                    "icons/groups/aws-cloud-logo_dark.svg"
                };
                push_unique_candidate(&mut out, default_logo);
            }
            append_registry_group_entry(&mut out, registry, "group:aws-cloud", preset);
        }
        ContainerKind::OnPremises => {
            append_registry_group_entry(&mut out, registry, "group:corporate-data-center", preset);
            append_registry_group_entry(&mut out, registry, "group:on-premises", preset);
            push_unique_candidate(&mut out, "icons/groups/corporate-data-center.svg");
            push_unique_candidate(&mut out, "icons/groups/on-premises.svg");
        }
        _ => {
            if let Some((entry_id, default_asset)) = builtin_group_spec(kind) {
                append_registry_group_entry(&mut out, registry, entry_id, preset);
                push_unique_candidate(&mut out, default_asset);
            }
        }
    }
    out
}

fn resolve_container_asset_path(
    sem: &Container,
    preset: ThemePreset,
    registry: &CatalogRegistry,
    assets: &dyn IconAssetProvider,
) -> Option<String> {
    if let Some(icon_ref) = &sem.icon_ref {
        return icon_ref.asset.clone();
    }
    let candidates = resolve_builtin_group_candidates(&sem.kind, preset, registry);
    for path in &candidates {
        if assets.load_svg_bytes(path).is_some() {
            return Some(path.clone());
        }
    }
    candidates.into_iter().next()
}

/// Renders all containers, outermost first so nested frames layer correctly.
pub(super) fn render_containers(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    layout: &LayoutResult,
    containers_by_id: &BTreeMap<&str, &Container>,
    registry: &CatalogRegistry,
) -> String {
    let mut order: Vec<&String> = layout.containers.keys().collect();
    order.sort_by_key(|id| {
        let depth = layout
            .containers
            .get(*id)
            .map(|c| c.depth)
            .unwrap_or_default();
        (depth, (*id).clone())
    });

    let mut out = String::new();
    for cid in order {
        let Some(cg) = layout.containers.get(cid) else {
            continue;
        };
        let Some(sem) = containers_by_id.get(cg.id.as_str()) else {
            continue;
        };
        let style = ctx.theme.kind_style(&sem.kind, sem.border_style);
        let dash_attr = match style.dash {
            Some(d) => format!(" stroke-dasharray=\"{d}\""),
            None => String::new(),
        };
        let trace = if ctx.options.include_trace_attributes {
            format!(
                " data-p2a-id=\"{}\" data-p2a-kind=\"container\" data-p2a-container-kind=\"{}\"",
                escape_attr(&cg.id),
                escape_attr(sem.kind.as_str())
            )
        } else {
            String::new()
        };

        let _ = write!(
            out,
            "<g{trace}><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"6\" ry=\"6\" \
             fill=\"{}\" fill-opacity=\"0.55\" stroke=\"{}\" stroke-width=\"1.6\"{dash_attr}/>",
            cg.outer_rect.x,
            cg.outer_rect.y,
            cg.outer_rect.w,
            cg.outer_rect.h,
            style.fill,
            style.stroke
        );

        if !cg.collapsed {
            if let Some(icon_rect) = cg.icon_rect {
                let asset_path =
                    resolve_container_asset_path(sem, ctx.theme.preset, registry, assets);
                let icon = resolve_icon(
                    ctx,
                    assets,
                    &IconRequest {
                        element_id: &cg.id,
                        label: &sem.label,
                        asset_path: asset_path.as_deref(),
                        aka: None,
                        fallback: FallbackIconKind::Badge,
                    },
                );
                out.push_str(&render_icon(ctx, &icon, icon_rect));
            }
            let title_x = cg.title_rect.x;
            let title_y = cg
                .header_rect
                .y
                .saturating_add((cg.header_rect.h.saturating_add(8)) / 2)
                .min(cg.header_rect.bottom().saturating_sub(3))
                .max(cg.header_rect.y);
            let _ = write!(
                out,
                "<text x=\"{title_x}\" y=\"{title_y}\" font-family=\"sans-serif\" font-size=\"12\" \
                 font-weight=\"600\" fill=\"{}\">{}",
                style.text,
                escape_text(&sem.label)
            );
            if let Some(subtitle) = sem
                .subtitle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let _ = write!(
                    out,
                    "<tspan dx=\"4\" font-size=\"10\" font-weight=\"400\" fill=\"{}\">({})</tspan>",
                    ctx.theme.node_subtitle,
                    escape_text(subtitle)
                );
            }
            out.push_str("</text>");
        }
        out.push_str("</g>");
    }
    out
}

/// Renders all annotations (`Note`, `Callout`, `Legend`) purely with SVG shapes/text.
pub(super) fn render_annotations(
    layout: &LayoutResult,
    theme: &Theme,
    options: &SvgExportOptions,
) -> String {
    let mut out = String::new();
    for (aid, ag) in &layout.annotations {
        let kind_slug = match ag.kind {
            AnnotationKind::Note => "note",
            AnnotationKind::Callout => "callout",
            AnnotationKind::Legend => "legend",
        };
        let trace = if options.include_trace_attributes {
            format!(
                " data-p2a-id=\"{}\" data-p2a-kind=\"annotation\" data-p2a-annotation-kind=\"{kind_slug}\"",
                escape_attr(aid)
            )
        } else {
            String::new()
        };
        let colors = theme.annotation_kind_colors(ag.kind);
        let (x, y, w, h) = (ag.rect.x, ag.rect.y, ag.rect.w, ag.rect.h);
        let _ = write!(out, "<g{trace}>");
        match ag.kind {
            AnnotationKind::Note => {
                let fold = 10.min(w / 4).min(h / 4).max(4);
                let rx = x.saturating_add(w);
                let by = y.saturating_add(h);
                let _ = write!(
                    out,
                    "<path d=\"M {x} {y} H {} L {rx} {} V {by} H {x} Z\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\
                     <path d=\"M {} {y} V {} H {rx} Z\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\" stroke-linejoin=\"round\"/>",
                    rx - fold,
                    y + fold,
                    colors.fill,
                    colors.stroke,
                    rx - fold,
                    y + fold,
                    colors.header_or_fold,
                    colors.stroke
                );
                out.push_str(&render_lines(
                    &ag.lines,
                    &TextBlock {
                        x: x + w / 2,
                        start_y: y + 16,
                        line_height: 13,
                        font_size: 10,
                        fill: colors.body_text,
                        weight: "400",
                        centered: true,
                    },
                ));
            }
            AnnotationKind::Callout => {
                let _ = write!(
                    out,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"4\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\
                     <rect x=\"{x}\" y=\"{y}\" width=\"4\" height=\"{h}\" rx=\"2\" fill=\"{}\"/>\
                     <text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"9\" font-weight=\"700\" letter-spacing=\"0.5\" fill=\"{}\">CALLOUT</text>",
                    colors.fill,
                    colors.stroke,
                    colors.accent,
                    x + 12,
                    y + 14,
                    colors.header_text
                );
                out.push_str(&render_lines(
                    &ag.lines,
                    &TextBlock {
                        x: x + 12,
                        start_y: y + 29,
                        line_height: 14,
                        font_size: 10,
                        fill: colors.body_text,
                        weight: "400",
                        centered: false,
                    },
                ));
            }
            AnnotationKind::Legend => {
                let r_corner = 4.min(w / 4).min(h / 4).max(1);
                let header_h = 22.min(h);
                let rx = x.saturating_add(w);
                let _ = write!(
                    out,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{r_corner}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>\
                     <path d=\"M {} {y} H {} Q {rx} {y} {rx} {} V {} H {x} V {} Q {x} {y} {} {y} Z\" fill=\"{}\"/>\
                     <line x1=\"{x}\" y1=\"{}\" x2=\"{rx}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"0.75\"/>\
                     <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{r_corner}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1\"/>\
                     <text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"10\" font-weight=\"700\" letter-spacing=\"0.6\" fill=\"{}\">LEGEND</text>",
                    colors.fill,
                    colors.stroke,
                    x + r_corner,
                    rx - r_corner,
                    y + r_corner,
                    y + header_h,
                    y + r_corner,
                    x + r_corner,
                    colors.header_or_fold,
                    y + header_h,
                    y + header_h,
                    colors.stroke,
                    colors.stroke,
                    x + 10,
                    y + 15,
                    colors.header_text
                );
                out.push_str(&render_lines(
                    &ag.lines,
                    &TextBlock {
                        x: x + 10,
                        start_y: y + header_h + 15,
                        line_height: 14,
                        font_size: 10,
                        fill: colors.body_text,
                        weight: "400",
                        centered: false,
                    },
                ));
            }
        }
        out.push_str("</g>");
    }
    out
}
