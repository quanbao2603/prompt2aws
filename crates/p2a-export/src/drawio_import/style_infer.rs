//! Style-string parsing and canonical kind / catalog / ID inference for Draw.io cells.

use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::{AnnotationKind, ContainerKind, NodeKind};

/// Control-flow markers embedded in an mxCell, used when mapping to canonical kinds.
const KIND_MARKERS: &[(&str, &str)] = &[
    ("private_subnet", "private_subnet"),
    ("public_subnet", "public_subnet"),
    ("aws_cloud", "aws_cloud"),
    ("aws_account", "aws_account"),
    ("region", "region"),
    ("vpc", "vpc"),
    ("availability_zone", "availability_zone"),
    ("security_group", "security_group"),
    ("auto_scaling_group", "auto_scaling_group"),
    ("component_group", "component_group"),
    ("on_premises", "on_premises"),
    ("external_zone", "external_zone"),
];

fn style_kv<'a>(style: &'a str, key: &str) -> Option<&'a str> {
    for part in style.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

pub(super) fn is_opaque_vertex_style(style: &str) -> bool {
    let lower = style.to_ascii_lowercase();
    lower.contains("shape=image") || lower.contains("shape=stencil")
}

pub(super) fn infer_edge_routing_style(style: &str) -> Option<EdgeRoutingStyle> {
    if let Some(explicit) = style_kv(style, "p2a_routing_style") {
        return match explicit.to_ascii_lowercase().as_str() {
            "orthogonal" => Some(EdgeRoutingStyle::Orthogonal),
            "smooth_step" => Some(EdgeRoutingStyle::SmoothStep),
            "bezier" => Some(EdgeRoutingStyle::Bezier),
            "straight" => Some(EdgeRoutingStyle::Straight),
            _ => None,
        };
    }
    if style_kv(style, "curved") == Some("1") {
        Some(EdgeRoutingStyle::Bezier)
    } else if style_kv(style, "edgeStyle").is_some_and(|v| v.eq_ignore_ascii_case("none")) {
        Some(EdgeRoutingStyle::Straight)
    } else if style_kv(style, "rounded") == Some("1") {
        Some(EdgeRoutingStyle::SmoothStep)
    } else {
        None
    }
}

pub(super) fn infer_annotation_kind(style: &str) -> Option<AnnotationKind> {
    if let Some(explicit) = style_kv(style, "p2a_annotation_kind") {
        return match explicit.to_ascii_lowercase().as_str() {
            "note" => Some(AnnotationKind::Note),
            "callout" => Some(AnnotationKind::Callout),
            "legend" => Some(AnnotationKind::Legend),
            _ => None,
        };
    }
    if style_kv(style, "p2a_kind").is_none()
        && style_kv(style, "p2a_entry_id").is_none()
        && style_kv(style, "p2a_node_kind").is_none()
        && style_kv(style, "container") != Some("1")
        && style_kv(style, "shape").is_some_and(|s| s.eq_ignore_ascii_case("note"))
    {
        return Some(AnnotationKind::Note);
    }
    None
}

pub(super) fn infer_annotation_attach_to(style: &str) -> Option<String> {
    style_kv(style, "p2a_attach_to").map(str::to_string)
}

/// Infers a `ContainerKind` from a Draw.io style string, if it looks like a group frame.
pub(super) fn infer_container_kind(style: &str, value: &str) -> Option<ContainerKind> {
    if let Some(explicit) = style_kv(style, "p2a_kind") {
        return Some(ContainerKind::from_wire_str(explicit));
    }
    let lower_style = style.to_ascii_lowercase();
    if lower_style.contains("container=1") || lower_style.contains("fillcolor=none") {
        let haystack = format!("{} {}", lower_style, value.to_ascii_lowercase());
        for (marker, _) in KIND_MARKERS {
            if haystack.contains(marker) {
                return Some(ContainerKind::from_wire_str(marker));
            }
        }
        return Some(ContainerKind::ComponentGroup);
    }
    None
}

/// Infers a `NodeKind` from a Draw.io style string, preferring explicit `p2a_node_kind`.
pub(super) fn infer_node_kind(style: &str) -> NodeKind {
    if let Some(explicit) = style_kv(style, "p2a_node_kind") {
        return NodeKind::from_wire_str(explicit);
    }
    let s = style.to_ascii_lowercase();
    if s.contains("cylinder") || s.contains("database") || s.contains("rds") {
        NodeKind::Database
    } else if s.contains("queue") || s.contains("sqs") {
        NodeKind::Queue
    } else if s.contains("ellipse") || s.contains("actor") || s.contains("user") {
        NodeKind::Actor
    } else {
        NodeKind::Service
    }
}

/// Reconstructs a `CatalogRef` when `p2a_entry_id` was embedded by `DrawioExporter`.
pub(super) fn infer_catalog_ref(style: &str) -> Option<p2a_schema::CatalogRef> {
    let entry_id = style_kv(style, "p2a_entry_id")?;
    let raw_catalog_id = style_kv(style, "p2a_catalog_id").unwrap_or(p2a_schema::AWS_CATALOG_ID);
    let catalog_id = if p2a_schema::is_aws_catalog_id(raw_catalog_id) {
        p2a_schema::AWS_CATALOG_ID.to_string()
    } else {
        raw_catalog_id.to_string()
    };
    let parts: Vec<&str> = entry_id.split(':').collect();
    let (kind, category, slug) = match parts.as_slice() {
        [kind_str, cat, slug_str, ..] => (
            parse_entry_kind(kind_str),
            Some((*cat).to_string()),
            (*slug_str).to_string(),
        ),
        [kind_str, slug_str] => (parse_entry_kind(kind_str), None, (*slug_str).to_string()),
        _ => (
            p2a_schema::CatalogEntryKind::Service,
            None,
            entry_id.to_string(),
        ),
    };
    Some(p2a_schema::CatalogRef {
        catalog_id,
        entry_id: entry_id.to_string(),
        kind,
        category,
        slug,
        asset: None,
        service_entry_id: None,
        aliases: Vec::new(),
        catalog_content_hash: None,
    })
}

fn parse_entry_kind(kind_str: &str) -> p2a_schema::CatalogEntryKind {
    match kind_str {
        "category" => p2a_schema::CatalogEntryKind::Category,
        "resource" => p2a_schema::CatalogEntryKind::Resource,
        "group" => p2a_schema::CatalogEntryKind::Group,
        _ => p2a_schema::CatalogEntryKind::Service,
    }
}

/// Converts an imported Draw.io element id into a stable canonical id.
pub(super) fn canonical_id(raw: &str) -> String {
    let trimmed = raw.trim_start_matches("c-");
    let mut out = String::with_capacity(trimmed.len().max(1));
    for (idx, ch) in trimmed.chars().enumerate() {
        let ok = ch.is_ascii_alphanumeric() || ch == '_' || ch == '-';
        if idx == 0 {
            out.push(if ch.is_ascii_alphabetic() { ch } else { 'n' });
        } else {
            out.push(if ok { ch } else { '_' });
        }
    }
    if out.is_empty() {
        out.push_str("imported");
    }
    out.truncate(64);
    out
}
