//! Validated `.p2a.yaml` and `.p2a.json` project document import service (`S2-3`).
//!
//! Separated from `SampleDocumentService` so sample template instantiation stays distinct
//! from user/project YAML/JSON parsing, validation, and save semantics.

use std::sync::Arc;

use p2a_ports::{ApprovalActor, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{
    canonicalize_document, parse_json_with_report, parse_yaml_with_report, ArchitectureDocument,
    MigrationReport, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::catalog_service::CatalogService;
use crate::workspace_service::{DocumentLifecycleService, ValidatedDocumentCommitRequest};
use crate::ApplicationError;

/// Request DTO for importing a `.p2a.yaml` or `.p2a.json` payload.
#[derive(Debug, Clone)]
pub struct ImportYamlOrJsonRequest {
    pub content: String,
    pub format: Option<String>,
    pub document_id_override: Option<String>,
    pub save: bool,
}

/// Result of importing a `.p2a.yaml` or `.p2a.json` payload (validated preview + optional save).
#[derive(Debug, Clone)]
pub struct ImportYamlOrJsonOutcome {
    pub document: ArchitectureDocument,
    pub migration: MigrationReport,
    pub validation: ValidationReport,
    pub summary: Option<DocumentSummary>,
    pub version: Option<DocumentVersionSummary>,
}

/// Application service parsing, canonicalizing, validating, and optionally saving `.p2a.yaml`/`.p2a.json` documents.
#[derive(Debug, Clone)]
pub struct DocumentImportService {
    catalog: Arc<CatalogService>,
}

impl DocumentImportService {
    pub fn new(catalog: Arc<CatalogService>) -> Self {
        Self { catalog }
    }

    /// Parses, canonicalizes, validates against the live catalog, and optionally saves a
    /// `.p2a.yaml` or `.p2a.json` payload under the workspace write lease.
    pub fn import_yaml_or_json(
        &self,
        lifecycle: Option<&DocumentLifecycleService<'_>>,
        req: ImportYamlOrJsonRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ImportYamlOrJsonOutcome, ApplicationError> {
        let is_json = req
            .format
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case("json"));
        let (mut doc, migration) = if is_json {
            parse_json_with_report(&req.content)?
        } else {
            parse_yaml_with_report(&req.content)?
        };
        if let Some(id) = req.document_id_override.filter(|s| !s.trim().is_empty()) {
            doc.meta.id = id;
        }
        doc = canonicalize_document(&doc);

        let snap = self.catalog.snapshot();
        let validation =
            ArchitectureValidator::new(&snap).validate(&doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let mut summary = None;
        let mut version = None;
        if req.save {
            if let Some(workspace) = lifecycle {
                let _lease = workspace.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
                if workspace
                    .open_document(&doc.meta.id)
                    .ok()
                    .flatten()
                    .is_some()
                {
                    doc.meta.id = format!("{}_{}", doc.meta.id, now_epoch_secs % 100_000);
                }
                doc.meta
                    .tags
                    .retain(|t| t != "p2a-example" && !t.starts_with("sample:"));
                if !doc.meta.tags.iter().any(|t| t == "user-project") {
                    doc.meta.tags.push("user-project".to_string());
                }
                doc = canonicalize_document(&doc);
                doc.document_revision = 0;
                let (sum, ver) = workspace.commit_validated_document_internal(
                    ValidatedDocumentCommitRequest {
                        expected_revision: None,
                        doc: &doc,
                        actor,
                        summary: "Imported .p2a.yaml document",
                        audit_action: "save_document",
                        audit_details: None,
                        now_epoch_secs,
                    },
                )?;
                summary = Some(sum);
                version = Some(ver);
            }
        }

        Ok(ImportYamlOrJsonOutcome {
            document: doc,
            migration,
            validation,
            summary,
            version,
        })
    }
}
