//! Pure AWS Discovery mapper, non-destructive merge, and read-only Cloud Logs use cases.
//!
//! Pure core: zero AWS SDK, HTTP, OS, or runtime dependencies.

mod catalog_lookup;
mod mapper;
mod merge;
pub(crate) mod ministack_sandbox_service;

pub use mapper::map_discovered_graph_to_document;
pub use merge::{
    merge_discovered_into_existing, merge_discovered_into_existing_page, DiscoveryMergeSummary,
    DISCOVERY_NEW_PAGE_SENTINEL,
};

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, CancellationCheck,
    CloudDiscoveryPort, CloudLogsPort, CloudTargetKind, DiscoveryRequest, DocumentSummary,
    DocumentVersionSummary, LogQueryRequest, LogQueryResponse, PolicyPort, PortError,
    ProposedAction, VerifyApprovalTokenRequest, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES,
    MAX_LOG_EVENTS,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ValidationReport,
};
use p2a_security_core::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::workspace_service::{DocumentLifecycleService, ValidatedDocumentCommitRequest};
use crate::ApplicationError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryProvenance {
    pub scan_id: String,
    pub target_kind: CloudTargetKind,
    pub region: String,
    pub account_alias: Option<String>,
    pub catalog_content_hash: String,
    pub scanned_at_epoch_secs: u64,
    pub truncated_at_limit: bool,
    pub capabilities_snapshot: BTreeMap<String, CapabilityMatrix>,
}

#[derive(Debug, Clone)]
pub struct DiscoveryPreview {
    pub provenance: DiscoveryProvenance,
    pub proposed_document: ArchitectureDocument,
    pub merge_summary: DiscoveryMergeSummary,
    pub unknown_resource_ids: Vec<String>,
    pub partial_failures: Vec<String>,
    pub validation: ValidationReport,
    pub layout_preview: Option<LayoutResult>,
    pub requires_approval: bool,
}

/// Request bundle for [`CloudDiscoveryService::commit_discovery`].
pub struct CommitDiscoveryRequest<'a> {
    pub lifecycle: &'a DocumentLifecycleService<'a>,
    pub policy: &'a dyn PolicyPort,
    pub preview: &'a DiscoveryPreview,
    pub expected_revision: Option<u64>,
    pub actor: &'a ApprovalActor,
    pub approval_token: &'a ApprovalToken,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

/// Options for [`CloudDiscoveryService::discover_preview_with_options`].
pub struct DiscoverPreviewOptions<'a> {
    pub existing_doc: Option<&'a ArchitectureDocument>,
    pub merge_page_id: Option<&'a str>,
    pub document_id: &'a str,
    pub document_title: Option<&'a str>,
}

impl std::fmt::Debug for DiscoverPreviewOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoverPreviewOptions")
            .field("has_existing_doc", &self.existing_doc.is_some())
            .field("merge_page_id", &self.merge_page_id)
            .field("document_id", &self.document_id)
            .field("document_title", &self.document_title)
            .finish()
    }
}

impl std::fmt::Debug for CommitDiscoveryRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommitDiscoveryRequest")
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Application service orchestrating read-only AWS/MiniStack Discovery and redacted Cloud Logs.
#[derive(Debug)]
pub struct CloudDiscoveryService<'a> {
    catalog: &'a CatalogRegistry,
}

