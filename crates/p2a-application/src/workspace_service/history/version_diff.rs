//! Restore-direction version history diff and best-effort layout preview (`WLP-7`, pure core).

use std::collections::{BTreeMap, BTreeSet};

use p2a_layout::LayoutResult;
use p2a_ports::PortErrorCategory;
use p2a_schema::{canonicalize_document, ArchitectureDocument, ArchitecturePage};
use serde::{Deserialize, Serialize};

use crate::workspace_service::VersionHistoryService;
use crate::{ApplicationError, CatalogService, LayoutService, RenderArchitectureRequest};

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

impl<'a> VersionHistoryService<'a> {
    /// Computes a restore-direction diff (`live_doc` -> `snapshot_doc`) and best-effort layouts
    /// for `version_id` without mutating any stored document.
    pub fn diff_version_against_live(
        &self,
        document_id: &str,
        version_id: &str,
        catalog: &CatalogService,
    ) -> Result<VersionDiffBundle, ApplicationError> {
        let Some(live_raw) = self
            .lifecycle
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{document_id}' not found"),
            });
        };
        let snapshot = match self
            .lifecycle
            .versions
            .get_version_snapshot(document_id, version_id)
        {
            Ok(Some(snap)) => snap,
            Ok(None) => {
                return Err(ApplicationError::NotFound {
                    code: "VERSION_NOT_FOUND",
                    message: format!(
                        "version '{version_id}' not found for document '{document_id}'"
                    ),
                });
            }
            Err(err) if err.category == PortErrorCategory::NotSupported => {
                return Err(ApplicationError::InvalidInput {
                    code: "VERSION_SNAPSHOT_UNSUPPORTED",
                    message: err.message,
                });
            }
            Err(err) => return Err(ApplicationError::Port(err)),
        };

        let live_doc = canonicalize_document(&live_raw);
        let snapshot_doc = canonicalize_document(&snapshot.document);
        let (summary, pages) = compute_document_diff(&live_doc, &snapshot_doc);
        let snap = catalog.snapshot();
        let (page_layouts, layout_unavailable_reason) = match LayoutService::new(&snap)
            .render_architecture(&snapshot_doc, &RenderArchitectureRequest::default())
        {
            Ok(res) => (res.layouts, None),
            Err(ApplicationError::ValidationBlocked { report }) => (
                Vec::new(),
                Some(format!(
                    "VALIDATION_BLOCKED: {} blocking validation error(s)",
                    report.errors().count()
                )),
            ),
            Err(err) => (Vec::new(), Some(format!("{}: {err}", err.error_code()))),
        };
        Ok(VersionDiffBundle {
            document_id: document_id.to_string(),
            live_revision: live_doc.document_revision,
            version_id: version_id.to_string(),
            version_revision: snapshot.meta.document_revision,
            summary,
            pages,
            snapshot_document: snapshot_doc,
            page_layouts,
            layout_unavailable_reason,
        })
    }
}

fn compute_document_diff(
    live_doc: &ArchitectureDocument,
    snapshot_doc: &ArchitectureDocument,
) -> (VersionDiffSummary, Vec<PageVersionDiff>) {
    let live_map: BTreeMap<&str, &ArchitecturePage> =
        live_doc.pages.iter().map(|p| (p.id.as_str(), p)).collect();
    let snap_map: BTreeMap<&str, &ArchitecturePage> = snapshot_doc
        .pages
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    let mut pages: Vec<PageVersionDiff> = snapshot_doc
        .pages
        .iter()
        .map(|sp| match live_map.get(sp.id.as_str()) {
            Some(lp) => diff_matched_pages(lp, sp),
            None => diff_unmatched_page(sp, true),
        })
        .collect();
    for lp in &live_doc.pages {
        if !snap_map.contains_key(lp.id.as_str()) {
            pages.push(diff_unmatched_page(lp, false));
        }
    }
    let mut s = VersionDiffSummary::default();
    for p in &pages {
        s.accumulate(p);
    }
    (s, pages)
}

