//! Draw.io cell/style serializers and `<object>` wrapper emission for edge descriptions.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{LayoutResult, RouteOrigin};
use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::projection::DrawioProjection;
use p2a_schema::{Annotation, AnnotationKind, Container, Edge, Node};

use crate::report::ExportWarning;
use crate::svg_sanitize::escape_attr;

/// Accumulator for one page's Draw.io cells.
pub(super) struct Builder<'a> {
    pub registry: &'a CatalogRegistry,
    pub containers: &'a BTreeMap<String, &'a Container>,
    pub nodes: &'a BTreeMap<String, &'a Node>,
    pub edges: &'a BTreeMap<String, &'a Edge>,
    pub annotations: &'a BTreeMap<String, &'a Annotation>,
    pub cells: String,
    pub warnings: Vec<ExportWarning>,
}

impl Builder<'_> {
    /// Resolves the Draw.io parent cell id for an element (page root = `"1"`).
    fn parent_cell(&self, parent: Option<&str>) -> String {
        match parent {
            Some(pid) if self.containers.contains_key(pid) => cell_id(pid),
            _ => "1".to_string(),
        }
    }

    /// Absolute origin of a parent cell, used to convert to relative geometry.
    fn parent_origin(&self, parent: Option<&str>, layout: &LayoutResult) -> (i32, i32) {
        match parent {
            Some(pid) => layout
                .containers
                .get(pid)
                .map(|c| (c.outer_rect.x, c.outer_rect.y))
                .unwrap_or((0, 0)),
            None => (0, 0),
        }
    }
}

/// Deterministic stable Draw.io cell id for a canonical element id.
pub(super) fn cell_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len() + 2);
    out.push_str("c-");
    for ch in id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

/// Escapes a value for a Draw.io XML attribute, encoding `\n`/`\r`/`\t` as XML
/// character references so multi-line descriptions round-trip losslessly.
fn escape_drawio_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

struct VertexCell<'a> {
    id: &'a str,
    parent: &'a str,
    value: &'a str,
    style: &'a str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn write_vertex_inner(out: &mut String, cell: &VertexCell<'_>, multiline_value: bool) {
    let encoded_value = if multiline_value {
        escape_drawio_attr(cell.value)
    } else {
        escape_attr(cell.value)
    };
    let _ = writeln!(
        out,
        "        <mxCell id=\"{}\" value=\"{}\" style=\"{}\" vertex=\"1\" parent=\"{}\">",
        escape_attr(cell.id),
        encoded_value,
        escape_attr(cell.style),
        escape_attr(cell.parent)
    );
    let _ = writeln!(
        out,
        "          <mxGeometry x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" as=\"geometry\"/>",
        cell.x,
        cell.y,
        cell.w.max(1),
        cell.h.max(1)
    );
    out.push_str("        </mxCell>\n");
}

/// Writes an `mxCell` vertex with relative geometry.
fn write_vertex(out: &mut String, cell: &VertexCell<'_>) {
    write_vertex_inner(out, cell, false);
}

fn annotation_style(kind: AnnotationKind, attach_to: Option<&str>) -> String {
    let base = match kind {
        AnnotationKind::Note => {
            "shape=note;fillColor=#fff8e1;strokeColor=#d9a400;whiteSpace=wrap;html=0;p2a_annotation_kind=note;"
        }
        AnnotationKind::Callout => {
            "rounded=1;fillColor=#eef6ff;strokeColor=#0972d3;whiteSpace=wrap;html=0;p2a_annotation_kind=callout;"
        }
        AnnotationKind::Legend => {
            "rounded=0;fillColor=#ffffff;strokeColor=#7d8998;align=left;verticalAlign=top;spacing=8;whiteSpace=wrap;html=0;p2a_annotation_kind=legend;"
        }
    };
    match attach_to.filter(|t| !t.trim().is_empty()) {
        Some(target) => {
            let safe_target: String = target
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if safe_target.is_empty() {
                base.to_string()
            } else {
                format!("{base}p2a_attach_to={safe_target};")
            }
        }
        None => base.to_string(),
    }
}

