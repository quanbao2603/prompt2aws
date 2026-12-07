//! In-process MCP proposal inbox, visual preview, and approval decision IPC (`WLP-3`).

use base64::Engine as _;
use p2a_application::{
    ApplicationError, CanonicalExportFormat, DecideProposalCasRequest, DocumentExportRequest,
    ExportFormat, McpProposalDecision, McpProposalDecisionOutcome, MAX_IAC_PREVIEW_BYTES,
};
use p2a_ports::{ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::layout::ThemePreset;
use serde_json::json;

use crate::{
    next_random_nonce, unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION,
};

impl DesktopIpcBridge {
    pub fn p2a_list_mcp_proposals(&self, document_id: &str) -> DesktopIpcResponse {
        self.list_proposals_inner(Some(document_id))
    }

    pub fn p2a_list_workspace_mcp_proposals(
        &self,
        document_id: Option<&str>,
    ) -> DesktopIpcResponse {
        let filtered = document_id.map(str::trim).filter(|s| !s.is_empty());
        self.list_proposals_inner(filtered)
    }

    fn list_proposals_inner(&self, document_id: Option<&str>) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let proposals =
                self.services
                    .list_mcp_proposals_workspace(document_id, unix_now(), 50)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "schema_version": 1,
                "proposals": proposals
            }))
        })())
    }

    pub fn p2a_preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
    ) -> DesktopIpcResponse {
        self.preview_proposal_inner(Some(document_id), proposal_id)
    }

    pub fn p2a_preview_workspace_mcp_proposal(&self, proposal_id: &str) -> DesktopIpcResponse {
        self.preview_proposal_inner(None, proposal_id)
    }

    fn preview_proposal_inner(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let bundle = self.services.preview_mcp_proposal_workspace(
                document_id,
                proposal_id,
                unix_now(),
            )?;
            let mut val = serde_json::to_value(&bundle)
                .map_err(|e| DesktopIpcResponse::err("SERIALIZE_ERROR", e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("api_version".to_string(), json!(API_CONTRACT_VERSION));
                obj.insert("schema_version".to_string(), json!(1));
            }
            Ok(val)
        })())
    }

    pub fn p2a_decide_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        decision: &str,
        expected_document_revision: Option<u64>,
        approval_token: Option<ApprovalToken>,
    ) -> DesktopIpcResponse {
        self.decide_proposal_inner(
            Some(document_id),
            proposal_id,
            decision,
            expected_document_revision,
            None,
            approval_token,
        )
    }

    pub fn p2a_decide_workspace_mcp_proposal(
        &self,
        proposal_id: &str,
        decision: &str,
        expected_document_revision: Option<u64>,
        expected_state_revision: Option<u64>,
        approval_token: Option<ApprovalToken>,
    ) -> DesktopIpcResponse {
        self.decide_proposal_inner(
            None,
            proposal_id,
            decision,
            expected_document_revision,
            expected_state_revision,
            approval_token,
        )
    }

    fn decide_proposal_inner(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        decision: &str,
        expected_document_revision: Option<u64>,
        expected_state_revision: Option<u64>,
        approval_token: Option<ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let parsed = match decision.trim().to_ascii_lowercase().as_str() {
                "reject" => McpProposalDecision::Reject,
                "mark_approved" => McpProposalDecision::MarkApproved {
                    nonce: next_random_nonce()?,
                },
                "approve" => McpProposalDecision::ApproveAndCommit {
                    approval_token: approval_token.map(Box::new),
                    fallback_nonce: None,
                },
                _ => {
                    return Err(DesktopIpcResponse::err(
                        "INVALID_DECISION",
                        "decision must be 'approve', 'mark_approved', or 'reject'",
                    ));
                }
            };
            let outcome = self
                .services
                .decide_proposal_cas(DecideProposalCasRequest {
                    proposal_id: proposal_id.to_string(),
                    document_id: document_id.map(str::to_string),
                    decision: parsed,
                    reviewer_actor: ApprovalActor::WebUser,
                    expected_document_revision,
                    expected_state_revision,
                    now_epoch_secs: unix_now(),
                })
                .map_err(|err| match &err {
                    ApplicationError::ApprovalRejected { reason }
                        if reason.contains("explicit approval token is required") =>
                    {
                        DesktopIpcResponse::err("APP_APPROVAL_REQUIRED", err.to_string())
                    }
                    _ => DesktopIpcResponse::from_app(err),
                })?;

            Ok(match outcome {
                McpProposalDecisionOutcome::Rejected { proposal_id } => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": proposal_id,
                    "status": "rejected",
                    "committed": false
                }),
                McpProposalDecisionOutcome::MarkedApproved {
                    proposal_id,
                    approval_token_id,
                } => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": proposal_id,
                    "status": "approved_by_human",
                    "committed": false,
                    "approval_token_id": approval_token_id
                }),
                McpProposalDecisionOutcome::Committed(committed) => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": committed.proposal_id,
                    "status": "committed",
                    "committed": true,
                    "document": committed.document,
                    "summary": committed.summary,
                    "version": committed.version
                }),
                McpProposalDecisionOutcome::Applied(applied) => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": applied.proposal_id,
                    "kind": applied.kind,
                    "status": applied.status,
                    "committed": true,
                    "deleted": applied.status == "deleted",
                    "document_id": applied.document_id,
                    "document_revision": applied.document_revision,
                    "written_rel_paths": applied.written_rel_paths,
                    "summary_redacted": applied.summary
                }),
            })
        })())
    }

    pub fn p2a_export_artifact(
        &self,
        document_id: &str,
        format: &str,
        page_id: Option<String>,
        theme: Option<String>,
        scale: Option<f32>,
        strict_aws: bool,
    ) -> DesktopIpcResponse {
        match format.trim().to_ascii_lowercase().as_str() {
            "svg" => self.cmd_export_artifact(
                document_id,
                ExportFormat::Svg,
                page_id,
                theme,
                scale,
                strict_aws,
            ),
            "png" => self.cmd_export_artifact(
                document_id,
                ExportFormat::Png,
                page_id,
                theme,
                scale,
                strict_aws,
            ),
            "drawio" => self.cmd_export_artifact(
                document_id,
                ExportFormat::Drawio,
                page_id,
                theme,
                scale,
                strict_aws,
            ),
            "mermaid" => self.cmd_export_artifact(
                document_id,
                ExportFormat::Mermaid,
                page_id,
                theme,
                scale,
                strict_aws,
            ),
            "yaml" => self.run_canonical_export(
                document_id,
                CanonicalExportFormat::Yaml,
                theme.as_deref(),
                strict_aws,
            ),
            "json" => self.run_canonical_export(
                document_id,
                CanonicalExportFormat::Json,
                theme.as_deref(),
                strict_aws,
            ),
            "drawio_multipage" => self.run_canonical_export(
                document_id,
                CanonicalExportFormat::DrawioMultipage,
                theme.as_deref(),
                strict_aws,
            ),
            other => DesktopIpcResponse::err(
                "INVALID_FORMAT",
                format!(
                    "unsupported export format '{other}'; expected svg | png | drawio | mermaid | yaml | json | drawio_multipage"
                ),
            ),
        }
    }

    fn run_canonical_export(
        &self,
        document_id: &str,
        format: CanonicalExportFormat,
        theme: Option<&str>,
        strict_aws: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let theme_preset = match theme.unwrap_or("aws_official") {
                "minimal_bw" => ThemePreset::MinimalBw,
                "dark" => ThemePreset::Dark,
                _ => ThemePreset::AwsOfficial,
            };
            let req = DocumentExportRequest {
                format,
                theme: theme_preset,
                strict_aws,
                block_on_errors: false,
            };
            let res = self.services.export_document(&doc, &req, &NeverCancelled)?;
            let content = match res.output.as_str() {
                Ok(text) => json!({ "encoding": "utf-8", "data": text }),
                Err(_) => json!({
                    "encoding": "base64",
                    "data": base64::engine::general_purpose::STANDARD.encode(&res.output.bytes)
                }),
            };
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "format": res.output.format,
                "mime_type": res.output.mime_type,
                "fidelity": res.output.fidelity,
                "provenance": res.output.provenance,
                "warnings": res.output.warnings,
                "validation": res.validation,
                "validation_gate": res.validation_gate,
                "content": content
            }))
        })())
    }

    pub fn p2a_import_iac_preview(
        &self,
        source_kind: &str,
        source_id: Option<&str>,
        content: &str,
    ) -> DesktopIpcResponse {
        if content.len() > MAX_IAC_PREVIEW_BYTES {
            return DesktopIpcResponse::err(
                "PREVIEW_SIZE_LIMIT_EXCEEDED",
                format!(
                    "IaC preview input exceeds {} byte limit",
                    MAX_IAC_PREVIEW_BYTES
                ),
            );
        }
        DesktopIpcResponse::from_res((|| {
            let src_id = source_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("iac-preview");
            let bundle = self.services.import_iac_preview_with_layout(
                source_kind,
                src_id,
                content,
                &NeverCancelled,
            )?;
            let mut resp = json!({
                "api_version": API_CONTRACT_VERSION,
                "requires_approval": true,
                "preview": bundle.preview,
                "validation": bundle.validation,
                "page_layouts": bundle.page_layouts,
                "layout_unavailable_reason": bundle.layout_unavailable_reason
            });
            if serde_json::to_vec(&resp)
                .map(|v| v.len())
                .unwrap_or(usize::MAX)
                > MAX_IAC_PREVIEW_BYTES
            {
                resp["page_layouts"] = json!([]);
                resp["layout_unavailable_reason"] = json!("PREVIEW_SIZE_LIMIT_EXCEEDED");
            }
            Ok(resp)
        })())
    }

    pub fn p2a_get_version_diff(&self, document_id: &str, version_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let diff = self.ws().diff_version_against_live(
                document_id,
                version_id,
                self.services.catalog.as_ref(),
            )?;
            let mut val = serde_json::to_value(&diff)
                .map_err(|e| DesktopIpcResponse::err("SERIALIZE_ERROR", e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("api_version".to_string(), json!(API_CONTRACT_VERSION));
            }
            Ok(val)
        })())
    }
}
