//! SVG `<defs>` (markers & sanitized icon `<symbol>`s) and fallback badge rendering.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_layout::IntRect;

use crate::error::export_error_codes;
use crate::style::theme::Theme;
use crate::svg::sanitize::{escape_text, sanitize_icon_to_symbol};
use crate::IconAssetProvider;

use super::Ctx;

/// Resolved icon drawing strategy for one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IconDraw {
    Symbol { namespace: String },
    Badge { initials: String },
    ActorGlyph,
    CodeGlyph,
    ExternalSystemGlyph,
}

/// Fallback rendering style when no SVG icon asset is embedded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FallbackIconKind {
    Badge,
    Actor,
    Code,
    ExternalSystem,
}

/// Parameters required to resolve and sanitize an element's icon.
#[derive(Debug, Clone, Copy)]
pub(super) struct IconRequest<'a> {
    pub element_id: &'a str,
    pub label: &'a str,
    pub asset_path: Option<&'a str>,
    pub aka: Option<&'a str>,
    pub fallback: FallbackIconKind,
}

/// Deterministic 8-hex-digit namespace token derived from a stable input.
fn namespace_token(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.as_bytes());
    hex::encode(&digest[..4])
}

/// Deterministic fallback initials when no icon asset is available.
fn initials_for(label: &str, aka: Option<&str>) -> String {
    if let Some(aka) = aka.filter(|a| !a.trim().is_empty()) {
        return aka.trim().to_ascii_uppercase().chars().take(3).collect();
    }
    let words: Vec<&str> = label
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '/')
        .filter(|w| !w.is_empty())
        .collect();
    match words.len() {
        0 => "?".to_string(),
        1 => words[0]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase(),
        _ => words
            .iter()
            .take(3)
            .filter_map(|w| w.chars().next())
            .collect::<String>()
            .to_ascii_uppercase(),
    }
}

fn fallback_draw(req: &IconRequest<'_>) -> IconDraw {
    match req.fallback {
        FallbackIconKind::Badge => IconDraw::Badge {
            initials: initials_for(req.label, req.aka),
        },
        FallbackIconKind::Actor => IconDraw::ActorGlyph,
        FallbackIconKind::Code => IconDraw::CodeGlyph,
        FallbackIconKind::ExternalSystem => IconDraw::ExternalSystemGlyph,
    }
}

/// Resolves the icon drawing strategy for a semantic element.
pub(super) fn resolve_icon(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    req: &IconRequest<'_>,
) -> IconDraw {
    let element_id = req.element_id;
    let Some(path) = req.asset_path else {
        ctx.icons_fallback += 1;
        ctx.warn(
            export_error_codes::ICON_FALLBACK_USED,
            Some(element_id),
            format!("no icon asset path for '{element_id}'; rendered fallback badge"),
        );
        return fallback_draw(req);
    };

    let Some(bytes) = assets.load_svg_bytes(path) else {
        ctx.icons_fallback += 1;
        ctx.warn(
            export_error_codes::ICON_FALLBACK_USED,
            Some(element_id),
            format!("icon asset '{path}' unavailable; rendered fallback badge"),
        );
        return fallback_draw(req);
    };

    let raw = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            ctx.icons_fallback += 1;
            ctx.warn(
                export_error_codes::ICON_FALLBACK_USED,
                Some(element_id),
                format!("icon asset '{path}' is not valid UTF-8; rendered fallback badge"),
            );
            return fallback_draw(req);
        }
    };

    let namespace = namespace_token(path);
    match sanitize_icon_to_symbol(&raw, &namespace) {
        Ok(sanitized) => {
            ctx.icons_embedded += 1;
            ctx.symbols
                .insert(namespace.clone(), sanitized.symbol_markup);
            IconDraw::Symbol { namespace }
        }
        Err(err) => {
            ctx.icons_fallback += 1;
            ctx.lossy = true;
            ctx.warn(
                export_error_codes::ICON_ASSET_UNSAFE,
                Some(element_id),
                format!("icon '{path}' rejected ({err}); rendered fallback badge"),
            );
            fallback_draw(req)
        }
    }
}

fn icon_box_transform(rect: IntRect) -> String {
    let side = rect.w.min(rect.h).max(16);
    let ix = rect.x + (rect.w - side) / 2;
    let iy = rect.y + (rect.h - side) / 2;
    if side == 48 {
        format!("translate({ix},{iy})")
    } else {
        let scale = f64::from(side) / 48.0;
        format!("translate({ix},{iy}) scale({scale:.4})")
    }
}

