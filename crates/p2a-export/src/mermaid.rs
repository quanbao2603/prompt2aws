//! Best-effort Mermaid flowchart projection (read-only, never a lossless round-trip).
//!
//! Emits `flowchart <dir>` with nested `subgraph` blocks for containers, node shapes
//! keyed by `NodeKind`, and semantic edges. Unsupported constructs are reported as
//! warnings rather than silently dropped.

use std::collections::{BTreeMap, BTreeSet};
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

    write_topology_scopes(&mut out, &page.topology.containers, &page.topology.nodes);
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

const MAX_MERMAID_SCOPE_DEPTH: usize = 64;

fn write_topology_scopes(out: &mut String, containers: &[Container], nodes: &[Node]) {
    let container_ids: BTreeSet<&str> = containers.iter().map(|c| c.id.as_str()).collect();
    let mut children_by_parent: BTreeMap<Option<&str>, Vec<&Container>> = BTreeMap::new();
    for c in containers {
        let parent_key = c
            .parent
            .as_deref()
            .filter(|pid| container_ids.contains(pid) && *pid != c.id.as_str());
        children_by_parent.entry(parent_key).or_default().push(c);
    }
    for list in children_by_parent.values_mut() {
        list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    let mut nodes_by_parent: BTreeMap<Option<&str>, Vec<&Node>> = BTreeMap::new();
    for n in nodes {
        let parent_key = n
            .parent
            .as_deref()
            .filter(|pid| container_ids.contains(pid));
        nodes_by_parent.entry(parent_key).or_default().push(n);
    }
    for list in nodes_by_parent.values_mut() {
        list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    if let Some(top_containers) = children_by_parent.get(&None) {
        for c in top_containers {
            emit_mermaid_container(
                out,
                c,
                0,
                &children_by_parent,
                &nodes_by_parent,
                &mut visited,
            );
        }
    }

    // Defensive recovery for disconnected cyclic containers on unvalidated inputs.
    let mut sorted_containers: Vec<&Container> = containers.iter().collect();
    sorted_containers.sort_by(|a, b| a.id.cmp(&b.id));
    for c in sorted_containers {
        if !visited.contains(c.id.as_str()) {
            emit_mermaid_container(
                out,
                c,
                0,
                &children_by_parent,
                &nodes_by_parent,
                &mut visited,
            );
        }
    }

    if let Some(top_nodes) = nodes_by_parent.get(&None) {
        for node in top_nodes {
            write_node_line(out, node, 0);
        }
    }
}

fn emit_mermaid_container<'a>(
    out: &mut String,
    container: &'a Container,
    depth: usize,
    children_by_parent: &BTreeMap<Option<&'a str>, Vec<&'a Container>>,
    nodes_by_parent: &BTreeMap<Option<&'a str>, Vec<&'a Node>>,
    visited: &mut BTreeSet<&'a str>,
) {
    if depth > MAX_MERMAID_SCOPE_DEPTH || !visited.insert(container.id.as_str()) {
        return;
    }
    let indent = "    ".repeat(depth);
    let _ = writeln!(
        out,
        "{indent}subgraph {id}[\"{label}\"]",
        id = mermaid_id(&container.id),
        label = mermaid_label(&container.label)
    );
    emit_mermaid_scope(
        out,
        Some(container.id.as_str()),
        depth + 1,
        children_by_parent,
        nodes_by_parent,
        visited,
    );
    let _ = writeln!(out, "{indent}end");
}

fn emit_mermaid_scope<'a>(
    out: &mut String,
    parent_id: Option<&'a str>,
    depth: usize,
    children_by_parent: &BTreeMap<Option<&'a str>, Vec<&'a Container>>,
    nodes_by_parent: &BTreeMap<Option<&'a str>, Vec<&'a Node>>,
    visited: &mut BTreeSet<&'a str>,
) {
    if depth > MAX_MERMAID_SCOPE_DEPTH {
        return;
    }
    if let Some(direct_nodes) = nodes_by_parent.get(&parent_id) {
        for node in direct_nodes {
            write_node_line(out, node, depth);
        }
    }
    if let Some(child_containers) = children_by_parent.get(&parent_id) {
        for child in child_containers {
            emit_mermaid_container(
                out,
                child,
                depth,
                children_by_parent,
                nodes_by_parent,
                visited,
            );
        }
    }
}

