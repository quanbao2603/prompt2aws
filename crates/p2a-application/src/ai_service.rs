//! Application use cases `GenerateTopology`, `PatchTopology`, and `CommitAiProposal`.
//!
//! Pure & WASM-compatible: orchestrates `p2a-ai`, `p2a-ports`, `p2a-validator`,
//! and `p2a-layout` without touching Tokio, HTTP, or the filesystem.

use p2a_ai::{
    run_semantic_healing_with_progress, summarize_topology_patch, AiError, AiProgressEvent,
    AiProgressSink, AiProgressStage, HealRoundTrace, NoopProgressSink, SemanticHealConfig,
    SemanticHealStatus, TopologyDiffSummary,
};
use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    AiProviderCapabilities, AiProviderPort, ApprovalActor, ApprovalDecision, ApprovalToken,
    CancellationCheck, PolicyPort, ProposedAction,
};
use std::collections::BTreeMap;

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology};
use p2a_schema::patch::PatchConflict;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, AiSelection,
    ArchitectureDocument, TopologyPatch, ValidationReport, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ApplicationError;

/// Provenance bound to every AI proposal (`AGENTS.md` §16.0 & phase-4 §0.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalProvenance {
    pub proposal_id: String,
    pub document_id: String,
    pub page_id: String,
    pub base_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub base_full_fingerprint: String,
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub capabilities: AiProviderCapabilities,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub nonce: String,
    pub prompt_redactions: usize,
}

/// Preview outcome returned by `GenerateTopology` and `PatchTopology`.
/// NEVER mutates or commits the source document directly (`AGENTS.md` §7).
#[derive(Debug, Clone)]
pub struct AiProposalPreview {
    pub status: SemanticHealStatus,
    pub provenance: ProposalProvenance,
    pub rounds_used: u8,
    pub traces: Vec<HealRoundTrace>,
    pub proposed_document: Option<ArchitectureDocument>,
    pub patch: Option<TopologyPatch>,
    pub diff: Option<TopologyDiffSummary>,
    pub conflicts: Vec<PatchConflict>,
    pub validation: ValidationReport,
    pub layout_preview: Option<LayoutResult>,
    pub approval_decision: ApprovalDecision,
    pub requires_approval: bool,
    pub last_raw_response_redacted: Option<String>,
}

/// Request DTO for `GenerateTopology` (creating a new architecture from a prompt).
#[derive(Debug, Clone)]
pub struct GenerateTopologyRequest {
    pub document_id: String,
    pub document_title: String,
    pub page_id: String,
    pub page_name: String,
    pub user_prompt: String,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub heal_config: SemanticHealConfig,
    pub layout_options: LayoutOptions,
}

/// Request DTO for `PatchTopology` (surgically editing an existing architecture).
#[derive(Debug, Clone)]
pub struct PatchTopologyRequest {
    pub page_id: String,
    pub user_prompt: String,
    pub selection: AiSelection,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub heal_config: SemanticHealConfig,
    pub layout_options: LayoutOptions,
}

/// Commit request enforcing Edit Gate + approval token verification (`AGENTS.md` §5.4 & §16.0).
#[derive(Debug, Clone)]
pub struct CommitProposalRequest {
    pub expected_document_revision: u64,
    pub expected_topology_fingerprint: String,
    pub actor: ApprovalActor,
    pub approval_token: Option<ApprovalToken>,
    pub now_epoch_secs: u64,
}

/// Committed result + structured audit entry (zero secrets).
#[derive(Debug, Clone)]
pub struct CommitProposalResult {
    pub document: ArchitectureDocument,
    pub audit_event: ProposalAuditEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalAuditEvent {
    pub proposal_id: String,
    pub action: String,
    pub actor: String,
    pub document_id: String,
    pub from_revision: u64,
    pub to_revision: u64,
    pub topology_fingerprint: String,
    pub provider_id: String,
    pub model_id: String,
    pub token_nonce: String,
}

/// Stateless application service orchestrating AI generation, patching, and approval-gated commit.
pub struct AiArchitectureService<'a> {
    catalog: &'a CatalogRegistry,
    policy: &'a dyn PolicyPort,
}