fn diff_unmatched_page(page: &ArchitecturePage, added: bool) -> PageVersionDiff {
    let nodes: Vec<String> = page.topology.nodes.iter().map(|n| n.id.clone()).collect();
    let ctrs: Vec<String> = page
        .topology
        .containers
        .iter()
        .map(|c| c.id.clone())
        .collect();
    let edges: Vec<String> = page.topology.edges.iter().map(|e| e.id.clone()).collect();
    let mut out = PageVersionDiff {
        page_id: page.id.clone(),
        page_name: page.name.clone(),
        status: if added { "added" } else { "removed" }.to_string(),
        ..Default::default()
    };
    if added {
        out.added_node_ids = nodes;
        out.added_container_ids = ctrs;
        out.added_edge_ids = edges;
    } else {
        out.removed_node_ids = nodes;
        out.removed_container_ids = ctrs;
        out.removed_edge_ids = edges;
    }
    out
}

#[derive(Default)]
struct EntityDiff(Vec<String>, Vec<String>, Vec<String>, Vec<String>);

impl EntityDiff {
    fn any(&self) -> bool {
        !(self.0.is_empty() && self.1.is_empty() && self.2.is_empty() && self.3.is_empty())
    }
}

fn diff_matched_pages(live: &ArchitecturePage, snap: &ArchitecturePage) -> PageVersionDiff {
    let n = diff_entities(
        live.topology.nodes.iter().map(|x| (x.id.as_str(), x)),
        snap.topology.nodes.iter().map(|x| (x.id.as_str(), x)),
        &live.layout_overrides.nodes,
        &snap.layout_overrides.nodes,
    );
    let c = diff_entities(
        live.topology.containers.iter().map(|x| (x.id.as_str(), x)),
        snap.topology.containers.iter().map(|x| (x.id.as_str(), x)),
        &live.layout_overrides.containers,
        &snap.layout_overrides.containers,
    );
    let e = diff_entities(
        live.topology.edges.iter().map(|x| (x.id.as_str(), x)),
        snap.topology.edges.iter().map(|x| (x.id.as_str(), x)),
        &live.layout_overrides.edges,
        &snap.layout_overrides.edges,
    );
    let changed = n.any()
        || c.any()
        || e.any()
        || live.name != snap.name
        || live.direction != snap.direction
        || live.profiles != snap.profiles
        || live.topology.annotations != snap.topology.annotations
        || live.layout_overrides != snap.layout_overrides;
    PageVersionDiff {
        page_id: snap.id.clone(),
        page_name: snap.name.clone(),
        status: if changed { "updated" } else { "unchanged" }.to_string(),
        added_node_ids: n.0,
        removed_node_ids: n.1,
        updated_node_ids: n.2,
        layout_only_node_ids: n.3,
        added_container_ids: c.0,
        removed_container_ids: c.1,
        updated_container_ids: c.2,
        layout_only_container_ids: c.3,
        added_edge_ids: e.0,
        removed_edge_ids: e.1,
        updated_edge_ids: e.2,
        layout_only_edge_ids: e.3,
    }
}

fn diff_entities<'a, E: PartialEq + 'a, L: PartialEq>(
    live_items: impl Iterator<Item = (&'a str, &'a E)>,
    snap_items: impl Iterator<Item = (&'a str, &'a E)>,
    live_ov: &'a BTreeMap<String, L>,
    snap_ov: &'a BTreeMap<String, L>,
) -> EntityDiff {
    let live_map: BTreeMap<&str, &E> = live_items.collect();
    let snap_map: BTreeMap<&str, &E> = snap_items.collect();
    let all_ids: BTreeSet<&str> = live_map.keys().chain(snap_map.keys()).copied().collect();
    let mut out = EntityDiff::default();
    for id in all_ids {
        match (live_map.get(id), snap_map.get(id)) {
            (None, Some(_)) => out.0.push(id.to_string()),
            (Some(_), None) => out.1.push(id.to_string()),
            (Some(l), Some(s)) if *l != *s => out.2.push(id.to_string()),
            (Some(_), Some(_)) if live_ov.get(id) != snap_ov.get(id) => out.3.push(id.to_string()),
            _ => {}
        }
    }
    out
}
