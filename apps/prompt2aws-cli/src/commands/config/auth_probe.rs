//! Live network probe & env-override inspection helpers for `prompt2aws auth`.

use std::io::Write;

use clap::ValueEnum;
use p2a_application::ProbeModelRequest;
use p2a_ports::{CancellationCheck, SecretKey};

use crate::commands::output::run_cancellable_async;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliWorkspaceReadAccess as _};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AuthProviderArg {
    Openai,
    Gemini,
    Bedrock,
    #[value(name = "openai_compatible", alias = "openai-compatible")]
    OpenaiCompatible,
    #[value(name = "anthropic_compatible", alias = "anthropic-compatible")]
    AnthropicCompatible,
}

impl AuthProviderArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Bedrock => "bedrock",
            Self::OpenaiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
        }
    }

    pub fn secret_key(&self) -> SecretKey {
        SecretKey::provider_api_key(self.as_str())
    }
}
pub(crate) struct AuthTestOpts {
    pub provider: AuthProviderArg,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub region: Option<String>,
    pub deadline_ms: Option<u64>,
    pub json: bool,
}

pub(crate) fn run_auth_test_cmd<W: Write>(
    opts: AuthTestOpts,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
    out: &mut W,
) -> Result<(), CliFailure> {
    let ro = composition_builders::build_auth_read_runtime(global)?;
    let (probe, _, _) = run_cancellable_async(tokio_rt, opts.deadline_ms, |cancel| {
        let ws_read = ro.workspace_read_services();
        let proto = opts.provider.as_str().to_string();
        let model = opts.model;
        let base_url = opts.base_url;
        let region = opts.region;
        async move {
            let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
            ws_read
                .probe_provider(
                    ProbeModelRequest {
                        profile_id: None,
                        protocol_or_provider: proto,
                        model_id: model,
                        base_url,
                        aws_region: region,
                        inline_api_key: None,
                        use_session_byok_fallback: true,
                        reasoning_effort: None,
                    },
                    cancel_ref,
                )
                .await
        }
    })?;
    if opts.json {
        let pretty =
            serde_json::to_string_pretty(&probe).map_err(|e| CliFailure::runtime(e.to_string()))?;
        let _ = writeln!(out, "{pretty}");
    } else {
        let _ = writeln!(
            out,
            "Probe {}: ok={} latency={}ms | {}",
            probe.provider, probe.ok, probe.latency_ms, probe.message
        );
    }
    if !probe.ok {
        return Err(CliFailure::runtime(format!(
            "provider '{}' probe failed: {}",
            opts.provider.as_str(),
            probe.message
        )));
    }
    Ok(())
}

pub(crate) fn has_active_env_override(key: &SecretKey) -> bool {
    let upper_account: String = key
        .account
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    [format!("P2A_{upper_account}"), upper_account]
        .into_iter()
        .any(|var| {
            std::env::var(&var)
                .ok()
                .is_some_and(|v| !v.trim().is_empty())
        })
}
