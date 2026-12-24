//! Shared DTOs and ID hygiene helpers for `add_element_atomic` and `auto_layout_atomic`.

use std::collections::BTreeSet;

use p2a_layout::LayoutResult;
use p2a_ports::{DocumentSummary, DocumentVersionSummary};
use p2a_schema::layout::Point2D;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, ValidationReport};
use serde::{Deserialize, Serialize};

/// Discriminator for `add_element_atomic`: adds either a service/resource node or an AWS container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddElementType {
    Node,
    Container,
}

/// Optional quick-connect source node and edge label when branching a new node from an existing one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickConnectFrom {
    pub source_node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_label: Option<String>,
}

/// Request DTO for `add_element_atomic` (`POST /api/v1/documents/{id}/commands/add-element`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddElementRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub page_id: Option<String>,
    pub element_type: AddElementType,
    #[serde(default)]
    pub catalog_entry_id: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub container_kind: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub preferred_parent_id: Option<String>,
    #[serde(default)]
    pub quick_connect_from: Option<QuickConnectFrom>,
    #[serde(default)]
    pub pin_position: Option<Point2D>,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Result DTO of `add_element_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddElementResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub added_id: String,
    pub added_type: AddElementType,
    pub added_edge_id: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Request DTO for `auto_layout_atomic` (`POST /api/v1/documents/{id}/commands/auto-layout`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoLayoutRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default = "default_true")]
    pub adopt_visual_containment: bool,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Result DTO of `auto_layout_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoLayoutResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub adopted_count: usize,
}

pub(crate) struct AddedElementOutcome {
    pub added_id: String,
    pub added_edge_id: Option<String>,
    pub summary_text: String,
    pub validation: ValidationReport,
}

pub(crate) fn collect_page_ids(page: &ArchitecturePage) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for c in &page.topology.containers {
        ids.insert(c.id.clone());
    }
    for n in &page.topology.nodes {
        ids.insert(n.id.clone());
    }
    for e in &page.topology.edges {
        ids.insert(e.id.clone());
    }
    for a in &page.topology.annotations {
        ids.insert(a.id.clone());
    }
    ids
}

pub(crate) fn sanitize_id_base(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    if trimmed.as_bytes()[0].is_ascii_alphabetic() {
        trimmed.to_string()
    } else {
        format!("{fallback}_{trimmed}")
            .chars()
            .take(max_len)
            .collect()
    }
}

pub(crate) fn next_indexed_id(base: &str, existing: &BTreeSet<String>) -> String {
    let mut idx = 1usize;
    loop {
        let candidate = format!("{base}_{idx}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}
