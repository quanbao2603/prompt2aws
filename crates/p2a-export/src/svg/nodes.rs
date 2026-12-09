//! SVG node rendering: icons/badges, labels, and subtitles.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{IntRect, LayoutResult};
use p2a_schema::layout::LabelPosition;
use p2a_schema::{Node, NodeKind};

use crate::svg_sanitize::escape_attr;
use crate::IconAssetProvider;

use super::defs::{render_icon, resolve_icon, FallbackIconKind, IconRequest};
use super::{render_lines, Ctx, TextBlock};

const REPO_TOKENS: &[&str] = &[
    "github",
    "gitlab",
    "git",
    "repo",
    "repos",
    "repository",
    "repositories",
    "bitbucket",
    "terraform",
    "vcs",
];
const CODE_TOKENS: &[&str] = &["code"];
const USER_TOKENS: &[&str] = &[
    "human",
    "humans",
    "reviewer",
    "reviewers",
    "user",
    "users",
    "caller",
    "callers",
    "developer",
    "developers",
    "operator",
    "operators",
    "admin",
    "admins",
    "client",
    "clients",
];

fn has_any_token(text: &str, tokens: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|word| tokens.iter().any(|tok| word.eq_ignore_ascii_case(tok)))
}

fn is_aws_prefixed_slug(slug: &str) -> bool {
    let low = slug.to_ascii_lowercase();
    low.starts_with("aws-")
        || low.starts_with("aws_")
        || low.starts_with("amazon-")
        || low.starts_with("amazon_")
}

fn classify_node_fallback(sem: &Node) -> FallbackIconKind {
    let slug = sem
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.as_str())
        .or_else(|| sem.icon_ref.as_ref().map(|i| i.icon_id.as_str()))
        .unwrap_or_else(|| sem.kind.as_str());
    let icon_ns = sem
        .icon_ref
        .as_ref()
        .map(|i| i.namespace.as_str())
        .unwrap_or("");
    let is_actor_kind = matches!(sem.kind, NodeKind::Actor | NodeKind::TrafficSource);
    let is_aws_service = !is_actor_kind
        && matches!(
            sem.kind,
            NodeKind::Service | NodeKind::Resource | NodeKind::Database | NodeKind::Queue
        )
        && (sem
            .catalog_ref
            .as_ref()
            .is_some_and(|c| c.catalog_id == "aws-icons")
            || is_aws_prefixed_slug(slug));

    if is_aws_service {
        return FallbackIconKind::Badge;
    }

    if has_any_token(slug, REPO_TOKENS)
        || has_any_token(icon_ns, REPO_TOKENS)
        || has_any_token(&sem.label, REPO_TOKENS)
    {
        return FallbackIconKind::Code;
    }
    if is_actor_kind {
        return FallbackIconKind::Actor;
    }

    let sub = sem.subtitle.as_deref().unwrap_or("");
    if has_any_token(slug, USER_TOKENS)
        || has_any_token(icon_ns, USER_TOKENS)
        || has_any_token(&sem.label, USER_TOKENS)
        || has_any_token(sub, USER_TOKENS)
    {
        return FallbackIconKind::Actor;
    }
    if has_any_token(sub, REPO_TOKENS)
        || has_any_token(slug, CODE_TOKENS)
        || has_any_token(icon_ns, CODE_TOKENS)
        || has_any_token(&sem.label, CODE_TOKENS)
        || has_any_token(sub, CODE_TOKENS)
    {
        return FallbackIconKind::Code;
    }

    match sem.kind {
        NodeKind::ExternalSystem => FallbackIconKind::ExternalSystem,
        _ => FallbackIconKind::Badge,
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

        let fallback = classify_node_fallback(sem);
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