fn write_node_line(out: &mut String, node: &Node, depth: usize) {
    let indent = "    ".repeat(depth);
    let (open, close) = mermaid_shape(node);
    let _ = writeln!(
        out,
        "{indent}{id}{open}\"{label}\"{close}",
        id = mermaid_id(&node.id),
        label = mermaid_label(&node.label)
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions};
    use p2a_schema::parse_yaml;

    fn pos(s: &str, needle: &str) -> usize {
        s.find(needle).unwrap_or_else(|| unreachable!())
    }

    #[test]
    fn mermaid_dfs_nests_two_az_subgraphs_and_top_level_orphan_nodes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let doc = parse_yaml(
            r#"
schema_version: 1
meta: { id: "mmd_2az", title: "2-AZ Mermaid" }
pages:
  - id: "p1"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - { id: "vpc", kind: "vpc", label: "Prod VPC" }
        - { id: "az_a", kind: "availability_zone", label: "AZ A", parent: "vpc" }
        - { id: "az_b", kind: "availability_zone", label: "AZ B", parent: "vpc" }
        - { id: "subnet_a", kind: "private_subnet", label: "Subnet A", parent: "az_a" }
        - { id: "subnet_b", kind: "private_subnet", label: "Subnet B", parent: "az_b" }
      nodes:
        - { id: "edge_user", kind: "actor", label: "User" }
        - { id: "ec2_a", kind: "service", label: "EC2 A", parent: "subnet_a" }
        - { id: "rds_b", kind: "database", label: "RDS B", parent: "subnet_b" }
      edges:
        - { id: "e1", from: "edge_user", to: "ec2_a", label: "HTTPS" }
        - { id: "e2", from: "ec2_a", to: "rds_b" }
"#,
        )?;
        let layouts = layout_document(
            &doc,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| false,
        )?;

        let mmd_out = export_mermaid(&doc, &layouts[0], &MermaidExportOptions::default())?;
        let mmd = std::str::from_utf8(&mmd_out.bytes).unwrap_or_else(|_| unreachable!());

        assert_eq!(mmd_out.provenance.document_id, "mmd_2az");
        assert!(mmd_out.has_warning("MERMAID_LOSSY_PROJECTION"));
        let p_vpc = pos(mmd, "subgraph vpc[\"Prod VPC\"]");
        let p_aza = pos(mmd, "    subgraph az_a[\"AZ A\"]");
        let p_sub_a = pos(mmd, "        subgraph subnet_a[\"Subnet A\"]");
        let p_ec2 = pos(mmd, "            ec2_a[\"EC2 A\"]");
        let p_azb = pos(mmd, "    subgraph az_b[\"AZ B\"]");
        let p_sub_b = pos(mmd, "        subgraph subnet_b[\"Subnet B\"]");
        let p_rds = pos(mmd, "            rds_b[(\"RDS B\")]");
        let p_user = pos(mmd, "\nedge_user((\"User\"))\n");
        assert!(p_vpc < p_aza && p_aza < p_sub_a && p_sub_a < p_ec2);
        assert!(p_ec2 < p_azb && p_azb < p_sub_b && p_sub_b < p_rds);
        assert!(p_rds < p_user);
        assert!(mmd[p_sub_a..p_azb].contains("        end\n    end\n"));

        // Orphan parent node falls back cleanly to depth 0 outside any subgraph.
        let mut orphan = doc.pages[0].topology.nodes[0].clone();
        orphan.id = "orphan_node".to_string();
        orphan.kind = NodeKind::Service;
        orphan.label = "Orphan".to_string();
        orphan.parent = Some("missing_parent".to_string());
        let mut scope_out = String::new();
        write_topology_scopes(&mut scope_out, &doc.pages[0].topology.containers, &[orphan]);
        assert!(scope_out.contains("\norphan_node[\"Orphan\"]\n"));
        Ok(())
    }

    #[test]
    fn mermaid_scope_cycle_guard_prevents_infinite_recursion(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let doc = parse_yaml(
            r#"
schema_version: 1
meta: { id: "mmd_cyc", title: "Cycle" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      containers:
        - { id: "c1", kind: "vpc", label: "C1", parent: "c2" }
        - { id: "c2", kind: "vpc", label: "C2", parent: "c1" }
"#,
        )?;
        let mut out = String::new();
        write_topology_scopes(&mut out, &doc.pages[0].topology.containers, &[]);
        assert!(out.contains("subgraph c1[\"C1\"]"));
        assert!(out.contains("subgraph c2[\"C2\"]"));
        Ok(())
    }
}
