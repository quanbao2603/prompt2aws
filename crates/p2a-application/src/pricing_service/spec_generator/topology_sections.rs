//! Topology, container, node, and edge sections of the offline Architecture Specification.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_schema::{ArchitectureDocument, ArchitecturePage};

pub(super) fn write_executive_overview(
    md: &mut String,
    doc: &ArchitectureDocument,
    selected_pages: &[&ArchitecturePage],
    node_count: usize,
    container_count: usize,
    edge_count: usize,
) {
    let _ = writeln!(md, "## 1. Executive Overview\n");
    let aws_nodes = selected_pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .filter(|n| n.catalog_ref.is_some())
        .count();
    let _ = writeln!(
        md,
        "This specification documents the AWS architecture **{}** comprising **{}** component(s), **{}** AWS-mapped service/resource node(s), **{}** logical/AWS boundary container(s), and **{}** directed connection(s).",
        doc.meta.title, node_count, aws_nodes, container_count, edge_count
    );
    md.push('\n');
    for page in selected_pages {
        let _ = writeln!(
            md,
            "- **Page `{pid}` ({name}):** {} node(s), {} container(s), {} edge(s)",
            page.topology.nodes.len(),
            page.topology.containers.len(),
            page.topology.edges.len(),
            pid = page.id,
            name = page.name
        );
    }
    md.push('\n');
}

pub(super) fn write_topology_and_flows(md: &mut String, selected_pages: &[&ArchitecturePage]) {
    let _ = writeln!(md, "## 2. Architecture Topology & Components\n");
    for page in selected_pages {
        write_page_topology(md, page);
    }
    let _ = writeln!(md, "## 3. Data & Control Flows\n");
    let mut total_edges_written = 0usize;
    for page in selected_pages {
        if page.topology.edges.is_empty() {
            continue;
        }
        let node_labels: BTreeMap<&str, &str> = page
            .topology
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.label.as_str()))
            .collect();
        let _ = writeln!(md, "### Page: {} (`{}`)\n", page.name, page.id);
        md.push_str("| Source | Target | Relation | Label / Description |\n");
        md.push_str("|---|---|---|---|\n");
        for e in &page.topology.edges {
            total_edges_written += 1;
            let src = node_labels.get(e.from.as_str()).copied().unwrap_or(&e.from);
            let tgt = node_labels.get(e.to.as_str()).copied().unwrap_or(&e.to);
            let rel = e
                .relation
                .map(|r| format!("{r:?}").to_ascii_lowercase())
                .unwrap_or_else(|| "traffic".to_string());
            let detail = [e.label.as_deref(), e.description.as_deref()]
                .into_iter()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" — ")
                .replace('|', "\\|");
            let _ = writeln!(
                md,
                "| {} (`{}`) | {} (`{}`) | `{}` | {} |",
                src.replace('|', "\\|"),
                e.from,
                tgt.replace('|', "\\|"),
                e.to,
                rel,
                if detail.is_empty() { "—" } else { &detail }
            );
        }
        md.push('\n');
    }
    if total_edges_written == 0 {
        md.push_str("_No connections defined._\n\n");
    }
}

fn write_page_topology(md: &mut String, page: &ArchitecturePage) {
    let _ = writeln!(md, "### Page: {} (`{}`)\n", page.name, page.id);
    if !page.topology.containers.is_empty() {
        md.push_str("#### Boundary Containers\n\n");
        md.push_str("| Container ID | Name | Kind | Parent Scope |\n");
        md.push_str("|---|---|---|---|\n");
        for c in &page.topology.containers {
            if c.id == "aws_cloud" {
                continue;
            }
            let _ = writeln!(
                md,
                "| `{}` | {} | `{}` | {} |",
                c.id,
                c.label.replace('|', "\\|"),
                c.kind.as_str(),
                c.parent.as_deref().unwrap_or("—")
            );
        }
        md.push('\n');
    }
    if page.topology.nodes.is_empty() {
        md.push_str("_No service or resource nodes defined on this page._\n\n");
        return;
    }
    md.push_str("#### Services & Resources\n\n");
    md.push_str("| Node ID | Label | Kind | AWS Service | Parent | Key Configuration |\n");
    md.push_str("|---|---|---|---|---|---|\n");
    let container_labels: BTreeMap<&str, &str> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c.label.as_str()))
        .collect();
    for n in &page.topology.nodes {
        let service = n
            .catalog_ref
            .as_ref()
            .map(|c| c.slug.clone())
            .unwrap_or_else(|| "generic".to_string());
        let parent = n
            .parent
            .as_deref()
            .map(|pid| container_labels.get(pid).copied().unwrap_or(pid))
            .unwrap_or("—");
        let mut cfg_parts = Vec::new();
        if let Some(sub) = &n.subtitle {
            if !sub.trim().is_empty() {
                cfg_parts.push(sub.trim().to_string());
            }
        }
        if let Some(p) = &n.pricing {
            if let Some(sku) = &p.sku {
                cfg_parts.push(format!("SKU={sku}"));
            }
            if let Some(q) = p.quantity {
                cfg_parts.push(format!("qty={q}"));
            }
        }
        if cfg_parts.is_empty() {
            for (k, v) in n.metadata.iter().take(3) {
                cfg_parts.push(format!("{k}={v}"));
            }
        }
        let cfg = if cfg_parts.is_empty() {
            "—".to_string()
        } else {
            cfg_parts.join(", ").replace('|', "\\|")
        };
        let _ = writeln!(
            md,
            "| `{}` | {} | `{}` | `{}` | {} | {} |",
            n.id,
            n.label.replace('|', "\\|"),
            n.kind.as_str(),
            service,
            parent.replace('|', "\\|"),
            cfg
        );
    }
    md.push('\n');
}
