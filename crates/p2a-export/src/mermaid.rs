//! Best-effort Mermaid flowchart projection (read-only, never a lossless round-trip).
//!
//! Emits `flowchart <dir>` with nested `subgraph` blocks for containers, node shapes
//! keyed by `NodeKind`, and semantic edges. Unsupported constructs are reported as
//! warnings rather than silently dropped.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_layout::LayoutResult;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{
    Annotation, ArchitectureDocument, Container, Edge, EdgeDirection, FlowDirection, Node, NodeKind,
};

use crate::error::ExportError;
use crate::report::{
    collect_omitted_edge_description_warnings, verify_layout_matches_document, AssetProvenance,
    ExportOutput, ExportWarning,
};
use crate::EXPORTER_VERSION;

/// Options for Mermaid projection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MermaidExportOptions {
    /// Override the page flow direction (defaults to the page's declared direction).
    pub direction: Option<FlowDirection>,
}

/// Computes container nesting depth from the parent chain.
fn container_depth(containers: &[Container], parent: Option<&str>) -> usize {
    let mut depth = 0usize;
    let mut cursor = parent;
    while let Some(pid) = cursor {
        depth += 1;
        if depth > 64 {
            break;
        }
        cursor = containers
            .iter()
            .find(|c| c.id == pid)
            .and_then(|c| c.parent.as_deref());
    }
    depth
}

/// Sanitizes an ID for Mermaid (alphanumerics and underscore only).
fn mermaid_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('n');
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, 'n');
    }
    out
}