impl std::fmt::Debug for AiArchitectureService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiArchitectureService").finish()
    }
}

impl<'a> AiArchitectureService<'a> {
    pub fn new(catalog: &'a CatalogRegistry, policy: &'a dyn PolicyPort) -> Self {
        Self { catalog, policy }
    }

    /// Creates an empty canonical AWS starter document and generates a preview proposal.
    pub async fn generate_topology(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.generate_topology_with_progress(provider, req, cancel, &NoopProgressSink)
            .await
    }

    /// Variant of `generate_topology` emitting realtime `AiProgressEvent` updates.
    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let starter = ArchitectureDocument {
            schema_version: CURRENT_SCHEMA_VERSION,
            spec_revision: CURRENT_SPEC_REVISION.to_string(),
            document_revision: 0,
            meta: DocumentMeta {
                id: req.document_id.clone(),
                title: req.document_title.clone(),
                description: Some("Generated via prompt2aws semantic AI engine".to_string()),
                default_region: Some("us-east-1".to_string()),
                aws_account_alias: None,
                catalog_ref: None,
                tags: vec!["ai-generated".to_string()],
            },
            pages: vec![ArchitecturePage {
                id: req.page_id.clone(),
                name: req.page_name.clone(),
                direction: FlowDirection::Lr,
                profiles: vec!["aws".to_string()],
                topology: Topology::default(),
                layout_overrides: LayoutOverrides::default(),
                projections: Default::default(),
            }],
            profiles: DocumentProfiles::default(),
            extensions: BTreeMap::new(),
        };
        let starter = canonicalize_document(&starter);

        let patch_req = PatchTopologyRequest {
            page_id: req.page_id.clone(),
            user_prompt: req.user_prompt.clone(),
            selection: AiSelection::default(),
            request_id: req.request_id.clone(),
            actor: req.actor.clone(),
            now_epoch_secs: req.now_epoch_secs,
            ttl_secs: req.ttl_secs,
            heal_config: req.heal_config.clone(),
            layout_options: req.layout_options.clone(),
        };

