//! Draw.io `mxfile` importer with XXE / deflate-bomb defenses.
//!
//! Supports both `plain_xml` and `deflate_base64` payloads. Every cell that cannot be
//! mapped back to canonical topology is preserved verbatim in
//! `projections.drawio.opaque_cells`, accompanied by a `ProjectionWarning`. Importing
//! never overwrites an open document: the result is always a preview.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use base64::Engine as _;
use p2a_schema::layout::{EdgeLayoutOverride, LayoutOverrides, Point2D};
use p2a_schema::projection::{
    DrawioCompression, DrawioProjection, ExportFidelity, OpaqueCell, ProjectionWarning,
};
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, Node, NodeKind, Severity, Topology,
};
use sha2::{Digest, Sha256};

use crate::error::{export_error_codes, ExportError};
use crate::report::{ExportWarning, ImportOutput, ImportSummary};

/// Hard input-size ceilings (AGENTS.md Â§12 / phase-3 Â§3.3).
pub const MAX_DRAWIO_INPUT_BYTES: usize = 20 * 1024 * 1024;
/// Maximum expanded size for `deflate_base64` payloads (zip-bomb defense).
pub const MAX_DRAWIO_INFLATED_BYTES: usize = 32 * 1024 * 1024;

/// Options controlling Draw.io import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawioImportOptions {
    /// Document id assigned to the produced document.
    pub document_id: String,
    /// Page name assigned to the produced document.
    pub page_name: String,
}

impl Default for DrawioImportOptions {
    fn default() -> Self {
        Self {
            document_id: "imported-drawio".to_string(),
            page_name: "Page-1".to_string(),
        }
    }
}

/// Rejects DOCTYPE/ENTITY declarations before any parsing (XXE defense).
fn reject_doctype(xml: &str) -> Result<(), ExportError> {
    let lower = xml.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err(ExportError::XmlDoctypeForbidden);
    }
    Ok(())
}

/// Inflates a `deflate_base64` payload with a hard output ceiling.
fn inflate_bounded(encoded: &str) -> Result<String, ExportError> {
    let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|err| ExportError::DecodeFailed {
            reason: format!("invalid base64 payload: {err}"),
        })?;

    let mut decoder = flate2::read::DeflateDecoder::new(compressed.as_slice());
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = decoder
            .read(&mut chunk)
            .map_err(|err| ExportError::DecodeFailed {
                reason: format!("deflate decode failed: {err}"),
            })?;
        if read == 0 {
            break;
        }
        if out.len() + read > MAX_DRAWIO_INFLATED_BYTES {
            return Err(ExportError::DeflateBomb {
                max_bytes: MAX_DRAWIO_INFLATED_BYTES,
            });
        }
        out.extend_from_slice(&chunk[..read]);
    }

    let decoded_str = String::from_utf8(out).map_err(|_| ExportError::DecodeFailed {
        reason: "inflated payload is not valid UTF-8".to_string(),
    })?;
    // Real app.diagrams.net compressed payloads are raw-deflated URI-encoded XML (`%3CmxGraphModel...`).
    if decoded_str.trim_start().starts_with("%3C") || decoded_str.trim_start().starts_with("%3c") {
        percent_decode_bounded(&decoded_str, MAX_DRAWIO_INFLATED_BYTES)
    } else {
        Ok(decoded_str)
    }
}

fn percent_decode_bounded(input: &str, max_bytes: usize) -> Result<String, ExportError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_nibble(bytes[i + 1]);
            let lo = hex_nibble(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
        if out.len() > max_bytes {
            return Err(ExportError::DeflateBomb { max_bytes });
        }
    }
    String::from_utf8(out).map_err(|_| ExportError::DecodeFailed {
        reason: "URL-decoded Draw.io payload is not valid UTF-8".to_string(),
    })
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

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

/// Detects the `<mxfile>` payload encoding and returns the inner `mxGraphModel` XML.
fn extract_graph_model(raw: &str) -> Result<(String, DrawioCompression), ExportError> {
    reject_doctype(raw)?;

    let diagram_open = raw
        .find("<diagram")
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "missing <diagram> element".to_string(),
        })?;
    let open_end = raw[diagram_open..]
        .find('>')
        .map(|i| i + diagram_open + 1)
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "unterminated <diagram> tag".to_string(),
        })?;
    let diagram_close = raw
        .rfind("</diagram>")
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "missing </diagram>".to_string(),
        })?;
    if diagram_close < open_end {
        return Err(ExportError::XmlMalformed {
            reason: "</diagram> appears before <diagram>".to_string(),
        });
    }

    let inner = raw[open_end..diagram_close].trim();

    if inner.starts_with("<mxGraphModel") {
        reject_doctype(inner)?;
        return Ok((inner.to_string(), DrawioCompression::PlainXml));
    }

    if inner.is_empty() {
        return Err(ExportError::XmlMalformed {
            reason: "<diagram> has no payload".to_string(),
        });
    }

    // Otherwise treat the body as a deflate+base64 compressed graph model.
    let inflated = inflate_bounded(inner)?;
    reject_doctype(&inflated)?;
    Ok((inflated, DrawioCompression::DeflateBase64))
}

