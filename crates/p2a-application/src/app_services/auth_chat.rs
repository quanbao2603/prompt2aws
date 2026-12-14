//! Chat history, redacted audit, auth/BYOK credential, cloud/pricing, and workspace IaC
//! facades on `AppServices` (`F-R17-08`).

use p2a_ports::cloud::AvailableAwsProfiles;
use p2a_ports::{
    ApprovalActor, AuditEventRecord, CancellationCheck, ChatMessageRecord,
    CloudDiscoveryTargetInfo, PortError, SecretString, WorkspaceLeaseGuard,
};
use p2a_schema::ArchitectureDocument;
use p2a_security_core::{ApprovalTokenGuard, Redactor};

use super::AppServices;
use crate::ai_service::redact_chat_text;
use crate::model_profile_service::byok_provider_secret_key;
use crate::pricing_service::{OnlinePricingOutcome, PricingEstimateOptions};
use crate::workspace_service::next_audit_event_id;
use crate::ApplicationError;

const AUTH_PROVIDERS: [&str; 5] = [
    "openai",
    "gemini",
    "bedrock",
    "openai_compatible",
    "anthropic_compatible",
];

const AUDIT_FORBIDDEN_KEYS: [&str; 5] = [
    "token_nonce",
    "nonce",
    "signature",
    "approval_token",
    "approval_binding",
];

/// Single chat turn input passed to [`AppServices::append_chat_turns`].
#[derive(Debug, Clone)]
pub struct NewChatTurn {
    pub role: String,
    pub content: String,
    pub created_at: u64,
}

/// Outcome returned by [`AppServices::auth_delete_secret`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthDeleteOutcome {
    pub provider: String,
    pub still_present_in_store: bool,
}

fn sanitize_audit_value(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Array(items) => {
            for item in items {
                sanitize_audit_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            map.retain(|k, _| {
                let lower = k.trim().to_ascii_lowercase();
                !AUDIT_FORBIDDEN_KEYS.iter().any(|bad| lower == *bad)
            });
            for v in map.values_mut() {
                sanitize_audit_value(v);
            }
        }
        _ => {}
    }
    Redactor::new().redact_json_value(val);
}

impl AppServices {
    /// Lists bounded redacted chat history messages for `document_id`.
    pub fn list_chat_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, ApplicationError> {
        self.chat_history
            .list_messages(document_id, limit.clamp(1, 500))
            .map_err(ApplicationError::Port)
    }

    /// Appends one or more redacted chat history turns using CSPRNG message IDs.
    pub fn append_chat_turns(
        &self,
        document_id: &str,
        proposal_id: Option<&str>,
        model_id: Option<&str>,
        turns: &[NewChatTurn],
    ) -> Result<(), ApplicationError> {
        for turn in turns {
            let nonce = self.entropy.random_nonce_128()?;
            let message_id = format!("chat_{}", hex::encode(nonce));
            self.chat_history
                .append_message(&ChatMessageRecord {
                    message_id,
                    document_id: document_id.to_string(),
                    role: turn.role.clone(),
                    content_redacted: redact_chat_text(&turn.content),
                    proposal_id: proposal_id.map(str::to_string),
                    model_id: model_id.map(str::to_string),
                    created_at: turn.created_at,
                })
                .map_err(ApplicationError::Port)?;
        }
        Ok(())
    }

