//! Save and delete custom model profile operations with atomic secret mutation (`P0-6`, `F-R17-07`).

use std::sync::atomic::Ordering;

use p2a_ports::{
    is_valid_model_profile_id, PortErrorCategory, ReasoningEffort, SecretString,
    SessionModelProfile,
};

use crate::ai_service::model_profile::service::{
    is_supported_model_protocol, trim_opt, ModelProfileService, SaveModelProfileRequest,
    MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};
use crate::ApplicationError;

impl ModelProfileService {
    /// Validates, SSRF-checks & normalizes endpoints, and upserts a custom model profile.
    pub fn save_profile(
        &self,
        req: SaveModelProfileRequest,
        now_epoch_millis: u64,
    ) -> Result<(SessionModelProfile, Vec<SessionModelProfile>), ApplicationError> {
        let _lease = self.acquire_write_lease("model_profile", now_epoch_millis / 1000)?;
        let proto = req.protocol.trim().to_ascii_lowercase();
        if !is_supported_model_protocol(&proto) {
            let expected: Vec<&str> = p2a_ports::BUILTIN_AI_PROVIDERS
                .iter()
                .filter(|s| s.supports_custom_model_protocol)
                .map(|s| s.protocol)
                .collect();
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PROTOCOL",
                message: format!(
                    "unsupported model protocol '{proto}'; expected {}",
                    expected.join(" | ")
                ),
            });
        }
        let clean_model = req.model_id.trim();
        if clean_model.is_empty() || clean_model.len() > 256 {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_ID",
                message: "model_id must be non-empty and at most 256 characters".to_string(),
            });
        }
        let preset_trimmed = req.provider_preset.trim();
        let clean_preset = if preset_trimmed.is_empty() {
            proto.clone()
        } else if preset_trimmed.len() > 128 {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PRESET",
                message: "provider_preset must be at most 128 characters".to_string(),
            });
        } else {
            preset_trimmed.to_string()
        };

        let normalized_url = match trim_opt(req.base_url.as_deref()) {
            Some(raw) => Some(
                self.endpoint_validator
                    .normalize_and_validate_endpoint(&proto, raw)
                    .map_err(|err| ApplicationError::InvalidInput {
                        code: "MODEL_INVALID_URL",
                        message: err.message,
                    })?,
            ),
            None => None,
        };

        let profile_id = match trim_opt(req.id.as_deref()) {
            Some(explicit) => {
                if !is_valid_model_profile_id(explicit) {
                    return Err(ApplicationError::InvalidInput {
                        code: "MODEL_INVALID_PROFILE_ID",
                        message: "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters without '..'".to_string(),
                    });
                }
                explicit.to_string()
            }
            None => format!(
                "model_{now_epoch_millis}_{}",
                self.id_counter.fetch_add(1, Ordering::Relaxed) + 1
            ),
        };

        let reasoning_effort = match trim_opt(req.reasoning_effort.as_deref()) {
            Some(raw) => match ReasoningEffort::parse(raw) {
                Some(ReasoningEffort::Auto) => None,
                Some(effort) => Some(effort),
                None => {
                    return Err(ApplicationError::InvalidInput {
                        code: "MODEL_INVALID_REASONING_EFFORT",
                        message: format!(
                            "unsupported reasoning_effort '{raw}'; expected auto | none | low | medium | high"
                        ),
                    });
                }
            },
            None => None,
        };

        if let Some(tokens) = req.max_output_tokens {
            if !(MIN_MODEL_MAX_OUTPUT_TOKENS..=MAX_MODEL_MAX_OUTPUT_TOKENS).contains(&tokens) {
                return Err(ApplicationError::InvalidInput {
                    code: "MODEL_INVALID_MAX_TOKENS",
                    message: format!(
                        "max_output_tokens must be between {MIN_MODEL_MAX_OUTPUT_TOKENS} and {MAX_MODEL_MAX_OUTPUT_TOKENS}"
                    ),
                });
            }
        }

        let secret = if req.clear_api_key {
            None
        } else {
            trim_opt(req.api_key.as_deref()).map(SecretString::new)
        };

        let profile = SessionModelProfile {
            id: profile_id,
            provider_preset: clean_preset,
            protocol: proto,
            model_id: clean_model.to_string(),
            base_url: normalized_url,
            has_api_key: secret.is_some(),
            storage_mode: self.profiles.persistent_storage_mode(),
            reasoning_effort,
            max_output_tokens: req.max_output_tokens,
        };
        let saved = self
            .profiles
            .save_profile_with_clear(profile, secret.as_ref(), req.clear_api_key)
            .map_err(ApplicationError::Port)?;
        let all = self
            .profiles
            .list_profiles()
            .map_err(ApplicationError::Port)?;
        Ok((saved, all))
    }

    /// Removes a custom model profile and wipes its secret; returns remaining profiles.
    pub fn delete_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        self.delete_profile_at(profile_id, self.clock.now_unix_secs())
    }

    /// Removes a custom model profile using an explicit Unix epoch timestamp for the write lease.
    pub fn delete_profile_at(
        &self,
        profile_id: &str,
        now_epoch_secs: u64,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        let _lease = self.acquire_write_lease("model_profile", now_epoch_secs)?;
        let trimmed = profile_id.trim();
        if !is_valid_model_profile_id(trimmed) {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PROFILE_ID",
                message: "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters without '..'".to_string(),
            });
        }
        self.profiles.delete_profile(trimmed).map_err(|err| {
            if err.category == PortErrorCategory::NotFound {
                ApplicationError::NotFound {
                    code: "MODEL_NOT_FOUND",
                    message: format!("session model profile '{trimmed}' not found"),
                }
            } else {
                ApplicationError::Port(err)
            }
        })?;
        self.profiles
            .list_profiles()
            .map_err(ApplicationError::Port)
    }
}