/// Reads one attribute value from an XML open tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let idx = tag.find(&needle)?;
    let after = &tag[idx + needle.len()..];
    let end = after.find('"')?;
    Some(&after[..end])
}

/// Unescapes the five predefined XML entities plus numeric character references.
fn unescape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            other => {
                let decoded = other
                    .strip_prefix("#x")
                    .or_else(|| other.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| {
                        other
                            .strip_prefix('#')
                            .and_then(|dec| dec.parse::<u32>().ok())
                    })
                    .and_then(char::from_u32);
                match decoded {
                    Some(ch) => out.push(ch),
                    None => {
                        out.push_str(after);
                        return out;
                    }
                }
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// One parsed `<mxCell>` occurrence with its tag attributes and geometry.
struct RawCell {
    id: String,
    parent: Option<String>,
    value: String,
    style: String,
    vertex: bool,
    edge: bool,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    source: Option<String>,
    target: Option<String>,
    waypoints: Vec<Point2D>,
    raw_xml: String,
}

fn parse_waypoints(body: &str) -> Vec<Point2D> {
    let mut pts = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = body[cursor..].find("<mxPoint") {
        let start = cursor + rel;
        let Some(end_rel) = body[start..].find('>') else {
            break;
        };
        let tag = &body[start..start + end_rel + 1];
        if let (Some(xs), Some(ys)) = (attr(tag, "x"), attr(tag, "y")) {
            if let (Ok(x), Ok(y)) = (xs.parse::<f64>(), ys.parse::<f64>()) {
                if x.is_finite() && y.is_finite() {
                    pts.push(Point2D { x, y });
                }
            }
        }
        cursor = start + end_rel + 1;
    }
    pts
}

/// Splits `<mxCell .../>` and `<mxCell ...>...</mxCell>` occurrences out of a graph model.
fn parse_cells(graph: &str) -> Vec<RawCell> {
    let mut cells = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel) = graph[cursor..].find("<mxCell") {
        let start = cursor + rel;
        let Some(close_rel) = graph[start..].find('>') else {
            break;
        };
        let tag_end = start + close_rel + 1;
        let open_tag = &graph[start..tag_end];
        let self_closing = open_tag.ends_with("/>");

        let (body, next) = if self_closing {
            (String::new(), tag_end)
        } else {
            match graph[tag_end..].find("</mxCell>") {
                Some(inner_rel) => {
                    let inner_end = tag_end + inner_rel;
                    (
                        graph[tag_end..inner_end].to_string(),
                        inner_end + "</mxCell>".len(),
                    )
                }
                None => (String::new(), tag_end),
            }
        };

        let mut raw_xml = String::new();
        raw_xml.push_str(open_tag);
        if !self_closing {
            raw_xml.push_str(&body);
            raw_xml.push_str("</mxCell>");
        }

        cells.push(RawCell {
            id: attr(open_tag, "id").unwrap_or_default().to_string(),
            parent: attr(open_tag, "parent").map(str::to_string),
            value: unescape_xml(attr(open_tag, "value").unwrap_or_default()),
            style: attr(open_tag, "style").unwrap_or_default().to_string(),
            vertex: attr(open_tag, "vertex") == Some("1"),
            edge: attr(open_tag, "edge") == Some("1"),
            x: attr(&body, "x")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0),
            y: attr(&body, "y")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0),
            w: attr(&body, "width")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0),
            h: attr(&body, "height")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0),
            source: attr(open_tag, "source").map(str::to_string),
            target: attr(open_tag, "target").map(str::to_string),
            waypoints: parse_waypoints(&body),
            raw_xml,
        });

        cursor = next;
        if cursor >= graph.len() {
            break;
        }
    }

    cells
}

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

fn is_opaque_vertex_style(style: &str) -> bool {
    let lower = style.to_ascii_lowercase();
    lower.contains("shape=image") || lower.contains("shape=stencil")
}