impl<'a> CloudDiscoveryService<'a> {
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self { catalog }
    }

    /// Discovers resources via `port`, verifying declared capabilities first, mapping to canonical
    /// 4-level topology, validating, previewing layout, and ALWAYS returning `requires_approval = true`.
    pub async fn discover_preview(
        &self,
        port: &dyn CloudDiscoveryPort,
        request: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        self.discover_preview_with_options(
            port,
            request,
            DiscoverPreviewOptions {
                existing_doc,
                merge_page_id: None,
                document_id,
                document_title: None,
            },
            cancel,
        )
        .await
    }

    /// Full-option discovery preview supporting custom project title and multi-page merge target.
    pub async fn discover_preview_with_options(
        &self,
        port: &dyn CloudDiscoveryPort,
        mut request: DiscoveryRequest,
        opts: DiscoverPreviewOptions<'_>,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        request.max_resources = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
        let caps = port.capabilities();
        verify_requested_services_supported(port, &request.requested_services, &caps)?;

        let graph = port
            .discover(request, cancel)
            .await
            .map_err(ApplicationError::Port)?;

        let (mut mapped_doc, unknown_resource_ids) =
            map_discovered_graph_to_document(&graph, self.catalog, opts.document_id);
        if let Some(title) = opts.document_title.map(str::trim).filter(|t| !t.is_empty()) {
            mapped_doc.meta.title = title.to_string();
            if let Some(page) = mapped_doc.pages.first_mut() {
                page.name = title.chars().take(64).collect();
            }
        }

        let (proposed_document, merge_summary, preview_page_id) = match opts.existing_doc {
            Some(ex) => {
                let (merged, summary, page_id) =
                    merge_discovered_into_existing_page(ex, &mapped_doc, opts.merge_page_id)?;
                (merged, summary, page_id)
            }
            None => {
                let added = mapped_doc
                    .pages
                    .first()
                    .map(|p| p.topology.nodes.iter().map(|n| n.id.clone()).collect())
                    .unwrap_or_default();
                let page_id = mapped_doc
                    .pages
                    .first()
                    .map(|p| p.id.clone())
                    .unwrap_or_else(|| "page_main".to_string());
                (
                    mapped_doc,
                    DiscoveryMergeSummary {
                        added_nodes: added,
                        ..Default::default()
                    },
                    page_id,
                )
            }
        };

        let validator = ArchitectureValidator::new(self.catalog);
        let validation = validator.validate(&proposed_document, ValidatorOptions::default());
        let layout_preview = compute_discovery_layout_preview_for_page(
            &proposed_document,
            &preview_page_id,
            &validation,
            cancel,
        )?;

        Ok(DiscoveryPreview {
            provenance: DiscoveryProvenance {
                scan_id: graph.scan_id,
                target_kind: graph.target_kind,
                region: graph.region,
                account_alias: graph.account_alias,
                catalog_content_hash: self.catalog.catalog().content_hash.clone(),
                scanned_at_epoch_secs: graph.scanned_at_epoch_secs,
                truncated_at_limit: graph.truncated_at_limit,
                capabilities_snapshot: caps,
            },
            proposed_document,
            merge_summary,
            unknown_resource_ids,
            partial_failures: graph.partial_failures,
            validation,
            layout_preview,
            requires_approval: true,
        })
    }

    /// Reads bounded cloud logs and scrubs every event message with `p2a_security_core::Redactor`.
    pub async fn read_logs(
        &self,
        port: &dyn CloudLogsPort,
        mut request: LogQueryRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LogQueryResponse, ApplicationError> {
        if !port.can_read_logs() {
            return Err(ApplicationError::Port(PortError::not_supported(format!(
                "UnsupportedCapability: provider '{}' does not support reading cloud logs",
                port.provider_kind().as_str()
            ))));
        }
        request.max_events = request.max_events.clamp(1, MAX_LOG_EVENTS);
        let mut resp = port
            .query_logs(request, cancel)
            .await
            .map_err(ApplicationError::Port)?;

        let redactor = Redactor::new();
        let mut total_bytes = 0usize;
        let mut kept = Vec::new();
        let mut redactions = resp.redactions_applied;

        for mut ev in resp.events {
            let (clean_msg, rep) = redactor.redact_text(&ev.message);
            redactions = redactions.saturating_add(rep.redacted_count);
            ev.message = clean_msg;
            total_bytes = total_bytes.saturating_add(ev.message.len());
            if total_bytes > MAX_LOG_BYTES {
                resp.truncated = true;
                break;
            }
            kept.push(ev);
        }
        resp.events = kept;
        resp.redactions_applied = redactions;
        Ok(resp)
    }

    /// Commits a previously previewed AWS/MiniStack discovery snapshot into workspace persistence,
    /// strictly enforcing `PolicyPort`, cryptographic `ApprovalTokenVerifierPort`, re-validation,
    /// and optimistic concurrency (`AGENTS.md` §8 & §16.0, `P1-3`).
    pub fn commit_discovery(
        &self,
        req: CommitDiscoveryRequest<'_>,
    ) -> Result<
        (
            ArchitectureDocument,
            DocumentSummary,
            DocumentVersionSummary,
        ),
        ApplicationError,
    > {
        let CommitDiscoveryRequest {
            lifecycle,
            policy,
            preview,
            expected_revision,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
        } = req;
        let doc_id = &preview.proposed_document.meta.id;
        let decision = policy.evaluate_approval(
            actor,
            &ProposedAction::ImportOverwrite {
                target_id: doc_id.clone(),
            },
        );
        if decision.is_denied() {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!("policy denied committing discovery into '{doc_id}'"),
            });
        }

        let _lease = lifecycle.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let live_existing = lifecycle.open_document(doc_id)?;
        let (effective_expected_rev, binding_fp) = resolve_discovery_edit_gate(
            doc_id,
            live_existing.as_ref(),
            &preview.proposed_document,
            expected_revision,
        )?;

        let validator = ArchitectureValidator::new(self.catalog);
        let validation =
            validator.validate(&preview.proposed_document, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        verifier
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token: approval_token,
                expected_proposal_id: &preview.provenance.scan_id,
                expected_action: ApprovalAction::ImportOverwrite,
                expected_actor: actor,
                expected_doc_id: doc_id,
                expected_revision: effective_expected_rev.unwrap_or(0),
                expected_fingerprint: &binding_fp,
                now_epoch_secs,
            })
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        let mut to_save = preview.proposed_document.clone();
        to_save.document_revision = match effective_expected_rev {
            Some(rev) => rev.saturating_add(1),
            None => 0,
        };
        let to_save = canonicalize_document(&to_save);
        let summary_text = format!(
            "Committed {} discovery scan '{}'",
            preview.provenance.target_kind.as_str(),
            preview.provenance.scan_id
        );
        let (summary, version) =
            lifecycle.commit_validated_document_internal(ValidatedDocumentCommitRequest {
                expected_revision: effective_expected_rev,
                doc: &to_save,
                actor,
                summary: &summary_text,
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            })?;
        Ok((to_save, summary, version))
    }
}

