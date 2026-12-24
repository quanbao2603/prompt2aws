//! Pure-Rust Mermaid importer (`flowchart`/`graph` + `sequenceDiagram`).
//!
//! Zero OS/network/clock dependencies (Gate 1 pure core). Auto-matches AWS service labels
//! against the canonical [`CatalogRegistry`] and reports non-blocking warnings for unmapped nodes.

mod catalog_match;
mod parsers;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, EdgeRelation, EdgeSemanticStyle, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::{ExportFidelity, PageProjections};
use p2a_schema::{CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

use crate::error::ExportError;
use crate::report::{ExportWarning, ImportOutput, ImportSummary};

/// Maximum Mermaid input size accepted (`512 KiB`).
pub const MAX_MERMAID_INPUT_BYTES: usize = 512 * 1024;
/// Default maximum parsed Mermaid elements (nodes + containers + edges).
pub const DEFAULT_MAX_MERMAID_ELEMENTS: usize = 500;
/// Non-blocking warning code emitted when a Mermaid node cannot be matched to a catalog service.
pub const IMPORT_MERMAID_UNMAPPED_NODE: &str = "IMPORT_MERMAID_UNMAPPED_NODE";

/// Options controlling Mermaid import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MermaidImportOptions {
    pub document_id: String,
    pub page_name: String,
    pub max_elements: usize,
}

impl Default for MermaidImportOptions {
    fn default() -> Self {
        Self {
            document_id: "imported-mermaid".to_string(),
            page_name: "Mermaid Import".to_string(),
            max_elements: DEFAULT_MAX_MERMAID_ELEMENTS,
        }
    }
}

fn sanitize_id(raw: &str, fallback: &str, used: &mut BTreeSet<String>) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    let base = if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    };
    if used.insert(base.clone()) {
        return base;
    }
    let mut idx = 2usize;
    loop {
        let cand = format!("{base}_{idx}");
        if used.insert(cand.clone()) {
            return cand;
        }
        idx = idx.saturating_add(1);
    }
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    let unquoted = t
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(t);
    unquoted.replace("#quot;", "\"").trim().to_string()
}

fn infer_container_kind(label: &str) -> ContainerKind {
    let l = label.to_ascii_lowercase();
    if l.contains("vpc") {
        ContainerKind::Vpc
    } else if l.contains("public subnet") || l.contains("public-subnet") {
        ContainerKind::PublicSubnet
    } else if l.contains("private subnet") || l.contains("private-subnet") || l.contains("subnet") {
        ContainerKind::PrivateSubnet
    } else if l.contains("availability zone") || l.contains("az ") || l == "az" {
        ContainerKind::AvailabilityZone
    } else if l.contains("region") {
        ContainerKind::Region
    } else if l.contains("account") {
        ContainerKind::AwsAccount
    } else if l.contains("security group") || l.contains("sg") {
        ContainerKind::SecurityGroup
    } else {
        ContainerKind::ComponentGroup
    }
}

fn parse_direction(token: Option<&str>) -> FlowDirection {
    match token.map(|s| s.trim().to_ascii_uppercase()).as_deref() {
        Some("TD") | Some("TB") => FlowDirection::Tb,
        Some("RL") => FlowDirection::Rl,
        Some("BT") => FlowDirection::Bt,
        _ => FlowDirection::Lr,
    }
}

pub(crate) struct ParseState<'a> {
    pub(crate) registry: &'a CatalogRegistry,
    pub(crate) max_elements: usize,
    pub(crate) used_ids: BTreeSet<String>,
    pub(crate) containers: Vec<Container>,
    pub(crate) container_ids: BTreeMap<String, String>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) node_ids: BTreeMap<String, (String, String)>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) warnings: Vec<ExportWarning>,
    pub(crate) container_stack: Vec<String>,
    pub(crate) used_edge_ids: BTreeSet<String>,
}

impl<'a> ParseState<'a> {
    pub(crate) fn new(registry: &'a CatalogRegistry, max_elements: usize) -> Self {
        Self {
            registry,
            max_elements,
            used_ids: BTreeSet::new(),
            containers: Vec::new(),
            container_ids: BTreeMap::new(),
            nodes: Vec::new(),
            node_ids: BTreeMap::new(),
            edges: Vec::new(),
            warnings: Vec::new(),
            container_stack: Vec::new(),
            used_edge_ids: BTreeSet::new(),
        }
    }

    pub(crate) fn check_limit(&self, ordinal: usize) -> Result<(), ExportError> {
        if ordinal > self.max_elements {
            return Err(ExportError::LimitExceeded {
                limit: "mermaid_elements",
                actual: ordinal,
                max: self.max_elements,
            });
        }
        Ok(())
    }

    pub(crate) fn ensure_node(
        &mut self,
        raw_id: &str,
        raw_label: Option<&str>,
    ) -> Result<String, ExportError> {
        if let Some((canon_id, _)) = self.node_ids.get(raw_id) {
            return Ok(canon_id.clone());
        }
        let ordinal = self.nodes.len() + self.containers.len() + self.edges.len() + 1;
        self.check_limit(ordinal)?;
        let label = raw_label
            .map(strip_quotes)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| raw_id.to_string());
        let canon_id = sanitize_id(raw_id, "node", &mut self.used_ids);