/// Infers a `ContainerKind` from a Draw.io style string, if it looks like a group frame.
fn infer_container_kind(style: &str, value: &str) -> Option<ContainerKind> {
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
fn infer_node_kind(style: &str) -> NodeKind {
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
fn infer_catalog_ref(style: &str) -> Option<p2a_schema::CatalogRef> {
    let entry_id = style_kv(style, "p2a_entry_id")?;
    let catalog_id = style_kv(style, "p2a_catalog_id")
        .unwrap_or("aws-official")
        .to_string();
    let parts: Vec<&str> = entry_id.split(':').collect();
    let (kind, category, slug) = match parts.as_slice() {
        [kind_str, cat, slug_str, ..] => (
            match *kind_str {
                "category" => p2a_schema::CatalogEntryKind::Category,
                "resource" => p2a_schema::CatalogEntryKind::Resource,
                "group" => p2a_schema::CatalogEntryKind::Group,
                _ => p2a_schema::CatalogEntryKind::Service,
            },
            Some((*cat).to_string()),
            (*slug_str).to_string(),
        ),
        [kind_str, slug_str] => (
            match *kind_str {
                "category" => p2a_schema::CatalogEntryKind::Category,
                "resource" => p2a_schema::CatalogEntryKind::Resource,
                "group" => p2a_schema::CatalogEntryKind::Group,
                _ => p2a_schema::CatalogEntryKind::Service,
            },
            None,
            (*slug_str).to_string(),
        ),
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

/// Converts an imported Draw.io element id into a stable canonical id.
fn canonical_id(raw: &str) -> String {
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

/// Imports a Draw.io `.drawio` / `.xml` payload into a canonical preview document.
///
/// The returned document always has `requires_approval = true`; callers must obtain
/// explicit user approval before persisting it (AGENTS.md Â§8).
pub fn import_drawio(
    bytes: &[u8],
    options: &DrawioImportOptions,
) -> Result<ImportOutput, ExportError> {
    if bytes.len() > MAX_DRAWIO_INPUT_BYTES {
        return Err(ExportError::LimitExceeded {
            limit: "drawio_input_bytes",
            actual: bytes.len(),
            max: MAX_DRAWIO_INPUT_BYTES,
        });
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| ExportError::DecodeFailed {
        reason: "Draw.io input is not valid UTF-8".to_string(),
    })?;

    let (graph, compression) = extract_graph_model(raw)?;
    let cells = parse_cells(&graph);

    let mut warnings: Vec<ExportWarning> = Vec::new();
    let mut projection_warnings: Vec<ProjectionWarning> = Vec::new();
    let mut opaque_cells: Vec<OpaqueCell> = Vec::new();
    let mut containers: Vec<Container> = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut overrides = LayoutOverrides::default();
    let mut summary = ImportSummary::default();

    let source_fp = format!("sha256:{}", hex::encode(Sha256::digest(bytes)));

    // Index all non-root vertex cells by raw Draw.io cell id so children appearing before
    // parents in XML still resolve their parent chain and absolute coordinates cleanly.
    let mut cell_by_id: BTreeMap<&str, &RawCell> = BTreeMap::new();
    let mut container_kind_by_raw: BTreeMap<String, ContainerKind> = BTreeMap::new();
    let mut raw_to_canonical: BTreeMap<String, String> = BTreeMap::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();

    let alloc_unique_id = |raw_id: &str, used: &mut BTreeSet<String>| -> String {
        let base = canonical_id(raw_id);
        if used.insert(base.clone()) {
            return base;
        }
        for suffix in 2usize..=10_000 {
            let candidate = format!("{base}_{suffix}");
            let truncated: String = candidate.chars().take(64).collect();
            if used.insert(truncated.clone()) {
                return truncated;
            }
        }
        format!("{base}_dup")
    };

    for cell in &cells {
        if !cell.vertex || cell.id == "0" || cell.id == "1" || cell.id.is_empty() {
            continue;
        }
        cell_by_id.insert(cell.id.as_str(), cell);
        if is_opaque_vertex_style(&cell.style) {
            continue;
        }
        if let Some(kind) = infer_container_kind(&cell.style, &cell.value) {
            container_kind_by_raw.insert(cell.id.clone(), kind);
        }
    }

    // Resolve absolute coordinates recursively with a depth guard (handles any XML ordering).
    let mut abs_origin: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for cell in &cells {
        if !cell.vertex || cell.id == "0" || cell.id == "1" || cell.id.is_empty() {
            continue;
        }
        let abs = resolve_abs_origin(cell.id.as_str(), &cell_by_id, &mut abs_origin, 0);
        abs_origin.insert(cell.id.clone(), abs);
    }

    // Pre-allocate stable canonical IDs for every mapped vertex (containers + nodes).
    for cell in &cells {
        if !cell.vertex || cell.id == "0" || cell.id == "1" || cell.id.is_empty() {
            continue;
        }
        if is_opaque_vertex_style(&cell.style) {
            continue;
        }
        let cid = alloc_unique_id(&cell.id, &mut used_ids);
        raw_to_canonical.insert(cell.id.clone(), cid);
    }

    // Pass 1: emit mapped containers, mapped nodes, and opaque vertices without duplication.
    let mut kind_by_cell: BTreeMap<String, bool> = BTreeMap::new();
    for cell in &cells {
        if !cell.vertex || cell.id == "0" || cell.id == "1" || cell.id.is_empty() {
            continue;
        }
        if is_opaque_vertex_style(&cell.style) {
            opaque_cells.push(OpaqueCell {
                cell_id: cell.id.clone(),
                parent_cell_id: cell.parent.clone(),
                raw_xml: cell.raw_xml.clone(),
            });
            projection_warnings.push(ProjectionWarning {
                code: "OPAQUE_SHAPE_PRESERVED".to_string(),
                severity: Severity::Warning,
                cell_id: Some(cell.id.clone()),
                message: "unsupported custom Draw.io shape preserved verbatim as opaque cell"
                    .to_string(),
            });
            continue;
        }

        let abs = abs_origin
            .get(&cell.id)
            .copied()
            .unwrap_or((cell.x, cell.y));
        let id = raw_to_canonical
            .get(&cell.id)
            .cloned()
            .unwrap_or_else(|| canonical_id(&cell.id));
        let parent = cell
            .parent
            .as_deref()
            .filter(|p| *p != "0" && *p != "1" && container_kind_by_raw.contains_key(*p))
            .and_then(|p| raw_to_canonical.get(p).cloned());

        let positive_w = (cell.w.is_finite() && cell.w > 0.0).then_some(cell.w);
        let positive_h = (cell.h.is_finite() && cell.h > 0.0).then_some(cell.h);

        if let Some(kind) = container_kind_by_raw.get(&cell.id).cloned() {
            kind_by_cell.insert(cell.id.clone(), true);
            containers.push(Container {
                id: id.clone(),
                kind,
                label: if cell.value.is_empty() {
                    id.clone()
                } else {
                    cell.value.clone()
                },
                subtitle: None,
                parent,
                icon_ref: None,
                border_style: if cell.style.contains("dashed=1") {
                    Some(p2a_schema::BorderStyle::Dashed)
                } else {
                    None
                },
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: None,
            });
            overrides.containers.insert(
                id,
                p2a_schema::layout::ContainerLayoutOverride {
                    x: Some(abs.0),
                    y: Some(abs.1),
                    w: positive_w,
                    h: positive_h,
                    pinned: true,
                    ..Default::default()
                },
            );
            summary.containers_mapped += 1;
        } else {
            kind_by_cell.insert(cell.id.clone(), false);
            nodes.push(Node {
                id: id.clone(),
                kind: infer_node_kind(&cell.style),
                label: if cell.value.is_empty() {
                    id.clone()
                } else {
                    cell.value.clone()
                },
                subtitle: None,
                parent,
                catalog_ref: infer_catalog_ref(&cell.style),
                icon_ref: None,
                metadata: BTreeMap::new(),
                iac: None,
                pricing: None,
                simulation: None,
                aws_ref: None,
                custom_data: BTreeMap::new(),
            });
            overrides.nodes.insert(
                id,
                p2a_schema::layout::NodeLayoutOverride {
                    x: Some(abs.0),
                    y: Some(abs.1),
                    w: positive_w,
                    h: positive_h,
                    pinned: true,
                    ..Default::default()
                },
            );
            summary.nodes_mapped += 1;
        }
    }

    // Pass 2: map edges whose endpoints resolved to canonical vertices.
    for cell in &cells {
        if !cell.edge {
            continue;
        }
        let (Some(source), Some(target)) = (cell.source.as_ref(), cell.target.as_ref()) else {
            opaque_cells.push(OpaqueCell {
                cell_id: cell.id.clone(),
                parent_cell_id: cell.parent.clone(),
                raw_xml: cell.raw_xml.clone(),
            });
            projection_warnings.push(ProjectionWarning {
                code: "OPAQUE_SHAPE_PRESERVED".to_string(),
                severity: Severity::Warning,
                cell_id: Some(cell.id.clone()),
                message: "edge without resolvable source/target preserved as opaque".to_string(),
            });
            summary.cells_skipped += 1;
            continue;
        };
        let (Some(from_id), Some(to_id)) = (
            raw_to_canonical.get(source.as_str()).cloned(),
            raw_to_canonical.get(target.as_str()).cloned(),
        ) else {
            opaque_cells.push(OpaqueCell {
                cell_id: cell.id.clone(),
                parent_cell_id: cell.parent.clone(),
                raw_xml: cell.raw_xml.clone(),
            });
            projection_warnings.push(ProjectionWarning {
                code: "OPAQUE_SHAPE_PRESERVED".to_string(),
                severity: Severity::Warning,
                cell_id: Some(cell.id.clone()),
                message: "edge references an unmapped cell; preserved as opaque".to_string(),
            });
            summary.cells_skipped += 1;
            continue;
        };

        let edge_id = alloc_unique_id(&cell.id, &mut used_ids);
        let direction = if cell.style.contains("startArrow=classic") {
            EdgeDirection::Bidirectional
        } else if cell.style.contains("endArrow=none") {
            EdgeDirection::None
        } else {
            EdgeDirection::OneWay
        };
        edges.push(Edge {
            id: edge_id.clone(),
            from: from_id,
            to: to_id,
            label: if cell.value.is_empty() {
                None
            } else {
                Some(cell.value.clone())
            },
            direction,
            relation: None,
            style: if cell.style.contains("dashed=1") {
                Some(p2a_schema::EdgeSemanticStyle {
                    dashed: true,
                    ..Default::default()
                })
            } else {
                None
            },
            iac_dependency: None,
            simulation_action: None,
        });
        if !cell.waypoints.is_empty() {
            overrides.edges.insert(
                edge_id,
                EdgeLayoutOverride {
                    waypoints: cell.waypoints.clone(),
                    ..Default::default()
                },
            );
        }
        summary.edges_mapped += 1;
    }

    summary.opaque_cells_preserved = opaque_cells.len();
    summary.opaque_pages_preserved = 0;

    if !opaque_cells.is_empty() {
        warnings.push(ExportWarning::warning(
            export_error_codes::UNSUPPORTED_CAPABILITY,
            None,
            format!(
                "{} Draw.io cell(s) could not be mapped and were preserved as opaque",
                opaque_cells.len()
            ),
        ));
        for w in &projection_warnings {
            warnings.push(ExportWarning {
                code: w.code.clone(),
                severity: w.severity,
                element_id: w.cell_id.clone(),
                message: w.message.clone(),
            });
        }
    }

    let fidelity = if !opaque_cells.is_empty() {
        ExportFidelity::OpaquePreserved
    } else if summary.cells_skipped > 0 {
        ExportFidelity::Lossy
    } else {
        ExportFidelity::Lossless
    };

    let page = ArchitecturePage {
        id: "page_main".to_string(),
        name: options.page_name.clone(),
        direction: p2a_schema::FlowDirection::Lr,
        profiles: Vec::new(),
        topology: Topology {
            containers,
            nodes,
            edges,
            annotations: Vec::new(),
        },
        layout_overrides: overrides,
        projections: p2a_schema::projection::PageProjections {
            drawio: Some(DrawioProjection {
                format: "drawio-mxfile".to_string(),
                source_version: attr(raw, "version").map(str::to_string),
                projection_schema_version: 1,
                source_fingerprint: Some(source_fp),
                compression,
                fidelity: Some(fidelity),
                warnings: projection_warnings,
                opaque_cells,
                opaque_pages: Vec::new(),
            }),
        },
    };

    let document = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: options.document_id.clone(),
            title: format!("Imported from Draw.io ({})", options.page_name),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["imported".to_string(), "drawio".to_string()],
        },
        pages: vec![page],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    };

    Ok(ImportOutput {
        document,
        fidelity,
        summary,
        warnings,
        requires_approval: true,
    })
}

fn resolve_abs_origin(
    raw_id: &str,
    cell_by_id: &BTreeMap<&str, &RawCell>,
    memo: &mut BTreeMap<String, (f64, f64)>,
    depth: usize,
) -> (f64, f64) {
    if let Some(&cached) = memo.get(raw_id) {
        return cached;
    }
    if depth > 32 {
        return (0.0, 0.0);
    }
    let Some(cell) = cell_by_id.get(raw_id) else {
        return (0.0, 0.0);
    };
    let parent_abs = match cell.parent.as_deref() {
        Some(p) if p != "0" && p != "1" && p != raw_id => {
            resolve_abs_origin(p, cell_by_id, memo, depth + 1)
        }
        _ => (0.0, 0.0),
    };
    let abs = (parent_abs.0 + cell.x, parent_abs.1 + cell.y);
    memo.insert(raw_id.to_string(), abs);
    abs
}
