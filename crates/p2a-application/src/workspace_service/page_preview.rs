//! Pure page change proposal preview construction (`add`/`rename`/`delete`) (`M1-3`, `S2-7`).

use std::collections::BTreeSet;

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::projection::PageProjections;
use p2a_schema::{
    canonicalize_document, check_document_limits, is_valid_stable_id, ArchitectureDocument,
    ArchitecturePage, DocumentLimits, FlowDirection, Topology, ValidationReport,
};
use serde_json::{json, Value};

use crate::validation_service::ValidationService;
use crate::ApplicationError;

const MAX_PREVIEW_PAGE_NAME_CHARS: usize = 120;

/// Action requested for non-mutating page change proposal preview (`PageCommands::preview_page_change`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePreviewAction {
    Add,
    Rename,
    Delete,
}

/// Request DTO for `PageCommands::preview_page_change`.
#[derive(Debug, Clone)]
pub struct PageChangePreviewRequest<'a> {
    pub action: PagePreviewAction,
    pub page_id: Option<&'a str>,
    pub page_name: Option<&'a str>,
    pub direction: Option<FlowDirection>,
}

/// Validated candidate outcome returned by `PageCommands::preview_page_change`.
#[derive(Debug, Clone)]
pub struct PageChangePreviewOutcome {
    pub candidate: ArchitectureDocument,
    pub validation: ValidationReport,
    pub target_page_id: String,
    pub patch_summary: String,
    pub has_destructive_deletes: bool,
    pub affected_elements: usize,
    pub deleted_elements: Value,
}

pub(crate) fn build_validated_page_change_preview(
    doc: &ArchitectureDocument,
    req: &PageChangePreviewRequest<'_>,
    validator: &ValidationService,
) -> Result<PageChangePreviewOutcome, ApplicationError> {
    let (
        candidate,
        target_page_id,
        patch_summary,
        has_destructive_deletes,
        affected_elements,
        deleted_elements,
    ) = match req.action {
        PagePreviewAction::Add => build_add_page_preview(doc, req)?,
        PagePreviewAction::Rename => build_rename_page_preview(doc, req)?,
        PagePreviewAction::Delete => build_delete_page_preview(doc, req)?,
    };
    let candidate = canonicalize_document(&candidate);
    check_document_limits(&candidate, DocumentLimits::default())?;
    let validation = validator.validate_document_default(&candidate);
    Ok(PageChangePreviewOutcome {
        candidate,
        validation,
        target_page_id,
        patch_summary,
        has_destructive_deletes,
        affected_elements,
        deleted_elements,
    })
}

fn validate_preview_page_name(raw: Option<&str>) -> Result<String, ApplicationError> {
    let trimmed = raw.map(str::trim).unwrap_or("");
    let char_len = trimmed.chars().count();
    if trimmed.is_empty()
        || char_len > MAX_PREVIEW_PAGE_NAME_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_PAGE_NAME",
            message: format!(
                "page_name must be 1..={MAX_PREVIEW_PAGE_NAME_CHARS} printable characters"
            ),
        });
    }
    Ok(trimmed.to_string())
}

fn require_preview_page_id(raw: Option<&str>) -> Result<String, ApplicationError> {
    let pid = raw.map(str::trim).unwrap_or("");
    if pid.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "MISSING_PAGE_ID",
            message: "page_id is required for rename and delete actions".to_string(),
        });
    }
    Ok(pid.to_string())
}

fn build_add_page_preview(
    doc: &ArchitectureDocument,
    req: &PageChangePreviewRequest<'_>,
) -> Result<(ArchitectureDocument, String, String, bool, usize, Value), ApplicationError> {
    let page_name = validate_preview_page_name(req.page_name)?;
    let direction = req.direction.unwrap_or(FlowDirection::Lr);
    let existing_ids: BTreeSet<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
    let new_page_id = match req.page_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(explicit) => {
            if !is_valid_stable_id(explicit) {
                return Err(ApplicationError::InvalidInput {
                    code: "INVALID_PAGE_ID",
                    message: format!("invalid stable page_id '{explicit}'"),
                });
            }
            if existing_ids.contains(explicit) {
                return Err(ApplicationError::Conflict {
                    code: "DUPLICATE_PAGE_ID",
                    message: format!("page '{explicit}' already exists"),
                });
            }
            explicit.to_string()
        }
        None => {
            let mut idx = doc.pages.len().saturating_add(1).max(1);
            loop {
                let candidate_id = format!("page_{idx}");
                if !existing_ids.contains(candidate_id.as_str()) {
                    break candidate_id;
                }
                idx = idx.saturating_add(1);
            }
        }
    };
    let profiles = doc
        .pages
        .first()
        .map(|p| p.profiles.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| vec!["aws".to_string()]);
    let mut candidate = doc.clone();
    candidate.pages.push(ArchitecturePage {
        id: new_page_id.clone(),
        name: page_name.clone(),
        direction,
        profiles,
        topology: Topology::default(),
        layout_overrides: LayoutOverrides::default(),
        projections: PageProjections::default(),
    });
    Ok((
        candidate,
        new_page_id.clone(),
        format!("Add page '{page_name}' ({new_page_id})"),
        false,
        1,
        Value::Null,
    ))
}

fn build_rename_page_preview(
    doc: &ArchitectureDocument,
    req: &PageChangePreviewRequest<'_>,
) -> Result<(ArchitectureDocument, String, String, bool, usize, Value), ApplicationError> {
    let page_id = require_preview_page_id(req.page_id)?;
    let page_name = validate_preview_page_name(req.page_name)?;
    let Some(idx) = doc.pages.iter().position(|p| p.id == page_id) else {
        return Err(ApplicationError::PageNotFound { page_id });
    };
    let mut candidate = doc.clone();
    candidate.pages[idx].name = page_name.clone();
    Ok((
        candidate,
        page_id.clone(),
        format!("Rename page '{page_id}' to '{page_name}'"),
        false,
        1,
        Value::Null,
    ))
}

fn build_delete_page_preview(
    doc: &ArchitectureDocument,
    req: &PageChangePreviewRequest<'_>,
) -> Result<(ArchitectureDocument, String, String, bool, usize, Value), ApplicationError> {
    let page_id = require_preview_page_id(req.page_id)?;
    let Some(idx) = doc.pages.iter().position(|p| p.id == page_id) else {
        return Err(ApplicationError::PageNotFound { page_id });
    };
    if doc.pages.len() <= 1 {
        return Err(ApplicationError::InvalidInput {
            code: "CANNOT_DELETE_SOLE_PAGE",
            message: "cannot delete the sole remaining page of a document".to_string(),
        });
    }
    let target = &doc.pages[idx];
    let containers = target.topology.containers.len();
    let nodes = target.topology.nodes.len();
    let edges = target.topology.edges.len();
    let annotations = target.topology.annotations.len();
    let total_elements = containers
        .saturating_add(nodes)
        .saturating_add(edges)
        .saturating_add(annotations);
    let has_destructive_deletes = total_elements > 0;
    let removed_name = target.name.clone();
    let mut candidate = doc.clone();
    candidate.pages.remove(idx);
    Ok((
        candidate,
        page_id.clone(),
        format!("Delete page '{removed_name}' ({page_id})"),
        has_destructive_deletes,
        total_elements.max(1),
        json!({
            "containers": containers,
            "nodes": nodes,
            "edges": edges,
            "annotations": annotations,
            "total": total_elements,
        }),
    ))
}