/// Escapes Mermaid label text (quotes and pipes are structural).
fn mermaid_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("#quot;"),
            '<' => out.push_str("#lt;"),
            '>' => out.push_str("#gt;"),
            '|' => out.push_str("#124;"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Returns the Mermaid shape open/close delimiters for a node kind.
fn mermaid_shape(node: &Node) -> (&'static str, &'static str) {
    match node.kind {
        NodeKind::Database => ("[(", ")]"),
        NodeKind::Queue => ("[[", "]]"),
        NodeKind::Actor | NodeKind::TrafficSource => ("((", "))"),
        NodeKind::ExternalSystem | NodeKind::System => ("{{", "}}"),
        NodeKind::Custom(_) | NodeKind::Resource | NodeKind::Service => ("[", "]"),
    }
}

/// Renders a page as a Mermaid `flowchart` document.
///
/// Mermaid cannot express opaque Draw.io cells, per-edge waypoints, or annotation
/// geometry, so this projection is always best-effort and reported as `Lossy`.
pub fn export_mermaid(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    options: &MermaidExportOptions,
) -> Result<ExportOutput, ExportError> {
    let page = doc
        .pages
        .iter()
        .find(|p| p.id == layout.page_id)
        .ok_or_else(|| ExportError::InvalidInput {
            reason: format!("page '{}' not found in document", layout.page_id),
        })?;

    verify_layout_matches_document(doc, layout)?;

    let direction = options.direction.unwrap_or(page.direction);
    let dir_token = match direction {
        FlowDirection::Lr => "LR",
        FlowDirection::Tb => "TB",
        FlowDirection::Rl => "RL",
        FlowDirection::Bt => "BT",
    };

    let mut out = String::new();
    let _ = writeln!(out, "%% prompt2aws {EXPORTER_VERSION}");
    let _ = writeln!(out, "%% page: {}", page.id);
    let _ = writeln!(out, "flowchart {dir_token}");

    write_subgraphs(&mut out, &page.topology.containers);
    write_nodes(&mut out, &page.topology.containers, &page.topology.nodes);
    write_edges(&mut out, &page.topology.edges);

    let warnings = collect_mermaid_warnings(&page.topology.annotations, &page.topology.edges);

    Ok(ExportOutput {
        format: "mermaid".to_string(),
        mime_type: "text/vnd.mermaid".to_string(),
        bytes: out.into_bytes(),
        fidelity: ExportFidelity::Lossy,
        provenance: AssetProvenance {
            exporter_version: EXPORTER_VERSION.to_string(),
            document_id: doc.meta.id.clone(),
            document_revision: doc.document_revision,
            page_id: layout.page_id.clone(),
            topology_fingerprint: layout.topology_fingerprint.clone(),
            full_fingerprint: layout.full_fingerprint.clone(),
            layout_version: layout.layout_version,
            options_hash: layout.options_hash.clone(),
            catalog_content_hash: None,
            asset_mode: "mermaid-projection".to_string(),
            icons_embedded: 0,
            icons_fallback: 0,
        },
        warnings,
    })
}

fn write_subgraphs(out: &mut String, containers: &[Container]) {
    // Emit subgraphs outermost-first with depth-based closing.
    let mut ordered: Vec<&Container> = containers.iter().collect();
    ordered.sort_by_key(|c| {
        let depth = container_depth(containers, c.parent.as_deref());
        (depth, c.id.clone())
    });

    let mut open_stack: Vec<&str> = Vec::new();
    for c in ordered {
        let depth = container_depth(containers, c.parent.as_deref());
        while open_stack.len() > depth {
            open_stack.pop();
            let _ = writeln!(out, "    end");
        }
        let indent = "    ".repeat(depth);
        let _ = writeln!(
            out,
            "{indent}subgraph {id}[\"{label}\"]",
            id = mermaid_id(&c.id),
            label = mermaid_label(&c.label)
        );
        open_stack.push(c.id.as_str());
    }
    while open_stack.pop().is_some() {
        let _ = writeln!(out, "    end");
    }
}

fn write_nodes(out: &mut String, containers: &[Container], nodes: &[Node]) {
    let container_by_id: BTreeMap<&str, &Container> =
        containers.iter().map(|c| (c.id.as_str(), c)).collect();

    // Nodes, indented inside their parent subgraph.
    let mut sorted_nodes: Vec<&Node> = nodes.iter().collect();
    sorted_nodes.sort_by(|a, b| a.id.cmp(&b.id));
    for node in sorted_nodes {
        let depth = node
            .parent
            .as_deref()
            .and_then(|p| container_by_id.get(p))
            .map(|c| container_depth(containers, c.parent.as_deref()) + 1)
            .unwrap_or(0);
        let indent = "    ".repeat(depth);
        let (open, close) = mermaid_shape(node);
        let _ = writeln!(
            out,
            "{indent}{id}{open}\"{label}\"{close}",
            id = mermaid_id(&node.id),
            label = mermaid_label(&node.label)
        );
    }
}

fn write_edges(out: &mut String, edges: &[Edge]) {
    for e in edges {
        let arrow = match e.direction {
            EdgeDirection::OneWay => "-->",
            EdgeDirection::Bidirectional => "<-->",
            EdgeDirection::None => "---",
        };
        let label = e
            .label
            .as_deref()
            .map(|l| format!("|{}|", mermaid_label(l)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "    {from} {arrow}{label} {to}",
            from = mermaid_id(&e.from),
            to = mermaid_id(&e.to)
        );
    }
}

fn collect_mermaid_warnings(annotations: &[Annotation], edges: &[Edge]) -> Vec<ExportWarning> {
    let mut warnings = Vec::with_capacity(annotations.len() + 1);
    for a in annotations {
        warnings.push(ExportWarning::warning(
            "MERMAID_ANNOTATION_DROPPED",
            Some(a.id.clone()),
            "Mermaid cannot express annotation geometry; note text is omitted".to_string(),
        ));
    }
    collect_omitted_edge_description_warnings(edges, "Mermaid", &mut warnings);
    warnings.push(ExportWarning::warning(
        "MERMAID_LOSSY_PROJECTION",
        None,
        "Mermaid is a best-effort read-only projection; geometry and opacity are not preserved"
            .to_string(),
    ));
    warnings
}
