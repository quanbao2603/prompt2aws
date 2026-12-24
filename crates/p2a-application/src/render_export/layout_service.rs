//! Pure architecture validation & deterministic compound layout service (`S2-3`).

use std::sync::Arc;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult, TextMeasurer};
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::{canonicalize_document, fingerprint_full, ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use super::layout_cache::LruLayoutCache;
use crate::ApplicationError;

/// Request DTO for the `RenderArchitecture` use case.
#[derive(Debug, Clone, Default)]
pub struct RenderArchitectureRequest {
    /// Specific page ID to lay out; if `None`, lays out all pages in canonical order.
    pub page_id: Option<String>,
    pub validator_options: ValidatorOptions,
    pub layout_options: LayoutOptions,
}

/// Output DTO of the `RenderArchitecture` use case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderArchitectureResult {
    pub validation: ValidationReport,
    pub layouts: Vec<LayoutResult>,
}

/// Application service coordinating architecture validation and deterministic layout.
#[derive(Debug)]
pub struct LayoutService<'a> {
    catalog: &'a CatalogRegistry,
    cache: Option<Arc<LruLayoutCache>>,
}

impl<'a> LayoutService<'a> {
    /// Constructs a stateless `LayoutService` without an instance LRU layout cache.
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self {
            catalog,
            cache: None,
        }
    }

    /// Constructs a `LayoutService` backed by an injected `AppContainer` / `AppServices` [`LruLayoutCache`].
    pub fn with_cache(catalog: &'a CatalogRegistry, cache: Arc<LruLayoutCache>) -> Self {
        Self {
            catalog,
            cache: Some(cache),
        }
    }

    /// Validates `doc` via `p2a-validator` first, then computes deterministic layout.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with(doc, request, &ApproxTextMeasurer, &|| false)
    }

    pub fn render_architecture_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with_cancellable(doc, request, &ApproxTextMeasurer, cancel)
    }

    pub fn render_architecture_with_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with(doc, request, measurer, &|| cancel.is_cancelled())
    }

    pub fn render_architecture_with(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let validation =
            ArchitectureValidator::new(self.catalog).validate(doc, request.validator_options);
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }
        let layouts = compute_or_load_cached_layouts(
            self.catalog,
            self.cache.as_deref(),
            doc,
            request.page_id.as_deref(),
            &request.layout_options,
            measurer,
            should_cancel,
        )?;
        Ok(RenderArchitectureResult {
            validation,
            layouts,
        })
    }
}

pub(crate) struct ValidateAndLayoutPageRequest<'a> {
    pub catalog: &'a CatalogRegistry,
    pub cache: Option<&'a LruLayoutCache>,
    pub doc: &'a ArchitectureDocument,
    pub page_id: Option<&'a str>,
    pub validator_options: ValidatorOptions,
    pub layout_options: &'a LayoutOptions,
    pub measurer: &'a dyn TextMeasurer,
    pub should_cancel: &'a dyn Fn() -> bool,
}

pub(crate) fn validate_and_layout_page(
    req: ValidateAndLayoutPageRequest<'_>,
) -> Result<(ValidationReport, LayoutResult), ApplicationError> {
    let ValidateAndLayoutPageRequest {
        catalog,
        cache,
        doc,
        page_id,
        validator_options,
        layout_options,
        measurer,
        should_cancel,
    } = req;
    let resolved = page_id
        .map(str::to_string)
        .or_else(|| doc.pages.first().map(|p| p.id.clone()))
        .ok_or(ApplicationError::PageNotFound {
            page_id: "<first>".into(),
        })?;
    let validation = ArchitectureValidator::new(catalog).validate(doc, validator_options);
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    let mut layouts = compute_or_load_cached_layouts(
        catalog,
        cache,
        doc,
        Some(&resolved),
        layout_options,
        measurer,
        should_cancel,
    )?;
    let layout = layouts
        .pop()
        .ok_or(ApplicationError::PageNotFound { page_id: resolved })?;
    Ok((validation, layout))
}

pub(crate) fn compute_or_load_cached_layouts(
    catalog: &CatalogRegistry,
    cache: Option<&LruLayoutCache>,
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Vec<LayoutResult>, ApplicationError> {
    let check_cancel = || {
        (!should_cancel())
            .then_some(())
            .ok_or_else(|| ApplicationError::Port(PortError::cancelled()))
    };
    check_cancel()?;
    options.validate()?;
    let canonical = canonicalize_document(doc);
    let fp = fingerprint_full(&canonical)?;
    let opt_hash = options.canonical_hash()?;
    let cat_hash = catalog.content_hash().to_string();
    let target_ids: Vec<String> = page_id
        .map(|p| vec![p.to_string()])
        .unwrap_or_else(|| canonical.pages.iter().map(|p| p.id.clone()).collect());
    let mut results = Vec::with_capacity(target_ids.len());
    for pid in target_ids {
        check_cancel()?;
        let key = (fp.clone(), pid.clone(), opt_hash.clone(), cat_hash.clone());
        if let Some(hit) = cache.and_then(|c| c.get(&key)) {
            check_cancel()?;
            results.push(hit);
            continue;
        }
        let res = layout_page(&canonical, &pid, options, measurer, should_cancel)?;
        check_cancel()?;
        if let Some(c) = cache {
            c.put(key, res.clone());
        }
        results.push(res);
    }
    Ok(results)
}
