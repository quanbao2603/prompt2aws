//! DTO types for restore-direction version history diff (`WLP-7`, WASM-clean).

use p2a_layout::LayoutResult;
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionDiffSummary {
    pub added_pages: Vec<String>,
    pub removed_pages: Vec<String>,
    pub updated_pages: Vec<String>,
    pub added_nodes: usize,
    pub removed_nodes: usize,
    pub updated_nodes: usize,
    pub added_containers: usize,
    pub removed_containers: usize,
    pub updated_containers: usize,
    pub added_edges: usize,
    pub removed_edges: usize,
    pub updated_edges: usize,
    pub layout_only_nodes: usize,
    pub layout_only_containers: usize,
    pub layout_only_edges: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageVersionDiff {
    pub page_id: String,
    pub page_name: String,
    pub status: String,
    pub added_node_ids: Vec<String>,
    pub removed_node_ids: Vec<String>,
    pub updated_node_ids: Vec<String>,
    pub added_container_ids: Vec<String>,
    pub removed_container_ids: Vec<String>,
    pub updated_container_ids: Vec<String>,
    pub added_edge_ids: Vec<String>,
    pub removed_edge_ids: Vec<String>,
    pub updated_edge_ids: Vec<String>,
    pub layout_only_node_ids: Vec<String>,
    pub layout_only_container_ids: Vec<String>,
    pub layout_only_edge_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionDiffBundle {
    pub document_id: String,
    pub live_revision: u64,
    pub version_id: String,
    pub version_revision: u64,
    pub summary: VersionDiffSummary,
    pub pages: Vec<PageVersionDiff>,
    pub snapshot_document: ArchitectureDocument,
    pub page_layouts: Vec<LayoutResult>,
    pub layout_unavailable_reason: Option<String>,
}

impl VersionDiffSummary {
    pub(crate) fn accumulate(&mut self, p: &PageVersionDiff) {
        match p.status.as_str() {
            "added" => self.added_pages.push(p.page_id.clone()),
            "removed" => self.removed_pages.push(p.page_id.clone()),
            "updated" => self.updated_pages.push(p.page_id.clone()),
            _ => {}
        }
        self.added_nodes += p.added_node_ids.len();
        self.removed_nodes += p.removed_node_ids.len();
        self.updated_nodes += p.updated_node_ids.len();
        self.added_containers += p.added_container_ids.len();
        self.removed_containers += p.removed_container_ids.len();
        self.updated_containers += p.updated_container_ids.len();
        self.added_edges += p.added_edge_ids.len();
        self.removed_edges += p.removed_edge_ids.len();
        self.updated_edges += p.updated_edge_ids.len();
        self.layout_only_nodes += p.layout_only_node_ids.len();
        self.layout_only_containers += p.layout_only_container_ids.len();
        self.layout_only_edges += p.layout_only_edge_ids.len();
    }
}