/// Draw.io style for a container kind (group frames mirror AWS icon shapes).
fn container_style(kind: &p2a_schema::ContainerKind, dashed: bool) -> String {
    let base = match kind {
        p2a_schema::ContainerKind::AwsCloud => "rounded=0;fillColor=none;strokeColor=#232F3E;",
        p2a_schema::ContainerKind::AwsAccount => "rounded=0;fillColor=none;strokeColor=#232F3E;",
        p2a_schema::ContainerKind::Region => "rounded=0;fillColor=none;strokeColor=#00A4A6;",
        p2a_schema::ContainerKind::Vpc => "rounded=0;fillColor=none;strokeColor=#8C4FFF;",
        p2a_schema::ContainerKind::AvailabilityZone => {
            "rounded=0;fillColor=none;strokeColor=#147EBA;"
        }
        p2a_schema::ContainerKind::PublicSubnet => "rounded=0;fillColor=none;strokeColor=#7AA116;",
        p2a_schema::ContainerKind::PrivateSubnet => "rounded=0;fillColor=none;strokeColor=#00A4A6;",
        p2a_schema::ContainerKind::SecurityGroup => "rounded=0;fillColor=none;strokeColor=#DD344C;",
        p2a_schema::ContainerKind::AutoScalingGroup => {
            "rounded=0;fillColor=none;strokeColor=#ED7100;"
        }
        p2a_schema::ContainerKind::OnPremises | p2a_schema::ContainerKind::ExternalZone => {
            "rounded=0;fillColor=none;strokeColor=#7D8998;"
        }
        _ => "rounded=0;fillColor=none;strokeColor=#879196;",
    };
    let dash = if dashed {
        "dashed=1;dashPattern=6 4;"
    } else {
        ""
    };
    let kind_tag = kind.as_str();
    format!(
        "{base}{dash}container=1;collapsible=0;verticalAlign=top;align=left;spacingLeft=8;spacingTop=4;p2a_kind={kind_tag};"
    )
}

/// Draw.io style for a node, honoring `CuratedServiceRule.drawio_shape` when available.
fn node_style(registry: &CatalogRegistry, node: &Node, entry_id: &str) -> String {
    let shape = match registry.rule_for(entry_id) {
        p2a_catalog::ResolvedRule::Curated(rule) => rule.drawio_shape.clone(),
        p2a_catalog::ResolvedRule::Fallback(_) => None,
    };
    let mut meta = format!("p2a_node_kind={};", node.kind.as_str());
    if let Some(cref) = node.catalog_ref.as_ref() {
        let _ = write!(
            meta,
            "p2a_catalog_id={};p2a_entry_id={};",
            cref.catalog_id, cref.entry_id
        );
    } else if !entry_id.is_empty() {
        let _ = write!(meta, "p2a_entry_id={entry_id};");
    }
    match shape {
        Some(shape) => format!(
            "shape={shape};labelBackgroundColor=none;verticalLabelPosition=bottom;verticalAlign=top;html=0;{meta}"
        ),
        None => format!(
            "rounded=1;arcSize=10;labelBackgroundColor=none;verticalLabelPosition=bottom;verticalAlign=top;html=0;{meta}"
        ),
    }
}