    /// Clears persisted chat messages for `document_id`.
    pub fn clear_chat_messages(&self, document_id: &str) -> Result<usize, ApplicationError> {
        self.chat_history
            .clear_messages(document_id)
            .map_err(ApplicationError::Port)
    }

    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        let mut events = self
            .audit
            .list_events(document_id, limit.clamp(1, 500))
            .map_err(ApplicationError::Port)?;
        for evt in &mut events {
            sanitize_audit_value(&mut evt.details_redacted);
        }
        Ok(events)
    }

    /// Records an audit event with CSPRNG `event_id` and redacted details.
    pub fn record_audit_event(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        mut details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        let event_id = next_audit_event_id(action, self.entropy.as_ref())?;
        Redactor::new().redact_json_value(&mut details);
        self.audit
            .record_event(&AuditEventRecord {
                event_id,
                document_id: document_id.map(str::to_string),
                actor: actor.audit_label(),
                action: action.to_string(),
                status: status.to_string(),
                details_redacted: details,
                created_at_epoch_secs: now_epoch_secs,
            })
            .map_err(ApplicationError::Port)
    }

    /// Stores a BYOK secret for `provider` in the wired `SecretStore` (CLI `auth set`).
    pub fn auth_set_secret(
        &self,
        provider: &str,
        secret: &SecretString,
    ) -> Result<(), ApplicationError> {
        let normalized = provider.trim().to_ascii_lowercase();
        let Some(key) = byok_provider_secret_key(&normalized) else {
            return Err(ApplicationError::InvalidInput {
                code: "AUTH_INVALID_PROVIDER",
                message: format!("unsupported auth provider '{normalized}'"),
            });
        };
        self.secret_store
            .set_secret(&key, secret)
            .map_err(ApplicationError::Port)
    }

    /// Reports configured/not-configured status across supported BYOK providers without exposing secrets.
    pub fn auth_status(&self) -> Vec<(&'static str, bool)> {
        AUTH_PROVIDERS
            .iter()
            .map(|&provider| {
                let configured = byok_provider_secret_key(provider)
                    .and_then(|key| self.secret_store.get_secret(&key).ok().flatten())
                    .is_some();
                (provider, configured)
            })
            .collect()
    }

    /// Deletes a stored BYOK secret for `provider` and reports whether a lower read-only layer still holds a value.
    pub fn auth_delete_secret(
        &self,
        provider: &str,
    ) -> Result<AuthDeleteOutcome, ApplicationError> {
        let normalized = provider.trim().to_ascii_lowercase();
        let Some(key) = byok_provider_secret_key(&normalized) else {
            return Err(ApplicationError::InvalidInput {
                code: "AUTH_INVALID_PROVIDER",
                message: format!("unsupported auth provider '{normalized}'"),
            });
        };
        self.secret_store
            .delete_secret(&key)
            .map_err(ApplicationError::Port)?;
        let still_present_in_store = self.secret_store.get_secret(&key).ok().flatten().is_some();
        Ok(AuthDeleteOutcome {
            provider: normalized,
            still_present_in_store,
        })
    }

    /// Lists redacted local AWS credential profile names (never reads secret keys).
    pub fn list_aws_profiles(&self) -> AvailableAwsProfiles {
        self.aws_profiles.list_available_profiles()
    }

    /// Lists supported cloud/MiniStack/mock discovery targets and availability status.
    pub fn discovery_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        self.cloud_discovery_factory.supported_targets()
    }

    /// Returns whether an online `CloudPricingPort` is wired in this build.
    pub fn has_cloud_pricing(&self) -> bool {
        self.cloud_pricing.is_some()
    }

    /// Estimates online AWS pricing using the wired `CloudPricingPort` (returns `not_supported` when absent).
    pub async fn estimate_online_cost(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        let port = self.cloud_pricing.as_deref().ok_or_else(|| {
            ApplicationError::Port(PortError::not_supported(
                "UNSUPPORTED: online AWS pricing port is unavailable (compile with `--features aws-live`)",
            ))
        })?;
        self.pricing
            .estimate_online_cost_with_options(doc, options, port, cancel)
            .await
    }

    /// Reads a bounded workspace-relative IaC file through `WorkspaceIacFilePort`.
    pub fn read_workspace_iac_file(
        &self,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<String, ApplicationError> {
        self.workspace_iac
            .read_bounded_iac_file(rel_path, max_bytes)
            .map_err(ApplicationError::Port)
    }

    /// Generates a 128-bit hex nonce from the wired CSPRNG `EntropySourcePort`.
    pub fn random_nonce_hex(&self) -> Result<String, ApplicationError> {
        let bytes = self.entropy.random_nonce_128()?;
        Ok(hex::encode(bytes))
    }

    /// Creates an ephemeral CSPRNG-backed `ApprovalTokenGuard` using `EntropySourcePort`.
    pub fn create_ephemeral_approval_guard(&self) -> Result<ApprovalTokenGuard, ApplicationError> {
        ApprovalTokenGuard::from_entropy(self.entropy.as_ref()).map_err(ApplicationError::Security)
    }

    /// Acquires the single-owner workspace write lease for top-level mutating entrypoints (`ADR-017`).
    pub fn acquire_workspace_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, ApplicationError> {
        self.workspace_lease
            .try_acquire_write_lease(owner, now_epoch_secs, ttl_secs)
            .map_err(ApplicationError::Port)
    }

    /// Acquires the workspace write lease directly for lease-contention tests (`F-R17-03`).
    #[doc(hidden)]
    pub fn try_acquire_write_lease_for_test(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, ApplicationError> {
        self.workspace_lease
            .try_acquire_write_lease(owner, now_epoch_secs, ttl_secs)
            .map_err(ApplicationError::Port)
    }
}
