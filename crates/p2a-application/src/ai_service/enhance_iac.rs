//! Read-only `EnhanceIac` application use case (`AI Enhance` for Terraform / CloudFormation / CDK).
//!
//! Pure core (zero OS, network, Tokio, or DB mutations):
//! - Offline deterministic fallback when running with a deterministic offline provider.
//! - Real LLM path prompts with redacted topology + baseline files, validates returned file paths/extensions,
//!   redacts secrets, merges onto baseline, and runs `p2a_iac::validate_hcl_files` on Terraform output.

use std::collections::BTreeMap;

use p2a_ai::{AiProgressEvent, AiProgressSink, AiProgressStage};
use p2a_iac::{validate_hcl_files, HclValidationReport, IacEmitOverrides, IacTargetFormat};
use p2a_ports::{AiCompletionRequest, AiExecutionHooks, AiProviderPort, CancellationCheck};
use p2a_schema::ArchitectureDocument;
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};

use super::iac_hardening::{build_topology_summary, mock_enhance_files};
use super::iac_response_guard::{
    build_baseline_block, merge_llm_files_guarded, parse_llm_enhance_json,
};
pub use super::iac_response_guard::{
    MAX_ENHANCE_BASELINE_CONTEXT_BYTES, MAX_ENHANCE_OUTPUT_BYTES, MAX_ENHANCE_OUTPUT_FILES,
};
use super::AiArchitectureService;
use crate::ApplicationError;

pub const MAX_ENHANCE_INSTRUCTIONS_BYTES: usize = 4_096;
pub const ENHANCE_DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4_096;

/// Request payload for AI-enhanced IaC completion/review.
#[derive(Debug, Clone)]
pub struct EnhanceIacRequest {
    pub document_id: String,
    pub page_id: Option<String>,
    pub format: IacTargetFormat,
    pub baseline_files: BTreeMap<String, String>,
    pub instructions: Option<String>,
    pub overrides: IacEmitOverrides,
    pub request_id: String,
    pub model: Option<String>,
    pub max_output_tokens: u32,
}

/// Output payload of AI-enhanced IaC generation (always `requires_approval = true`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhanceIacResponse {
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub format: IacTargetFormat,
    pub files: BTreeMap<String, String>,
    pub changed_files: Vec<String>,
    pub summary: String,
    pub highlights: Vec<String>,
    pub hcl_validation: Option<HclValidationReport>,
    pub prompt_redactions: usize,
    pub output_redactions: usize,
    pub mode: String,
    pub requires_approval: bool,
}

struct LlmEnhanceCtx<'a> {
    provider: &'a dyn AiProviderPort,
    base_doc: &'a ArchitectureDocument,
    req: &'a EnhanceIacRequest,
    clean_instructions: &'a str,
    prompt_redactions: usize,
    redactor: &'a Redactor,
    cancel: &'a dyn CancellationCheck,
}

struct EnhanceOutcomeFields {
    merged_files: BTreeMap<String, String>,
    summary: String,
    highlights: Vec<String>,
    mode: String,
    output_redactions: usize,
    final_prompt_redactions: usize,
}