/// Renders an icon (or fallback badge / vector glyph) into markup at the given rectangle.
pub(super) fn render_icon(ctx: &Ctx<'_>, icon: &IconDraw, rect: IntRect) -> String {
    let mut out = String::new();
    match icon {
        IconDraw::Symbol { namespace } => {
            let _ = write!(
                out,
                "<use href=\"#sym-{namespace}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>",
                rect.x, rect.y, rect.w, rect.h
            );
        }
        IconDraw::Badge { initials } => {
            let cx = rect.x + rect.w / 2;
            let cy = rect.y + rect.h / 2;
            let radius = (rect.w.min(rect.h) / 2).max(4);
            let font = (radius * 3 / 4).max(8);
            let _ = write!(
                out,
                "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{radius}\" fill=\"{}\" stroke=\"{}\" \
                 stroke-width=\"1\"/><text x=\"{cx}\" y=\"{}\" text-anchor=\"middle\" \
                 font-family=\"sans-serif\" font-size=\"{font}\" fill=\"{}\">{}</text>",
                ctx.theme.fallback_badge_fill,
                ctx.theme.node_body_stroke,
                cy + font / 3,
                ctx.theme.node_label,
                escape_text(initials)
            );
        }
        IconDraw::ActorGlyph => {
            let transform = icon_box_transform(rect);
            let glyph_attr = if ctx.options.include_trace_attributes {
                " data-p2a-glyph=\"actor\""
            } else {
                ""
            };
            let _ = write!(
                out,
                "<g transform=\"{transform}\"{glyph_attr}>\
                 <rect x=\"2\" y=\"2\" width=\"44\" height=\"44\" rx=\"10\" fill=\"{}\" \
                 stroke=\"{}\" stroke-width=\"1.6\"/>\
                 <circle cx=\"24\" cy=\"17\" r=\"5.5\" fill=\"{}\" stroke=\"{}\" \
                 stroke-width=\"2\"/>\
                 <path d=\"M 12 36 C 12 29 17.5 25.5 24 25.5 C 30.5 25.5 36 29 36 36 Z\" \
                 fill=\"{}\" stroke=\"{}\" stroke-width=\"2\" stroke-linejoin=\"round\"/>\
                 </g>",
                ctx.theme.node_body_fill,
                ctx.theme.actor_stroke,
                ctx.theme.fallback_badge_fill,
                ctx.theme.actor_stroke,
                ctx.theme.fallback_badge_fill,
                ctx.theme.actor_stroke,
            );
        }
        IconDraw::CodeGlyph => {
            let transform = icon_box_transform(rect);
            let glyph_attr = if ctx.options.include_trace_attributes {
                " data-p2a-glyph=\"code\""
            } else {
                ""
            };
            let _ = write!(
                out,
                "<g transform=\"{transform}\"{glyph_attr}>\
                 <rect x=\"2\" y=\"2\" width=\"44\" height=\"44\" rx=\"10\" fill=\"{}\" \
                 stroke=\"{}\" stroke-width=\"1.6\"/>\
                 <path d=\"M 17 17 L 10 24 L 17 31 M 31 17 L 38 24 L 31 31 M 26.5 14 L 21.5 34\" \
                 fill=\"none\" stroke=\"{}\" stroke-width=\"2.4\" stroke-linecap=\"round\" \
                 stroke-linejoin=\"round\"/>\
                 </g>",
                ctx.theme.node_body_fill, ctx.theme.actor_stroke, ctx.theme.actor_stroke,
            );
        }
        IconDraw::ExternalSystemGlyph => {
            let transform = icon_box_transform(rect);
            let glyph_attr = if ctx.options.include_trace_attributes {
                " data-p2a-glyph=\"external_system\""
            } else {
                ""
            };
            let _ = write!(
                out,
                "<g transform=\"{transform}\"{glyph_attr}>\
                 <rect x=\"2\" y=\"2\" width=\"44\" height=\"44\" rx=\"10\" fill=\"{}\" \
                 stroke=\"{}\" stroke-width=\"1.6\"/>\
                 <rect x=\"8\" y=\"11\" width=\"32\" height=\"11\" rx=\"2.5\" fill=\"{}\" \
                 stroke=\"{}\" stroke-width=\"1.8\"/>\
                 <rect x=\"8\" y=\"26\" width=\"32\" height=\"11\" rx=\"2.5\" fill=\"{}\" \
                 stroke=\"{}\" stroke-width=\"1.8\"/>\
                 <circle cx=\"14\" cy=\"16.5\" r=\"1.6\" fill=\"{}\"/>\
                 <circle cx=\"14\" cy=\"31.5\" r=\"1.6\" fill=\"{}\"/>\
                 <path d=\"M 21 16.5 H 34 M 21 31.5 H 34\" fill=\"none\" stroke=\"{}\" \
                 stroke-width=\"1.8\" stroke-linecap=\"round\"/>\
                 </g>",
                ctx.theme.node_body_fill,
                ctx.theme.actor_stroke,
                ctx.theme.fallback_badge_fill,
                ctx.theme.actor_stroke,
                ctx.theme.fallback_badge_fill,
                ctx.theme.actor_stroke,
                ctx.theme.actor_stroke,
                ctx.theme.actor_stroke,
                ctx.theme.actor_stroke,
            );
        }
    }
    out
}

/// Renders the `<defs>` block containing arrow markers and deduplicated icon symbols.
pub(super) fn render_defs(theme: &Theme, symbols: &BTreeMap<String, String>) -> String {
    let mut defs = String::from("<defs>");
    let _ = write!(
        defs,
        "<marker id=\"p2a-arrow\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" \
         markerHeight=\"7\" orient=\"auto-start-reverse\">\
         <path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"{}\"/></marker>\
         <marker id=\"p2a-arrow-start\" viewBox=\"0 0 10 10\" refX=\"1\" refY=\"5\" \
         markerWidth=\"7\" markerHeight=\"7\" orient=\"auto-start-reverse\">\
         <path d=\"M 10 0 L 0 5 L 10 10 z\" fill=\"{}\"/></marker>",
        theme.edge_stroke, theme.edge_stroke
    );
    for markup in symbols.values() {
        defs.push_str(markup);
    }
    defs.push_str("</defs>");
    defs
}