        self.patch_topology_with_progress(provider, &starter, &patch_req, cancel, progress)
            .await
    }

    /// Runs bounded semantic patching against `base_doc` and returns a non-mutating preview.
    pub async fn patch_topology(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.patch_topology_with_progress(provider, base_doc, req, cancel, &NoopProgressSink)
            .await
    }

    /// Variant of `patch_topology` emitting realtime `AiProgressEvent` updates.
    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let page = base_doc
            .pages
            .iter()
            .find(|p| p.id == req.page_id)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: req.page_id.clone(),
            })?;

        let base_topo_fp = fingerprint_topology(base_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;
        let base_full_fp = fingerprint_full(base_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;

        let heal = run_semantic_healing_with_progress(
            provider,
            self.catalog,
            base_doc,
            &req.page_id,
            &req.user_prompt,
            req.selection.clone(),
            &req.request_id,
            &req.heal_config,
            cancel,
            progress,
        )
        .await?;

        let diff = heal
            .applied_patch
            .as_ref()
            .map(|p| summarize_topology_patch(page, p));

        let layout_preview = if heal.status == SemanticHealStatus::ReadyForApproval {
            if let Some(ref proposed) = heal.proposed_document {
                progress.on_progress(AiProgressEvent {
                    request_id: req.request_id.clone(),
                    provider: heal.provider_id.clone(),
                    stage: AiProgressStage::RenderingPreview,
                    round: heal.rounds_used,
                    max_rounds: req.heal_config.max_heal_rounds,
                    message: "Computing deterministic Rust layout preview...".to_string(),
                });
                let computed = match layout_page(
                    proposed,
                    &req.page_id,
                    &req.layout_options,
                    &ApproxTextMeasurer,
                    &|| cancel.is_cancelled(),
                ) {
                    Ok(res) => res,
                    Err(err) => {
                        progress.on_progress(AiProgressEvent {
                            request_id: req.request_id.clone(),
                            provider: heal.provider_id.clone(),
                            stage: AiProgressStage::Failed,
                            round: heal.rounds_used,
                            max_rounds: req.heal_config.max_heal_rounds,
                            message: format!("Layout preview failed: {}", err.error_code()),
                        });
                        return Err(err.into());
                    }
                };
                progress.on_progress(AiProgressEvent {
                    request_id: req.request_id.clone(),
                    provider: heal.provider_id.clone(),
                    stage: AiProgressStage::Ready,
                    round: heal.rounds_used,
                    max_rounds: req.heal_config.max_heal_rounds,
                    message: "Visual preview ready for approval.".to_string(),
                });
                Some(computed)
            } else {
                None
            }
        } else {
            None
        };

        let (has_destructive_deletes, affected_elements, summary_text) = match &diff {
            Some(d) => (
                d.has_destructive_deletes,
                d.affected_elements,
                d.patch_summary.clone(),
            ),
            None => (false, 0, "unapplied AI proposal".to_string()),
        };

        let approval_decision = self.policy.evaluate_approval(
            &req.actor,
            &ProposedAction::CommitAiProposal {
                has_destructive_deletes,
                affected_elements,
                summary: summary_text,
            },
        );

        let ttl = req.ttl_secs.clamp(60, 86_400);
        let provenance = build_provenance(
            base_doc,
            &req.page_id,
            &base_topo_fp,
            &base_full_fp,
            &heal.provider_id,
            &heal.model_id,
            &req.request_id,
            provider.capabilities(),
            req.now_epoch_secs,
            req.now_epoch_secs.saturating_add(ttl),
            heal.prompt_redactions,
        );

        let requires_approval =
            approval_decision.requires_approval() || approval_decision.is_denied();

        Ok(AiProposalPreview {
            status: heal.status,
            provenance,
            rounds_used: heal.rounds_used,
            traces: heal.traces,
            proposed_document: heal.proposed_document,
            patch: heal.applied_patch,
            diff,
            conflicts: heal.conflicts,
            validation: heal.validation,
            layout_preview,
            approval_decision,
            requires_approval,
            last_raw_response_redacted: heal.last_raw_response_redacted,
        })
    }

    /// Mints a semantically-bound approval token for a preview ready for human confirmation.
    pub fn issue_approval_token(
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        if preview.status != SemanticHealStatus::ReadyForApproval {
            return Err(ApplicationError::ApprovalRejected {
                reason: "cannot issue approval token for a proposal that failed validation or conflicted".to_string(),
            });
        }
        let token_id = hash_id(&[
            "tok",
            &preview.provenance.proposal_id,
            &actor.audit_label(),
            &preview.provenance.nonce,
        ]);
        Ok(ApprovalToken {
            token_id,
            proposal_id: preview.provenance.proposal_id.clone(),
            action: "commit_ai_proposal".to_string(),
            actor,
            document_id: preview.provenance.document_id.clone(),
            expected_revision: preview.provenance.base_document_revision,
            topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            expires_at_epoch_secs: preview.provenance.expires_at_epoch_secs,
            nonce: preview.provenance.nonce.clone(),
            signature: None,
        })
    }

    /// Commits an approved proposal against `current_doc`, strictly enforcing:
    /// 1. Proposal status is `ReadyForApproval` (never commits failed/conflicted AI output).
    /// 2. Edit Gate: `current_doc` revision and `topology_fingerprint` still match base.
    /// 3. Policy & ApprovalToken binding (`AGENTS.md` §16.0).
    pub fn commit_proposal(
        &self,
        current_doc: &ArchitectureDocument,
        preview: &AiProposalPreview,
        req: &CommitProposalRequest,
    ) -> Result<CommitProposalResult, ApplicationError> {
        if preview.status != SemanticHealStatus::ReadyForApproval {
            return Err(ApplicationError::ApprovalRejected {
                reason: "cannot commit proposal: status is not ReadyForApproval".to_string(),
            });
        }
        if preview.approval_decision.is_denied() {
            return Err(ApplicationError::ApprovalRejected {
                reason: "policy denied commit for this actor/action".to_string(),
            });
        }

        // Optimistic concurrency + Edit Gate check against live document.
        let live_fp = fingerprint_topology(current_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;
        if current_doc.document_revision != req.expected_document_revision
            || current_doc.document_revision != preview.provenance.base_document_revision
            || live_fp != req.expected_topology_fingerprint
            || live_fp != preview.provenance.base_topology_fingerprint
        {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: preview.provenance.base_document_revision,
                actual_revision: current_doc.document_revision,
                expected_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                actual_fingerprint: live_fp,
            });
        }

        let token =
            req.approval_token
                .as_ref()
                .ok_or_else(|| ApplicationError::ApprovalRejected {
                    reason: "explicit ApprovalToken is required before committing AI proposal"
                        .to_string(),
                })?;

        token
            .verify_binding(
                &preview.provenance.proposal_id,
                "commit_ai_proposal",
                &req.actor,
                &current_doc.meta.id,
                current_doc.document_revision,
                &live_fp,
                req.now_epoch_secs,
            )
            .map_err(|reason| ApplicationError::ApprovalRejected { reason })?;

        let mut committed = preview.proposed_document.clone().ok_or_else(|| {
            ApplicationError::ApprovalRejected {
                reason: "proposal has no proposed_document".to_string(),
            }
        })?;
        committed.document_revision = current_doc.document_revision.saturating_add(1);
        let committed = canonicalize_document(&committed);

        let new_fp = fingerprint_topology(&committed).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;

        Ok(CommitProposalResult {
            document: committed,
            audit_event: ProposalAuditEvent {
                proposal_id: preview.provenance.proposal_id.clone(),
                action: "commit_ai_proposal".to_string(),
                actor: req.actor.audit_label(),
                document_id: current_doc.meta.id.clone(),
                from_revision: current_doc.document_revision,
                to_revision: current_doc.document_revision.saturating_add(1),
                topology_fingerprint: new_fp,
                provider_id: preview.provenance.provider_id.clone(),
                model_id: preview.provenance.model_id.clone(),
                token_nonce: token.nonce.clone(),
            },
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn build_provenance(
    doc: &ArchitectureDocument,
    page_id: &str,
    base_topo_fp: &str,
    base_full_fp: &str,
    provider_id: &str,
    model_id: &str,
    request_id: &str,
    capabilities: AiProviderCapabilities,
    created_at_epoch_secs: u64,
    expires_at_epoch_secs: u64,
    prompt_redactions: usize,
) -> ProposalProvenance {
    let rev_str = doc.document_revision.to_string();
    let created_str = created_at_epoch_secs.to_string();
    let proposal_id = hash_id(&[
        "prop",
        &doc.meta.id,
        page_id,
        &rev_str,
        base_topo_fp,
        request_id,
    ]);
    let nonce = hash_id(&["nonce", &proposal_id, &created_str, provider_id, model_id]);
    ProposalProvenance {
        proposal_id,
        document_id: doc.meta.id.clone(),
        page_id: page_id.to_string(),
        base_document_revision: doc.document_revision,
        base_topology_fingerprint: base_topo_fp.to_string(),
        base_full_fingerprint: base_full_fp.to_string(),
        provider_id: provider_id.to_string(),
        model_id: model_id.to_string(),
        request_id: request_id.to_string(),
        capabilities,
        created_at_epoch_secs,
        expires_at_epoch_secs,
        nonce,
        prompt_redactions,
    }
}

fn hash_id(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let digest = hex::encode(h.finalize());
    let short: String = digest.chars().take(16).collect();
    format!("{}_{short}", parts.first().copied().unwrap_or("id"))
}