fn verify_requested_services_supported(
    port: &dyn CloudDiscoveryPort,
    requested_services: &[String],
    caps: &BTreeMap<String, CapabilityMatrix>,
) -> Result<(), ApplicationError> {
    for svc in requested_services {
        let key = svc.trim().to_ascii_lowercase();
        let supported = caps.get(&key).map(|c| c.can_discover).unwrap_or(false);
        if !supported {
            return Err(ApplicationError::Port(PortError::not_supported(format!(
                "UnsupportedCapability: provider '{}' does not support discovery for service '{svc}'",
                port.provider_kind().as_str()
            ))));
        }
    }
    Ok(())
}

fn compute_discovery_layout_preview_for_page(
    proposed_document: &ArchitectureDocument,
    page_id: &str,
    validation: &ValidationReport,
    cancel: &dyn CancellationCheck,
) -> Result<Option<LayoutResult>, ApplicationError> {
    if validation.has_errors() {
        return Ok(None);
    }
    let target_page = proposed_document
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .or_else(|| proposed_document.pages.first());
    match target_page {
        Some(page) => Ok(Some(layout_page(
            proposed_document,
            &page.id,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| cancel.is_cancelled(),
        )?)),
        None => Ok(None),
    }
}

fn resolve_discovery_edit_gate(
    doc_id: &str,
    live_existing: Option<&ArchitectureDocument>,
    proposed_document: &ArchitectureDocument,
    expected_revision: Option<u64>,
) -> Result<(Option<u64>, String), ApplicationError> {
    match (live_existing, expected_revision) {
        (Some(existing), Some(exp)) => {
            let fp = fingerprint_topology(existing)?;
            if existing.document_revision != exp {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision: exp,
                    actual_revision: existing.document_revision,
                    expected_fingerprint: fp.clone(),
                    actual_fingerprint: fp,
                });
            }
            Ok((Some(exp), fp))
        }
        (Some(existing), None) => {
            let fp = fingerprint_topology(existing)?;
            Err(ApplicationError::EditGateConflict {
                expected_revision: 0,
                actual_revision: existing.document_revision,
                expected_fingerprint: String::new(),
                actual_fingerprint: fp,
            })
        }
        (None, Some(exp)) => Err(ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!(
                "expected existing document '{doc_id}' at revision {exp}, but it does not exist"
            ),
        }),
        (None, None) => Ok((None, fingerprint_topology(proposed_document)?)),
    }
}
