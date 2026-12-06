//! AI propose and approval-gated commit IPC.

use std::sync::Arc;

use p2a_ai::{ai_error_codes, NoopProgressSink, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    redact_chat_text, AiProposalPreview, ApplicationError, ChatHistoryTurn,
    GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest, ResolvedAiProvider,
};
use p2a_ports::{AiImageAttachment, ApprovalActor, ChatMessageRecord, NeverCancelled};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Value};

use crate::{
    next_random_nonce, unix_now, DesktopAiImageDto, DesktopAiProposeRequest, DesktopIpcBridge,
    DesktopIpcResponse, PendingChatMetadata, API_CONTRACT_VERSION,
};

impl DesktopIpcBridge {
    pub async fn cmd_ai_propose(&self, req: DesktopAiProposeRequest) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res(self.run_ai_propose(req).await)
    }

    async fn run_ai_propose(
        &self,
        req: DesktopAiProposeRequest,
    ) -> Result<Value, DesktopIpcResponse> {
        let images = validate_image_opt(req.image.clone())?;
        let resolved =
            self.services
                .models
                .resolve_provider_for_request(ResolveAiProviderRequest {
                    model_profile_id: req.model_profile_id.clone(),
                    provider: req.provider.clone(),
                    model: req.model.clone(),
                    ..Default::default()
                })?;
        let now = unix_now();
        let doc_id_opt = req
            .document_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if req.is_generate.unwrap_or(doc_id_opt.is_none()) {
            self.propose_generate(req, doc_id_opt, resolved, images, now)
                .await
        } else {
            let doc_id = doc_id_opt.ok_or_else(|| {
                DesktopIpcResponse::err("DOC_NOT_FOUND", "document_id is required")
            })?;
            self.propose_patch(req, doc_id, resolved, images, now).await
        }
    }

    async fn propose_generate(
        &self,
        req: DesktopAiProposeRequest,
        doc_id_opt: Option<String>,
        resolved: ResolvedAiProvider,
        image_attachments: Vec<AiImageAttachment>,
        now: u64,
    ) -> Result<Value, DesktopIpcResponse> {
        let doc_id = doc_id_opt.unwrap_or_else(|| format!("ai_arch_{}", now % 1_000_000));
        let doc_title = req
            .document_title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "AI Generated AWS Architecture".to_string());
        let request_id = req
            .request_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("desk-gen-{now}"));
        let user_prompt_redacted = redact_chat_text(&req.prompt);
        let gen_req = GenerateTopologyRequest {
            document_id: doc_id.clone(),
            document_title: doc_title,
            page_id: "page_main".to_string(),
            page_name: "Main Architecture".to_string(),
            user_prompt: req.prompt,
            request_id,
            actor: ApprovalActor::WebUser,
            now_epoch_secs: now,
            ttl_secs: 900,
            heal_config: heal_cfg(
                req.max_heal_rounds.unwrap_or(3).clamp(1, 5),
                resolved.effective_model,
                image_attachments,
            ),
            layout_options: Default::default(),
            ..Default::default()
        };
        let preview = self
            .services
            .generate_topology_with_progress(
                resolved.provider.as_ref(),
                &gen_req,
                &NeverCancelled,
                &NoopProgressSink,
            )
            .await?;
        let topo_fp = preview
            .proposed_document
            .as_ref()
            .and_then(|d| fingerprint_topology(d).ok());
        let pending = PendingChatMetadata {
            user_prompt_redacted,
            assistant_summary_redacted: summarize_preview(&preview),
            model_id: Some(preview.provenance.model_id.clone()),
            user_created_at: now,
        };
        let resp = preview_json(&preview, &doc_id, Some(topo_fp));
        self.cache_and_sign_proposal(preview, now, Some(pending))?;
        Ok(resp)
    }

    async fn propose_patch(
        &self,
        req: DesktopAiProposeRequest,
        doc_id: String,
        resolved: ResolvedAiProvider,
        image_attachments: Vec<AiImageAttachment>,
        now: u64,
    ) -> Result<Value, DesktopIpcResponse> {
        let services_bg = Arc::clone(&self.services);
        let doc_id_bg = doc_id.clone();
        let (doc, history) =
            tokio::task::spawn_blocking(move || -> Result<_, DesktopIpcResponse> {
                let doc = services_bg
                    .workspace()
                    .open_document(&doc_id_bg)?
                    .ok_or_else(|| {
                        DesktopIpcResponse::err("DOC_NOT_FOUND", "document not found")
                    })?;
                let rows = services_bg.chat_history.list_messages(&doc_id_bg, 6)?;
                Ok((doc, rows))
            })
            .await
            .map_err(|e| DesktopIpcResponse::err("DESKTOP_JOIN_ERROR", e.to_string()))??;
        let history_context = history
            .into_iter()
            .map(|m| ChatHistoryTurn {
                role: m.role,
                content: m.content_redacted,
            })
            .collect();
        let page_id = req.page_id.unwrap_or_else(|| {
            doc.pages
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| "page_main".to_string())
        });
        let request_id = req
            .request_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("desk-ai-{now}"));
        let user_prompt_redacted = redact_chat_text(&req.prompt);
        let patch_req = PatchTopologyRequest {
            page_id,
            user_prompt: req.prompt,
            selection: req.selection.into(),
            request_id,
            actor: ApprovalActor::WebUser,
            now_epoch_secs: now,
            ttl_secs: 900,
            heal_config: heal_cfg(
                req.max_heal_rounds.unwrap_or(3),
                resolved.effective_model,
                image_attachments,
            ),
            layout_options: Default::default(),
            history_context,
        };
        let preview = self
            .services
            .patch_topology_with_progress(
                resolved.provider.as_ref(),
                &doc,
                &patch_req,
                &NeverCancelled,
                &NoopProgressSink,
            )
            .await?;
        let (pid, mid, doc_chat) = (
            preview.provenance.proposal_id.clone(),
            preview.provenance.model_id.clone(),
            preview.provenance.document_id.clone(),
        );
        let asst_summary = summarize_preview(&preview);
        let services_chat = Arc::clone(&self.services);
        let (pid_c, mid_c, doc_c) = (pid.clone(), mid.clone(), doc_chat.clone());
        tokio::task::spawn_blocking(move || {
            append_chat_turns(
                &services_chat,
                &doc_c,
                &pid_c,
                Some(&mid_c),
                &[
                    ("user", user_prompt_redacted, now),
                    ("assistant", asst_summary, now),
                ],
            )
        })
        .await
        .map_err(|e| DesktopIpcResponse::err("DESKTOP_JOIN_ERROR", e.to_string()))??;
        let resp = preview_json(&preview, &doc_chat, None);
        self.cache_and_sign_proposal(preview, now, None)?;
        Ok(resp)
    }

    pub fn cmd_ai_commit(
        &self,
        document_id: &str,
        proposal_id: &str,
        expected_document_revision: u64,
        expected_topology_fingerprint: &str,
        approved: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            if !approved {
                return Err(DesktopIpcResponse::err(
                    "APP_APPROVAL_REQUIRED",
                    "explicit approved=true is required to commit AI proposal",
                ));
            }
            if self.is_proposal_committed(proposal_id) {
                return Err(DesktopIpcResponse::err(
                    "PROPOSAL_ALREADY_COMMITTED",
                    "proposal has already been committed (replay rejected)",
                ));
            }
            let cached = self.get_proposal(proposal_id).ok_or_else(|| {
                DesktopIpcResponse::err("PROPOSAL_NOT_FOUND", "proposal not found or expired")
            })?;
            if cached.preview.status != SemanticHealStatus::ReadyForApproval {
                return Err(DesktopIpcResponse::err(
                    "APP_APPROVAL_REJECTED",
                    "cannot commit proposal: status is not ReadyForApproval",
                ));
            }
            self.verify_commit_edit_gate(
                document_id,
                &cached.preview,
                expected_document_revision,
                expected_topology_fingerprint,
            )?;
            let now = unix_now();
            self.verify_and_consume_guard_token(
                cached.guard_token.as_ref(),
                proposal_id,
                document_id,
                expected_document_revision,
                expected_topology_fingerprint,
                now,
            )?;
            let (committed, version) = self.services.commit_approved_proposal(
                document_id,
                &cached.preview,
                expected_document_revision,
                expected_topology_fingerprint.to_string(),
                ApprovalActor::WebUser,
                cached.service_token,
                now,
            )?;
            record_commit_chat(
                &self.services,
                cached.pending_chat,
                &committed.document,
                proposal_id,
                &committed.audit_event.model_id,
                now,
            )?;
            self.mark_proposal_committed(proposal_id);
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document": committed.document,
                "audit_event": committed.audit_event, "version": version
            }))
        })())
    }

    fn verify_commit_edit_gate(
        &self,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_rev: u64,
        expected_fp: &str,
    ) -> Result<(), DesktopIpcResponse> {
        if preview.provenance.base_document_revision != expected_rev
            || preview.provenance.base_topology_fingerprint != expected_fp
        {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: preview.provenance.base_document_revision,
                actual_revision: expected_rev,
                expected_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                actual_fingerprint: expected_fp.to_string(),
            }
            .into());
        }
        if let Ok(Some(live)) = self.ws().open_document(document_id) {
            let live_fp = fingerprint_topology(&live).unwrap_or_default();
            if live.document_revision != expected_rev || live_fp != expected_fp {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision: expected_rev,
                    actual_revision: live.document_revision,
                    expected_fingerprint: expected_fp.to_string(),
                    actual_fingerprint: live_fp,
                }
                .into());
            }
        }
        Ok(())
    }
}

