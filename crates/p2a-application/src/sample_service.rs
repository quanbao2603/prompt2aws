//! Canonical sample architecture catalog and YAML/JSON/Draw.io import orchestration (`P0-6`, `P1-3`).
//!
//! Centralizes the 7 built-in AWS templates (`blank` + 6 named AWS architectures), collision-safe blank/copy creation, example reset,
//! validated `.p2a.yaml`/`.p2a.json` import, and Draw.io preview import so inbound apps never
//! duplicate sample strings or validation logic. Pure core (zero OS, network, or runtime dependencies).

use std::sync::Arc;

use p2a_ports::{ApprovalActor, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{canonicalize_document, parse_yaml_with_report, ArchitectureDocument};

use crate::catalog_service::CatalogService;
pub use crate::document_import::{ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest};
pub use crate::sample_templates::SampleTemplateSpec;
use crate::sample_templates::{
    ensure_example_tags, infer_sample_key_from_doc, resolve_sample_spec, CANONICAL_SAMPLE_KEYS,
};
use crate::workspace_service::{DocumentLifecycleService, ValidatedDocumentCommitRequest};
use crate::{ApplicationError, LayoutService, RenderArchitectureRequest, RenderArchitectureResult};

/// Request DTO for creating or resetting a document from a built-in sample template.
#[derive(Debug, Clone)]
pub struct CreateFromSampleRequest {
    pub sample_id: String,
    pub document_id: Option<String>,
    pub title: Option<String>,
}

/// Result of creating, resetting, or cloning a sample/workspace document.
#[derive(Debug, Clone)]
pub struct SampleDocumentOutcome {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub rendered: RenderArchitectureResult,
    pub is_example: bool,
}

/// Application service managing canonical AWS sample architectures and document imports.
#[derive(Debug, Clone)]
pub struct SampleDocumentService {
    catalog: Arc<CatalogService>,
}

impl SampleDocumentService {
    pub fn new(catalog: Arc<CatalogService>) -> Self {
        Self { catalog }
    }

    pub fn list_sample_keys() -> &'static [&'static str] {
        CANONICAL_SAMPLE_KEYS
    }

    pub fn resolve_sample(sample_id: &str) -> Option<SampleTemplateSpec> {
        resolve_sample_spec(sample_id)
    }

    pub fn infer_sample_key(doc: &ArchitectureDocument) -> Option<String> {
        infer_sample_key_from_doc(doc)
    }

    /// Parses and canonicalizes a built-in sample template without touching persistence (pure core).
    pub fn parse_sample(
        sample_id: &str,
    ) -> Result<(SampleTemplateSpec, ArchitectureDocument), ApplicationError> {
        let Some(spec) = Self::resolve_sample(sample_id) else {
            return Err(ApplicationError::InvalidInput {
                code: "UNKNOWN_SAMPLE",
                message: format!(
                    "unknown sample_id '{sample_id}'; expected blank | aws_workload_discovery | ha_three_tier | event_driven_eda | logical_architecture | shorthand_single_page | serverless_incident_remediation"
                ),
            });
        };
        let (mut doc, _) = parse_yaml_with_report(spec.raw_yaml)?;
        if spec.is_example {
            ensure_example_tags(&mut doc, spec.key);
        }
        Ok((spec, canonicalize_document(&doc)))
    }

    /// Creates a new persisted workspace document strictly via `expected_revision = None`
    /// (fails with `PortErrorCategory::Conflict` if `document_id` already exists).
    pub fn create_from_sample_create_only(
        &self,
        lifecycle: &DocumentLifecycleService<'_>,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        let _lease = lifecycle.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (spec, mut doc) = Self::parse_sample(&req.sample_id)?;
        if let Some(id) = req.document_id.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        }
        if let Some(title) = req.title.filter(|s| !s.trim().is_empty()) {
            doc.meta.title = title;
        }
        if spec.is_example {
            ensure_example_tags(&mut doc, spec.key);
        }
        doc.document_revision = 0;
        let doc = canonicalize_document(&doc);
        let save_summary = if spec.is_example {
            format!("Created AWS example ({})", spec.key)
        } else {
            "Created new blank AWS project".to_string()
        };
        let (summary, version) =
            lifecycle.commit_validated_document_internal(ValidatedDocumentCommitRequest {
                expected_revision: None,
                doc: &doc,
                actor,
                summary: &save_summary,
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            })?;
        let snap = self.catalog.snapshot();
        let rendered = LayoutService::new(&snap)
            .render_architecture(&doc, &RenderArchitectureRequest::default())?;
        Ok(SampleDocumentOutcome {
            document: doc,
            summary,
            version,
            rendered,
            is_example: spec.is_example,
        })
    }

    /// Creates or resets a persisted workspace document from a built-in AWS template or blank canvas.
    pub fn create_from_sample(
        &self,
        lifecycle: &DocumentLifecycleService<'_>,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        let _lease = lifecycle.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (spec, mut doc) = Self::parse_sample(&req.sample_id)?;
        let mut expected_rev: Option<u64> = None;

        if let Some(id) = req.document_id.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
            if let Some(existing) = lifecycle.open_document(&doc.meta.id).ok().flatten() {
                expected_rev = Some(existing.document_revision);
                doc.document_revision = existing.document_revision.saturating_add(1);
            } else {
                doc.document_revision = 0;
            }
        } else if spec.is_example {
            if let Some(existing) = lifecycle.open_document(&doc.meta.id).ok().flatten() {
                expected_rev = Some(existing.document_revision);
                doc.document_revision = existing.document_revision.saturating_add(1);
            } else {
                doc.document_revision = 0;
            }
        } else {
            let base = doc.meta.id.clone();
            if lifecycle
                .open_document(&doc.meta.id)
                .ok()
                .flatten()
                .is_some()
            {
                let mut candidate = format!("{}_{}", base, now_epoch_secs % 100_000);
                let mut suffix = 2u32;
                while lifecycle.open_document(&candidate).ok().flatten().is_some() {
                    candidate = format!("{}_{}_{}", base, now_epoch_secs % 100_000, suffix);
                    suffix = suffix.saturating_add(1);
                }
                doc.meta.id = candidate;
            }
            doc.document_revision = 0;
        }

        if let Some(title) = req.title.filter(|s| !s.trim().is_empty()) {
            doc.meta.title = title;
        }
        if spec.is_example {
            ensure_example_tags(&mut doc, spec.key);
        }

        let doc = canonicalize_document(&doc);
        let save_summary = if spec.is_example {
            format!("Loaded/reset AWS example ({})", spec.key)
        } else {
            "Created new blank AWS project".to_string()
        };
        let (summary, version) =
            lifecycle.commit_validated_document_internal(ValidatedDocumentCommitRequest {
                expected_revision: expected_rev,
                doc: &doc,
                actor,
                summary: &save_summary,
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            })?;
        let snap = self.catalog.snapshot();
        let rendered = LayoutService::new(&snap)
            .render_architecture(&doc, &RenderArchitectureRequest::default())?;
        Ok(SampleDocumentOutcome {
            document: doc,
            summary,
            version,
            rendered,
            is_example: spec.is_example,
        })
    }

    /// Resets an existing example document cleanly back to its pristine built-in template.
    pub fn reset_example_document(
        &self,
        lifecycle: &DocumentLifecycleService<'_>,
        document_id: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        let _lease = lifecycle.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let Some(existing) = lifecycle.open_document(document_id)? else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{document_id}' not found"),
            });
        };
        let is_example_doc = existing.meta.tags.iter().any(|t| t == "p2a-example")
            || Self::infer_sample_key(&existing).is_some();
        if !is_example_doc {
            return Err(ApplicationError::InvalidInput {
                code: "NOT_AN_EXAMPLE",
                message:
                    "only built-in example documents can be auto-reset; user projects remain persistent"
                        .to_string(),
            });
        }
        let Some(sample_key) = Self::infer_sample_key(&existing) else {
            return Err(ApplicationError::InvalidInput {
                code: "UNKNOWN_SAMPLE",
                message: "could not determine source example template for document".to_string(),
            });
        };
        let (_, mut fresh) = Self::parse_sample(&sample_key)?;
        fresh.meta.id = existing.meta.id.clone();
        ensure_example_tags(&mut fresh, &sample_key);
        fresh.document_revision = existing.document_revision.saturating_add(1);
        let fresh = canonicalize_document(&fresh);
        let summary_text = format!("Auto-reset AWS example ({sample_key}) on reload");
        let (summary, version) =
            lifecycle.commit_validated_document_internal(ValidatedDocumentCommitRequest {
                expected_revision: Some(existing.document_revision),
                doc: &fresh,
                actor,
                summary: &summary_text,
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            })?;
        let snap = self.catalog.snapshot();
        let rendered = LayoutService::new(&snap)
            .render_architecture(&fresh, &RenderArchitectureRequest::default())?;
        Ok(SampleDocumentOutcome {
            document: fresh,
            summary,
            version,
            rendered,
            is_example: true,
        })
    }

    /// Clones an existing example or project into a fresh persistent user project.
    pub fn save_document_copy(
        &self,
        lifecycle: &DocumentLifecycleService<'_>,
        document_id: &str,
        title: Option<&str>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        let _lease = lifecycle.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let resolved_title = match title {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(ApplicationError::InvalidInput {
                        code: "INVALID_TITLE",
                        message: "copy title must not be empty".to_string(),
                    });
                }
                if trimmed.chars().count() > 160 {
                    return Err(ApplicationError::InvalidInput {
                        code: "INVALID_TITLE",
                        message: "copy title must be at most 160 characters".to_string(),
                    });
                }
                if trimmed.chars().any(|c| c.is_control()) {
                    return Err(ApplicationError::InvalidInput {
                        code: "INVALID_TITLE",
                        message: "copy title must not contain control characters".to_string(),
                    });
                }
                Some(trimmed.to_string())
            }
            None => None,
        };
        let Some(existing) = lifecycle.open_document(document_id)? else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{document_id}' not found"),
            });
        };
        let mut copy = existing.clone();
        let base_copy_id = format!(
            "my_{}_{}",
            document_id.trim_start_matches("sample_"),
            now_epoch_secs % 100_000
        );
        let mut candidate = base_copy_id.clone();
        let mut suffix = 2u32;
        while lifecycle.open_document(&candidate).ok().flatten().is_some() {
            candidate = format!("{base_copy_id}_{suffix}");
            suffix = suffix.saturating_add(1);
        }
        copy.meta.id = candidate;
        copy.meta.title =
            resolved_title.unwrap_or_else(|| format!("{} (My Copy)", existing.meta.title));
        copy.meta
            .tags
            .retain(|t| t != "p2a-example" && !t.starts_with("sample:"));
        if !copy.meta.tags.iter().any(|t| t == "user-project") {
            copy.meta.tags.push("user-project".to_string());
        }
        copy.document_revision = 0;
        let copy = canonicalize_document(&copy);
        let summary_text = format!("Saved persistent user copy from '{document_id}'");
        let (summary, version) =
            lifecycle.commit_validated_document_internal(ValidatedDocumentCommitRequest {
                expected_revision: None,
                doc: &copy,
                actor,
                summary: &summary_text,
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            })?;
        let snap = self.catalog.snapshot();
        let rendered = LayoutService::new(&snap)
            .render_architecture(&copy, &RenderArchitectureRequest::default())?;
        Ok(SampleDocumentOutcome {
            document: copy,
            summary,
            version,
            rendered,
            is_example: false,
        })
    }
}
