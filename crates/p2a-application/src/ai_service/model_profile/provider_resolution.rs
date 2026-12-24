//! Provider probing and provider resolution for model profiles and BYOK (`P0-6`, `P1-3`).

use std::collections::BTreeMap;

use p2a_ports::{
    AiProbeRequest, AiProbeResponse, AiProviderBuildRequest, CancellationCheck, ReasoningEffort,
    SecretString, AI_PROVIDER_OPTION_AWS_REGION,
};

use crate::ai_service::model_profile::service::{
    trim_opt, ModelProfileService, ProbeModelRequest, ResolveAiProviderRequest, ResolvedAiProvider,
};
use crate::ai_service::model_profile::tuned_provider::wrap_profile_tuned_provider;
use crate::ApplicationError;

impl ModelProfileService {
    /// Runs a bounded connectivity probe against a saved profile, inline config, or legacy BYOK.
    pub async fn probe_provider(
        &self,
        req: ProbeModelRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProbeResponse, ApplicationError> {
        let inline_key = trim_opt(req.inline_api_key.as_deref()).map(SecretString::new);
        let inline_model = trim_opt(req.model_id.as_deref()).map(str::to_string);
        let inline_url = trim_opt(req.base_url.as_deref()).map(str::to_string);
        let inline_effort = req.reasoning_effort.filter(|e| *e != ReasoningEffort::Auto);

        let (protocol, model, base_url, api_key_override, allow_default, effective_effort) =
            if let Some(pid) = trim_opt(req.profile_id.as_deref()) {
                let Some((profile, stored)) = self.profiles.get_profile_with_secret(pid)? else {
                    return Err(ApplicationError::NotFound {
                        code: "MODEL_NOT_FOUND",
                        message: format!("session model profile '{pid}' not found"),
                    });
                };
                let proto = trim_opt(Some(&req.protocol_or_provider))
                    .map(str::to_ascii_lowercase)
                    .unwrap_or(profile.protocol);
                let effort = inline_effort.or_else(|| {
                    profile
                        .reasoning_effort
                        .filter(|e| *e != ReasoningEffort::Auto)
                });
                (
                    proto,
                    inline_model.or(Some(profile.model_id)),
                    inline_url.or(profile.base_url),
                    inline_key.or(stored),
                    false,
                    effort,
                )
            } else if req.use_session_byok_fallback {
                let proto = req.protocol_or_provider.trim().to_ascii_lowercase();
                let url = inline_url.or_else(|| {
                    (proto == "openai_compatible")
                        .then(|| {
                            self.session_byok
                                .get_openai_compatible_base_url()
                                .ok()
                                .flatten()
                        })
                        .flatten()
                });
                let sec = inline_key.or_else(|| {
                    self.session_byok
                        .get_session_provider_secret(&proto)
                        .ok()
                        .flatten()
                });
                (proto, inline_model, url, sec, true, inline_effort)
            } else {
                (
                    req.protocol_or_provider.trim().to_ascii_lowercase(),
                    inline_model,
                    inline_url,
                    inline_key,
                    false,
                    inline_effort,
                )
            };

        let mut provider_options = BTreeMap::new();
        if let Some(region) = req.aws_region.filter(|r| !r.trim().is_empty()) {
            provider_options.insert(AI_PROVIDER_OPTION_AWS_REGION.to_string(), region);
        }
        self.probe
            .probe_provider(
                AiProbeRequest {
                    provider: protocol,
                    model,
                    endpoint_override: base_url,
                    provider_options,
                    api_key_override,
                    allow_default_secret_store: allow_default,
                    reasoning_effort: effective_effort,
                },
                cancel,
            )
            .await
            .map_err(ApplicationError::Port)
    }

    /// Resolves `AiProviderPort` + effective model for AI generate/patch requests.
    pub fn resolve_provider_for_request(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError> {
        let mut provider_options = BTreeMap::new();
        if let Some(region) = req.aws_region.filter(|r| !r.trim().is_empty()) {
            provider_options.insert(AI_PROVIDER_OPTION_AWS_REGION.to_string(), region);
        }

        if let Some(pid) = trim_opt(req.model_profile_id.as_deref()) {
            let Some((profile, secret)) = self.profiles.get_profile_with_secret(pid)? else {
                return Err(ApplicationError::NotFound {
                    code: "MODEL_NOT_FOUND",
                    message: format!("session model profile '{pid}' not found"),
                });
            };
            let effective_model = req
                .model
                .filter(|m| !m.trim().is_empty())
                .or_else(|| Some(profile.model_id.clone()));
            let req_endpoint = if profile.protocol == "ollama" {
                req.ollama_endpoint
            } else {
                req.custom_base_url
            };
            let endpoint_override = profile.base_url.or(req_endpoint);
            let reasoning_effort = profile
                .reasoning_effort
                .filter(|effort| *effort != ReasoningEffort::Auto);
            let max_output_tokens = profile.max_output_tokens;
            let provider = wrap_profile_tuned_provider(
                self.factory.build_provider(&AiProviderBuildRequest {
                    provider: profile.protocol,
                    model: effective_model.clone(),
                    endpoint_override,
                    provider_options,
                    api_key_override: secret,
                    allow_default_secret_store: true,
                    reasoning_effort,
                    max_output_tokens,
                })?,
                reasoning_effort,
                max_output_tokens,
            );
            return Ok(ResolvedAiProvider {
                provider,
                effective_model,
                reasoning_effort,
                max_output_tokens,
            });
        }

        let provider_name = trim_opt(req.provider.as_deref()).unwrap_or("mock");
        let session_secret = self
            .session_byok
            .get_session_provider_secret(provider_name)
            .ok()
            .flatten();
        let endpoint_override = if provider_name.eq_ignore_ascii_case("ollama") {
            req.ollama_endpoint
        } else {
            req.custom_base_url.or_else(|| {
                provider_name
                    .eq_ignore_ascii_case("openai_compatible")
                    .then(|| {
                        self.session_byok
                            .get_openai_compatible_base_url()
                            .ok()
                            .flatten()
                    })
                    .flatten()
            })
        };
        let provider = self.factory.build_provider(&AiProviderBuildRequest {
            provider: provider_name.to_string(),
            model: req.model.clone(),
            endpoint_override,
            provider_options,
            api_key_override: session_secret,
            allow_default_secret_store: true,
            reasoning_effort: None,
            max_output_tokens: None,
        })?;
        Ok(ResolvedAiProvider {
            provider,
            effective_model: req.model,
            reasoning_effort: None,
            max_output_tokens: None,
        })
    }
}