fn heal_cfg(
    max_heal_rounds: u8,
    model: Option<String>,
    image_attachments: Vec<AiImageAttachment>,
) -> SemanticHealConfig {
    SemanticHealConfig {
        max_heal_rounds,
        model,
        image_attachments,
        ..Default::default()
    }
}

fn validate_image_opt(
    image: Option<DesktopAiImageDto>,
) -> Result<Vec<AiImageAttachment>, DesktopIpcResponse> {
    let Some(img) = image else {
        return Ok(Vec::new());
    };
    AiImageAttachment {
        mime_type: img.mime_type,
        base64_data: img.base64_data,
    }
    .normalized()
    .map(|v| vec![v])
    .map_err(|e| DesktopIpcResponse::err(ai_error_codes::INVALID_IMAGE, e.message))
}

fn summarize_preview(preview: &AiProposalPreview) -> String {
    let raw = match &preview.diff {
        Some(d) if !d.patch_summary.trim().is_empty() => d.patch_summary.clone(),
        _ => format!("AI proposal status: {:?}", preview.status),
    };
    redact_chat_text(&raw)
}

fn preview_json(
    preview: &AiProposalPreview,
    doc_id: &str,
    topo_fp: Option<Option<String>>,
) -> Value {
    let mut obj = json!({
        "api_version": API_CONTRACT_VERSION, "proposal_id": preview.provenance.proposal_id,
        "document_id": doc_id, "status": preview.status, "provenance": preview.provenance,
        "rounds_used": preview.rounds_used, "traces": preview.traces, "diff": preview.diff,
        "validation": preview.validation, "proposed_document": preview.proposed_document,
        "preview_layout": preview.layout_preview, "requires_approval": preview.requires_approval, "committed": false
    });
    if let Some(fp) = topo_fp {
        obj["proposed_topology_fingerprint"] = json!(fp);
        obj["layout_preview"] = json!(preview.layout_preview);
    }
    obj
}

