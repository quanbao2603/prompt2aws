//! SVG container frame and annotation callout rendering.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_layout::LayoutResult;
use p2a_schema::Container;

use crate::svg_sanitize::{escape_attr, escape_text};
use crate::theme::Theme;
use crate::IconAssetProvider;

use super::defs::{render_icon, resolve_icon};
use super::{render_lines, Ctx, SvgExportOptions, TextBlock};

/// Renders all containers, outermost first so nested frames layer correctly.
pub(super) fn render_containers(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    layout: &LayoutResult,
    containers_by_id: &BTreeMap<&str, &Container>,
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
            let icon = resolve_icon(
                ctx,
                assets,
                &cg.id,
                &sem.label,
                sem.icon_ref.as_ref().and_then(|i| i.asset.as_deref()),
                None,
            );
            if let Some(icon_rect) = cg.icon_rect {
                out.push_str(&render_icon(ctx, &icon, icon_rect));
            }
            let title_x = cg.header_rect.x;
            let title_y = cg.header_rect.y + cg.header_rect.h * 3 / 4;
            let _ = write!(
                out,
                "<text x=\"{title_x}\" y=\"{title_y}\" font-family=\"sans-serif\" font-size=\"12\" \
                 font-weight=\"600\" fill=\"{}\">{}</text>",
                style.text,
                escape_text(&sem.label)
            );
            if let Some(subtitle) = &sem.subtitle {
                let y = title_y + 13;
                let _ = write!(
                    out,
                    "<text x=\"{title_x}\" y=\"{y}\" font-family=\"sans-serif\" font-size=\"10\" \
                     fill=\"{}\">{}</text>",
                    ctx.theme.node_subtitle,
                    escape_text(subtitle)
                );
            }
        }
        out.push_str("</g>");
    }
    out
}

/// Renders all annotations.
pub(super) fn render_annotations(
    layout: &LayoutResult,
    theme: &Theme,
    options: &SvgExportOptions,
) -> String {
    let mut out = String::new();
    for (aid, ag) in &layout.annotations {
        let trace = if options.include_trace_attributes {
            format!(
                " data-p2a-id=\"{}\" data-p2a-kind=\"annotation\"",
                escape_attr(aid)
            )
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "<g{trace}><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"4\" fill=\"{}\" \
             stroke=\"{}\" stroke-width=\"1\"/>",
            ag.rect.x,
            ag.rect.y,
            ag.rect.w,
            ag.rect.h,
            theme.annotation_fill,
            theme.annotation_stroke
        );
        out.push_str(&render_lines(
            &ag.lines,
            &TextBlock {
                x: ag.rect.x + ag.rect.w / 2,
                start_y: ag.rect.y + 14,
                line_height: 13,
                font_size: 10,
                fill: &theme.annotation_text,
                weight: "400",
                centered: true,
            },
        ));
        out.push_str("</g>");
    }
    out
}
