//! DTOs for atomic single-revision duplicate & cross-page paste (`F-R17-05`).

use std::collections::BTreeMap;

use p2a_layout::LayoutResult;
use p2a_ports::{DocumentSummary, DocumentVersionSummary};
use p2a_schema::{ArchitectureDocument, Container, Edge, Node, ValidationReport};
use serde::{Deserialize, Serialize};

fn default_offset() -> f64 {
    40.0
}

fn default_paste_count() -> u32 {
    1
}

/// Optional pin position & size for a copied element (`F-R17-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicatePinRect {
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
}

/// Full canonical clipboard snapshot carrying unstripped Rust `Container`, `Node`, `Edge`,
/// and optional `pin_positions` for cross-page or in-page paste (`F-R17-05`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DuplicateSnapshotPayload {
    #[serde(default)]
    pub containers: Vec<Container>,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub pin_positions: BTreeMap<String, DuplicatePinRect>,
}

/// Request DTO for `duplicate_elements_atomic` (`POST /api/v1/documents/{id}/commands/duplicate`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateElementsRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub source_page_id: Option<String>,
    #[serde(default)]
    pub target_page_id: Option<String>,
    #[serde(default)]
    pub selected_container_ids: Vec<String>,
    #[serde(default)]
    pub selected_node_ids: Vec<String>,
    #[serde(default)]
    pub snapshot: Option<DuplicateSnapshotPayload>,
    #[serde(default = "default_offset")]
    pub offset_x: f64,
    #[serde(default = "default_offset")]
    pub offset_y: f64,
    #[serde(default = "default_paste_count")]
    pub paste_count: u32,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatedElementType {
    Node,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicatedElementRef {
    #[serde(rename = "type")]
    pub element_type: DuplicatedElementType,
    pub id: String,
}

/// Result DTO of `duplicate_elements_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateElementsResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub duplicated_ids: Vec<DuplicatedElementRef>,
    pub duplicated_edge_ids: Vec<String>,
    pub id_map: BTreeMap<String, String>,
    pub fidelity_warnings: Vec<String>,
}
