//! SVG node rendering: icons/badges, labels, and subtitles.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::{CatalogRegistry, FallbackIconRole};
use p2a_layout::{IntRect, LayoutResult};
use p2a_schema::layout::LabelPosition;
use p2a_schema::Node;

use crate::svg::sanitize::escape_attr;
use crate::IconAssetProvider;

use super::defs::{render_icon, resolve_icon, FallbackIconKind, IconRequest};
use super::{render_lines, Ctx, TextBlock};

fn fallback_kind_for_node(sem: &Node, registry: &CatalogRegistry) -> FallbackIconKind {
    match registry.classify_node_fallback_role(sem) {
        FallbackIconRole::Badge => FallbackIconKind::Badge,
        FallbackIconRole::Actor => FallbackIconKind::Actor,
        FallbackIconRole::Code => FallbackIconKind::Code,
        FallbackIconRole::ExternalSystem => FallbackIconKind::ExternalSystem,
    }
}

/// Computes the label anchor `(x, start_y, centered)` for a node label placement.
fn label_anchor(rect: IntRect, position: LabelPosition) -> (i32, i32, bool) {
    match position {
        LabelPosition::Bottom | LabelPosition::Top => (rect.x + rect.w / 2, rect.y + 12, true),
        LabelPosition::Right | LabelPosition::Left => (rect.x, rect.y + 12, false),
    }
}

/// Renders all nodes with icons, labels, and subtitles.
pub(super) fn render_nodes(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    layout: &LayoutResult,
    nodes_by_id: &BTreeMap<&str, &Node>,
    registry: &CatalogRegistry,
) -> String {
    let mut out = String::new();
    for (nid, ng) in &layout.nodes {
        let Some(sem) = nodes_by_id.get(nid.as_str()) else {
            continue;
        };
        let entry_id = sem.catalog_ref.as_ref().map(|c| c.entry_id.clone());
        let catalog_entry = entry_id.as_deref().and_then(|id| registry.get(id));
        let aka = catalog_entry.and_then(|e| e.aka.clone());
        let asset_path = sem
            .icon_ref
            .as_ref()
            .and_then(|i| i.asset.clone())
            .or_else(|| sem.catalog_ref.as_ref().and_then(|c| c.asset.clone()))
            .or_else(|| catalog_entry.map(|e| e.asset.clone()));

        let trace = if ctx.options.include_trace_attributes {
            match &entry_id {
                Some(eid) => format!(
                    " data-p2a-id=\"{}\" data-p2a-kind=\"node\" data-p2a-entry-id=\"{}\"",
                    escape_attr(nid),
                    escape_attr(eid)
                ),
                None => format!(
                    " data-p2a-id=\"{}\" data-p2a-kind=\"node\"",
                    escape_attr(nid)
                ),
            }
        } else {
            String::new()
        };

        let fallback = fallback_kind_for_node(sem, registry);
        let icon = resolve_icon(
            ctx,
            assets,
            &IconRequest {
                element_id: nid,
                label: &sem.label,
                asset_path: asset_path.as_deref(),
                aka: aka.as_deref(),
                fallback,
            },
        );

        let _ = write!(out, "<g{trace}>");
        out.push_str(&render_icon(ctx, &icon, ng.body_rect));

        if !ng.label_lines.is_empty() {
            let (cx, sy, centered) = label_anchor(ng.label_rect, ng.label_position);
            out.push_str(&render_lines(
                &ng.label_lines,
                &TextBlock {
                    x: cx,
                    start_y: sy,
                    line_height: 14,
                    font_size: 11,
                    fill: &ctx.theme.node_label,
                    weight: "500",
                    centered,
                },
            ));
        }
        if !ng.subtitle_lines.is_empty() {
            let (cx, sy, centered) = label_anchor(ng.label_rect, ng.label_position);
            let offset = 13 * ng.label_lines.len() as i32;
            out.push_str(&render_lines(
                &ng.subtitle_lines,
                &TextBlock {
                    x: cx,
                    start_y: sy + offset,
                    line_height: 13,
                    font_size: 10,
                    fill: &ctx.theme.node_subtitle,
                    weight: "400",
                    centered,
                },
            ));
        }
        out.push_str("</g>");
    }
    out
}