        let matched = catalog_match::keyword_catalog_match(&label, self.registry);
        let (kind, catalog_ref) = match matched {
            Some(entry) => {
                let kind = if entry.slug == "users" {
                    NodeKind::Actor
                } else if entry.slug.contains("storage")
                    || entry.slug.contains("dynamo")
                    || entry.slug.contains("rds")
                {
                    NodeKind::Database
                } else if entry.slug.contains("queue") || entry.slug.contains("notification") {
                    NodeKind::Queue
                } else {
                    NodeKind::Service
                };
                (kind, Some(catalog_match::catalog_ref_from_entry(entry)))
            }
            None => {
                self.warnings.push(ExportWarning::warning(
                    IMPORT_MERMAID_UNMAPPED_NODE,
                    Some(canon_id.clone()),
                    format!(
                        "Mermaid node '{label}' did not match an AWS catalog service; imported as generic node"
                    ),
                ));
                (NodeKind::Service, None)
            }
        };

        let parent = self.container_stack.last().cloned();
        self.nodes.push(Node {
            id: canon_id.clone(),
            kind,
            label: label.clone(),
            subtitle: None,
            parent,
            catalog_ref,
            icon_ref: None,
            metadata: BTreeMap::new(),
            iac: None,
            pricing: None,
            simulation: None,
            aws_ref: None,
            custom_data: BTreeMap::new(),
        });
        self.node_ids
            .insert(raw_id.to_string(), (canon_id.clone(), label));
        Ok(canon_id)
    }

    pub(crate) fn push_subgraph(
        &mut self,
        raw_id: &str,
        raw_label: &str,
    ) -> Result<(), ExportError> {
        if let Some(existing) = self.container_ids.get(raw_id) {
            self.container_stack.push(existing.clone());
            return Ok(());
        }
        let ordinal = self.nodes.len() + self.containers.len() + self.edges.len() + 1;
        self.check_limit(ordinal)?;
        let canon_id = sanitize_id(raw_id, "group", &mut self.used_ids);
        let label = strip_quotes(raw_label);
        let kind = infer_container_kind(&label);
        let parent = self.container_stack.last().cloned();
        self.containers.push(Container {
            id: canon_id.clone(),
            kind,
            label,
            subtitle: None,
            parent,
            icon_ref: None,
            border_style: None,
            metadata: BTreeMap::new(),
            iac: None,
            aws_ref: None,
        });
        self.container_ids
            .insert(raw_id.to_string(), canon_id.clone());
        self.container_stack.push(canon_id);
        Ok(())
    }

    pub(crate) fn add_edge(
        &mut self,
        from_raw: &str,
        to_raw: &str,
        label: Option<&str>,
        dashed: bool,
    ) -> Result<(), ExportError> {
        let from = self.ensure_node(from_raw, None)?;
        let to = self.ensure_node(to_raw, None)?;
        let ordinal = self.nodes.len() + self.containers.len() + self.edges.len() + 1;
        self.check_limit(ordinal)?;
        let edge_id = sanitize_id(&format!("e_{from}_{to}"), "edge", &mut self.used_edge_ids);
        let clean_label = label.map(strip_quotes).filter(|s| !s.is_empty());
        self.edges.push(Edge {
            id: edge_id,
            from,
            to,
            label: clean_label,
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(EdgeRelation::Traffic),
            style: if dashed {
                Some(EdgeSemanticStyle {
                    dashed: true,
                    animated: false,
                    emphasis: None,
                })
            } else {
                None
            },
            iac_dependency: None,
            simulation_action: None,
        });
        Ok(())
    }
}

/// Imports Mermaid source (`flowchart`/`graph` or `sequenceDiagram`) into a canonical preview document.
pub fn import_mermaid(
    input: &str,
    registry: &CatalogRegistry,
    options: &MermaidImportOptions,
) -> Result<ImportOutput, ExportError> {
    if input.len() > MAX_MERMAID_INPUT_BYTES {
        return Err(ExportError::LimitExceeded {
            limit: "mermaid_input_bytes",
            actual: input.len(),
            max: MAX_MERMAID_INPUT_BYTES,
        });
    }
    if input.trim().is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "Mermaid input is empty".to_string(),
        });
    }

    let lower_start = input.trim_start().to_ascii_lowercase();
    let (state, direction) = if lower_start.starts_with("sequencediagram") {
        (
            parsers::parse_sequence(input, registry, options)?,
            FlowDirection::Lr,
        )
    } else {
        parsers::parse_flowchart(input, registry, options)?
    };

    let summary = ImportSummary {
        containers_mapped: state.containers.len(),
        nodes_mapped: state.nodes.len(),
        edges_mapped: state.edges.len(),
        annotations_mapped: 0,
        opaque_cells_preserved: 0,
        opaque_pages_preserved: 0,
        cells_skipped: state.warnings.len(),
    };

    let page = ArchitecturePage {
        id: "page_main".to_string(),
        name: options.page_name.clone(),
        direction,
        profiles: vec!["aws".to_string()],
        topology: Topology {
            containers: state.containers,
            nodes: state.nodes,
            edges: state.edges,
            annotations: Vec::new(),
        },
        layout_overrides: Default::default(),
        projections: PageProjections::default(),
    };

    let doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: options.document_id.clone(),
            title: options.page_name.clone(),
            description: None,
            default_region: None,
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![page],
        profiles: DocumentProfiles::default(),
        extensions: BTreeMap::new(),
    };

    let mut fidelity_note = String::new();
    let _ = write!(
        fidelity_note,
        "Mermaid preview: {} container(s), {} node(s), {} edge(s)",
        summary.containers_mapped, summary.nodes_mapped, summary.edges_mapped
    );

    Ok(ImportOutput {
        document: doc,
        fidelity: ExportFidelity::Lossy,
        summary,
        warnings: state.warnings,
        requires_approval: true,
    })
}
