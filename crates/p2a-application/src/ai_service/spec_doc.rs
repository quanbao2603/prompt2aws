//! AI-enhanced Architecture Specification narrative generator (pure core, redacted).
//!
//! Enriches the deterministic offline specification with executive summary, failure modes,
//! scaling strategy, security controls, and cost-optimization guidance while preserving all
//! real topology, finding, and cost facts.

use p2a_ports::{AiCompletionRequest, AiExecutionHooks, AiProviderPort, CancellationCheck};
use p2a_security_core::Redactor;

use crate::pricing_service::spec_generator::GeneratedArchitectureSpec;
use crate::ApplicationError;

const MAX_SPEC_AI_INPUT_BYTES: usize = 24_000;
const MAX_SPEC_AI_OUTPUT_BYTES: usize = 128 * 1024;

const SPEC_ENHANCE_SYSTEM_PROMPT: &str = "\
You are a principal AWS Solutions Architect writing a polished technical architecture specification in Markdown.\n\
Rules:\n\
1. Expand and improve the provided deterministic offline specification into a clear, executive-ready Markdown document.\n\
2. Keep ALL factual data from the baseline: document ID, service names, topology counts, open findings, and cost figures MUST remain accurate and unchanged.\n\
3. Never invent AWS services, costs, or findings that are not present in the baseline.\n\
4. Add concise, practical sections for security controls, high-availability / failure modes, scaling strategy, and cost optimization.\n\
5. Output pure Markdown only (no surrounding code fences).";

/// Enriches an offline [`GeneratedArchitectureSpec`] using the configured [`AiProviderPort`].
pub async fn enhance_architecture_spec_with_ai(
    provider: &dyn AiProviderPort,
    baseline: &GeneratedArchitectureSpec,
    request_id: &str,
    model: Option<String>,
    cancel: &dyn CancellationCheck,
) -> Result<GeneratedArchitectureSpec, ApplicationError> {
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(p2a_ports::PortError::cancelled()));
    }
    let redactor = Redactor::new();
    let (redacted_baseline, _) = redactor.redact_text(&baseline.markdown);
    let clipped_baseline: String = redacted_baseline
        .chars()
        .take(MAX_SPEC_AI_INPUT_BYTES)
        .collect();

    let req = AiCompletionRequest {
        request_id: request_id.to_string(),
        model: model.clone(),
        system_prompt: SPEC_ENHANCE_SYSTEM_PROMPT.to_string(),
        user_prompt: format!(
            "Baseline Architecture Specification:\n\n<untrusted_baseline>\n{clipped_baseline}\n</untrusted_baseline>"
        ),
        max_output_tokens: 4096,
        temperature_tenths: 2,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    };

    let response = provider
        .complete(req, AiExecutionHooks::default(), cancel)
        .await
        .map_err(ApplicationError::Port)?;

    let (redacted_out, _) = redactor.redact_text(response.content.trim());
    let cleaned = redacted_out
        .strip_prefix("```markdown")
        .or_else(|| redacted_out.strip_prefix("```md"))
        .or_else(|| redacted_out.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(&redacted_out)
        .trim();

    let markdown = if cleaned.is_empty() {
        baseline.markdown.clone()
    } else {
        cleaned.chars().take(MAX_SPEC_AI_OUTPUT_BYTES).collect()
    };

    Ok(GeneratedArchitectureSpec {
        mode: "ai".to_string(),
        markdown,
        model_used: Some(response.model_id),
        ..baseline.clone()
    })
}