/// Emits every container, node, edge, then re-inserts preserved opaque cells.
pub(super) fn export_cells(
    b: &mut Builder<'_>,
    layout: &LayoutResult,
    projection: Option<&DrawioProjection>,
    embed_opaque_cells: bool,
) {
    // Containers outermost-first so parents exist before children reference them.
    let mut order: Vec<&String> = layout.containers.keys().collect();
    order.sort_by_key(|id| {
        let depth = layout
            .containers
            .get(*id)
            .map(|c| c.depth)
            .unwrap_or_default();
        (depth, (*id).clone())
    });

    for cid in order {
        let Some(cg) = layout.containers.get(cid) else {
            continue;
        };
        let Some(sem) = b.containers.get(&cg.id) else {
            continue;
        };
        let dashed = matches!(sem.border_style, Some(p2a_schema::BorderStyle::Dashed));
        let parent = b.parent_cell(cg.parent.as_deref());
        let (px, py) = b.parent_origin(cg.parent.as_deref(), layout);
        let style = container_style(&sem.kind, dashed);
        let id = cell_id(&cg.id);
        write_vertex(
            &mut b.cells,
            &VertexCell {
                id: &id,
                parent: &parent,
                value: &sem.label,
                style: &style,
                x: cg.outer_rect.x - px,
                y: cg.outer_rect.y - py,
                w: cg.outer_rect.w,
                h: cg.outer_rect.h,
            },
        );
    }

    for (nid, ng) in &layout.nodes {
        let Some(sem) = b.nodes.get(nid) else {
            continue;
        };
        let entry_id = sem
            .catalog_ref
            .as_ref()
            .map(|c| c.entry_id.clone())
            .unwrap_or_default();
        let style = node_style(b.registry, sem, &entry_id);
        let parent = b.parent_cell(ng.parent.as_deref());
        let (px, py) = b.parent_origin(ng.parent.as_deref(), layout);
        let id = cell_id(nid);
        write_vertex(
            &mut b.cells,
            &VertexCell {
                id: &id,
                parent: &parent,
                value: &sem.label,
                style: &style,
                x: ng.body_rect.x - px,
                y: ng.body_rect.y - py,
                w: ng.body_rect.w,
                h: ng.body_rect.h,
            },
        );
    }

    for (eid, route) in &layout.edges {
        let Some(sem) = b.edges.get(eid) else {
            continue;
        };
        write_edge(&mut b.cells, eid, route, sem);
    }

    for (aid, ag) in &layout.annotations {
        let text = b
            .annotations
            .get(aid)
            .map(|sem| sem.text.clone())
            .unwrap_or_else(|| ag.lines.join("\n"));
        let style = annotation_style(ag.kind, ag.attach_to.as_deref());
        let parent = b.parent_cell(ag.parent.as_deref());
        let (px, py) = b.parent_origin(ag.parent.as_deref(), layout);
        let id = cell_id(aid);
        write_vertex_inner(
            &mut b.cells,
            &VertexCell {
                id: &id,
                parent: &parent,
                value: &text,
                style: &style,
                x: ag.rect.x - px,
                y: ag.rect.y - py,
                w: ag.rect.w,
                h: ag.rect.h,
            },
            true,
        );
    }

    if embed_opaque_cells {
        if let Some(proj) = projection {
            for cell in &proj.opaque_cells {
                if cell.raw_xml.trim().is_empty() {
                    continue;
                }
                let _ = writeln!(b.cells, "        {}", cell.raw_xml.trim());
                b.warnings.push(ExportWarning::warning(
                    "OPAQUE_CELL_REEMITTED",
                    Some(cell.cell_id.clone()),
                    "preserved opaque Draw.io cell re-inserted verbatim".to_string(),
                ));
            }
            for page in &proj.opaque_pages {
                b.warnings.push(ExportWarning::warning(
                    "OPAQUE_PAGE_PRESERVED",
                    Some(page.page_id.clone()),
                    format!(
                        "opaque Draw.io page preserved but not materialized (encoding: {})",
                        page.encoding.as_deref().unwrap_or("unknown")
                    ),
                ));
            }
        }
    }
}