impl<'a> AiArchitectureService<'a> {
    /// Enhances baseline IaC files via LLM (or deterministic local pass on deterministic offline provider),
    /// always redacting secrets, validating output paths, and running offline HCL validation.
    pub async fn enhance_iac_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &EnhanceIacRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<EnhanceIacResponse, ApplicationError> {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Ai(p2a_ai::AiError::Cancelled));
        }
        let redactor = Redactor::new();
        let raw_instructions = req.instructions.as_deref().unwrap_or("").trim();
        if raw_instructions.len() > MAX_ENHANCE_INSTRUCTIONS_BYTES {
            return Err(ApplicationError::Ai(p2a_ai::AiError::InvalidInput {
                code: "AI_ENHANCE_INSTRUCTIONS_TOO_LARGE",
                message: format!(
                    "instructions exceed maximum {MAX_ENHANCE_INSTRUCTIONS_BYTES} bytes"
                ),
            }));
        }
        let (clean_instructions, prompt_redactions) = if raw_instructions.is_empty() {
            (String::new(), 0usize)
        } else {
            let (clean, report) = redactor.redact_text(raw_instructions);
            (clean, report.redacted_count)
        };

        let provider_id = provider.provider_id().to_string();
        let caps = provider.capabilities();
        let model_id = caps.model_id.clone();

        progress.on_progress(AiProgressEvent::new(
            &req.request_id,
            &provider_id,
            AiProgressStage::CallingProvider,
            1,
            1,
            "Enhancing IaC files",
        ));

        let outcome = if provider.is_deterministic_offline() {
            let (mut files, summary, highlights) =
                mock_enhance_files(req.format, &req.baseline_files);
            let mut redactions = 0usize;
            for content in files.values_mut() {
                let (clean, report) = redactor.redact_text(content);
                redactions += report.redacted_count;
                *content = clean;
            }
            EnhanceOutcomeFields {
                merged_files: files,
                summary,
                highlights,
                mode: "deterministic_mock".to_string(),
                output_redactions: redactions,
                final_prompt_redactions: prompt_redactions,
            }
        } else {
            self.run_llm_enhance(LlmEnhanceCtx {
                provider,
                base_doc,
                req,
                clean_instructions: &clean_instructions,
                prompt_redactions,
                redactor: &redactor,
                cancel,
            })
            .await?
        };

        let changed_files: Vec<String> = outcome
            .merged_files
            .iter()
            .filter(|(k, v)| req.baseline_files.get(*k).is_none_or(|old| old != *v))
            .map(|(k, _)| k.clone())
            .collect();

        progress.on_progress(AiProgressEvent::new(
            &req.request_id,
            &provider_id,
            AiProgressStage::Validating,
            1,
            1,
            "Validating enhanced IaC",
        ));

        let hcl_validation = if matches!(req.format, IacTargetFormat::Terraform) {
            let tf_only: BTreeMap<String, String> = outcome
                .merged_files
                .iter()
                .filter(|(k, _)| k.ends_with(".tf"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            Some(validate_hcl_files(&tf_only))
        } else {
            None
        };

        Ok(EnhanceIacResponse {
            request_id: req.request_id.clone(),
            provider_id,
            model_id,
            format: req.format,
            files: outcome.merged_files,
            changed_files,
            summary: outcome.summary,
            highlights: outcome.highlights,
            hcl_validation,
            prompt_redactions: outcome.final_prompt_redactions,
            output_redactions: outcome.output_redactions,
            mode: outcome.mode,
            requires_approval: true,
        })
    }

    async fn run_llm_enhance(
        &self,
        ctx: LlmEnhanceCtx<'_>,
    ) -> Result<EnhanceOutcomeFields, ApplicationError> {
        let LlmEnhanceCtx {
            provider,
            base_doc,
            req,
            clean_instructions,
            prompt_redactions,
            redactor,
            cancel,
        } = ctx;
        let topo_summary = build_topology_summary(base_doc, req.page_id.as_deref());
        let baseline_block = build_baseline_block(&req.baseline_files);
        let (clean_baseline_block, base_report) = redactor.redact_text(&baseline_block);
        let total_prompt_redactions = prompt_redactions + base_report.redacted_count;
        let system_prompt = "You are an AWS Infrastructure-as-Code enhancement assistant. \
Return STRICT JSON only with keys: {\"summary\": string, \"highlights\": string[], \"files\": Record<filename, full_file_content>}. \
Rules: NEVER include wildcard IAM Action/Resource '*', NEVER include plaintext secrets/keys, NEVER add local-exec/remote-exec provisioners, \
preserve all existing Terraform resource addresses and variables, and output valid syntax for the target format.";
        let target_label = match req.format {
            IacTargetFormat::Terraform => "Terraform HCL (.tf)",
            IacTargetFormat::CloudFormation => "CloudFormation YAML (template.yaml)",
            IacTargetFormat::CdkTypeScript => "AWS CDK TypeScript (.ts/.json)",
        };
        let user_prompt = format!(
            "Target format: {target_label}\nTopology:\n{topo_summary}\nUser instructions: {}\nBaseline files:{clean_baseline_block}",
            if clean_instructions.is_empty() {
                "Upgrade to production-ready best practices (alarms, retention, safe default_tags)."
            } else {
                clean_instructions
            }
        );
        let completion_req = AiCompletionRequest {
            request_id: req.request_id.clone(),
            model: req.model.clone(),
            system_prompt: system_prompt.to_string(),
            user_prompt,
            max_output_tokens: if req.max_output_tokens == 0 {
                ENHANCE_DEFAULT_MAX_OUTPUT_TOKENS
            } else {
                req.max_output_tokens
            },
            temperature_tenths: 2,
            expect_json: true,
            image_attachments: Vec::new(),
            reasoning_effort: None,
        };
        let completion = provider
            .complete(completion_req, AiExecutionHooks::default(), cancel)
            .await
            .map_err(ApplicationError::Port)?;

        let parsed = parse_llm_enhance_json(&completion.content)?;
        let (merged_files, output_redactions) =
            merge_llm_files_guarded(&req.baseline_files, parsed.files, req.format, redactor);
        let summary = if parsed.summary.trim().is_empty() {
            "AI enhancement completed. Review changes carefully before applying.".to_string()
        } else {
            redactor.redact_text(&parsed.summary).0
        };
        let highlights: Vec<String> = parsed
            .highlights
            .into_iter()
            .take(12)
            .map(|h| redactor.redact_text(&h).0)
            .collect();
        Ok(EnhanceOutcomeFields {
            merged_files,
            summary,
            highlights,
            mode: "llm".to_string(),
            output_redactions,
            final_prompt_redactions: total_prompt_redactions,
        })
    }
}