fn record_commit_chat(
    services: &p2a_application::AppServices,
    pending: Option<PendingChatMetadata>,
    doc: &ArchitectureDocument,
    proposal_id: &str,
    model_id: &str,
    now: u64,
) -> Result<(), DesktopIpcResponse> {
    let doc_id = &doc.meta.id;
    let rev = doc.document_revision;
    if let Some(m) = pending {
        let asst = format!(
            "{} — Committed revision {rev}.",
            m.assistant_summary_redacted
        );
        append_chat_turns(
            services,
            doc_id,
            proposal_id,
            m.model_id.as_deref(),
            &[
                ("user", m.user_prompt_redacted, m.user_created_at),
                ("assistant", asst, now),
            ],
        )
    } else {
        append_chat_turns(
            services,
            doc_id,
            proposal_id,
            Some(model_id),
            &[(
                "assistant",
                format!("Committed proposal {proposal_id} (revision {rev})."),
                now,
            )],
        )
    }
}

fn append_chat_turns(
    services: &p2a_application::AppServices,
    doc_id: &str,
    proposal_id: &str,
    model_id: Option<&str>,
    turns: &[(&str, String, u64)],
) -> Result<(), DesktopIpcResponse> {
    for (role, text, ts) in turns {
        let id = format!("chat_{}", next_random_nonce()?);
        services.chat_history.append_message(&ChatMessageRecord {
            message_id: id,
            document_id: doc_id.to_string(),
            role: (*role).to_string(),
            content_redacted: text.clone(),
            proposal_id: Some(proposal_id.to_string()),
            model_id: model_id.map(str::to_string),
            created_at: *ts,
        })?;
    }
    Ok(())
}