/// Writes an `mxCell` edge with an `<Array as="points">` waypoint list, wrapped in
/// `<object p2a_description="...">` when `sem.description` is non-empty.
fn write_edge(out: &mut String, edge_id: &str, route: &p2a_layout::EdgeRoute, sem: &Edge) {
    let style_prefix = match route.routing_style {
        Some(EdgeRoutingStyle::Orthogonal) => {
            "edgeStyle=orthogonalEdgeStyle;rounded=0;p2a_routing_style=orthogonal;"
        }
        Some(EdgeRoutingStyle::SmoothStep) => {
            "edgeStyle=orthogonalEdgeStyle;rounded=1;p2a_routing_style=smooth_step;"
        }
        Some(EdgeRoutingStyle::Bezier) => {
            "edgeStyle=orthogonalEdgeStyle;curved=1;rounded=0;p2a_routing_style=bezier;"
        }
        Some(EdgeRoutingStyle::Straight) => "edgeStyle=none;rounded=0;p2a_routing_style=straight;",
        None => "edgeStyle=orthogonalEdgeStyle;rounded=0;",
    };
    let dash = if sem.style.as_ref().map(|s| s.dashed).unwrap_or(false) {
        "dashed=1;dashPattern=6 4;"
    } else {
        ""
    };
    let start_arrow = match sem.direction {
        p2a_schema::EdgeDirection::Bidirectional => "startArrow=classic;",
        _ => "startArrow=none;",
    };
    let end_arrow = match sem.direction {
        p2a_schema::EdgeDirection::OneWay | p2a_schema::EdgeDirection::Bidirectional => {
            "endArrow=classic;"
        }
        p2a_schema::EdgeDirection::None => "endArrow=none;",
    };
    let style = format!("{style_prefix}{dash}html=0;{start_arrow}{end_arrow}");

    let desc = sem.description.as_deref().filter(|d| !d.trim().is_empty());
    let cell_indent = if let Some(desc) = desc {
        let _ = writeln!(
            out,
            "        <object id=\"{}\" label=\"{}\" p2a_description=\"{}\">",
            escape_attr(&cell_id(edge_id)),
            escape_attr(sem.label.as_deref().unwrap_or("")),
            escape_drawio_attr(desc),
        );
        let _ = writeln!(
            out,
            "          <mxCell style=\"{}\" edge=\"1\" parent=\"1\" source=\"{}\" target=\"{}\">",
            escape_attr(&style),
            escape_attr(&cell_id(&route.effective_from)),
            escape_attr(&cell_id(&route.effective_to)),
        );
        "          "
    } else {
        let _ = writeln!(
            out,
            "        <mxCell id=\"{}\" value=\"{}\" style=\"{}\" edge=\"1\" parent=\"1\" source=\"{}\" target=\"{}\">",
            escape_attr(&cell_id(edge_id)),
            escape_attr(sem.label.as_deref().unwrap_or("")),
            escape_attr(&style),
            escape_attr(&cell_id(&route.effective_from)),
            escape_attr(&cell_id(&route.effective_to)),
        );
        "        "
    };

    // Interior points only: drop the endpoints that sit on port boundaries.
    let omit_auto_points = matches!(route.routing_style, Some(EdgeRoutingStyle::Straight))
        && !matches!(route.origin, RouteOrigin::PinnedWaypoints);
    let interior: Vec<_> = if !omit_auto_points && route.points.len() > 2 {
        route.points[1..route.points.len() - 1].to_vec()
    } else {
        Vec::new()
    };

    if interior.is_empty() {
        let _ = writeln!(
            out,
            "{cell_indent}  <mxGeometry relative=\"1\" as=\"geometry\"/>"
        );
    } else {
        let _ = writeln!(
            out,
            "{cell_indent}  <mxGeometry relative=\"1\" as=\"geometry\">"
        );
        let _ = writeln!(out, "{cell_indent}    <Array as=\"points\">");
        for pt in &interior {
            let _ = writeln!(
                out,
                "{cell_indent}      <mxPoint x=\"{}\" y=\"{}\"/>",
                pt.x, pt.y
            );
        }
        let _ = writeln!(out, "{cell_indent}    </Array>");
        let _ = writeln!(out, "{cell_indent}  </mxGeometry>");
    }
    let _ = writeln!(out, "{cell_indent}</mxCell>");
    if desc.is_some() {
        out.push_str("        </object>\n");
    }
}
