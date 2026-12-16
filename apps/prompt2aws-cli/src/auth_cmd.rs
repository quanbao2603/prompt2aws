//! CLI `prompt2aws auth set|status|delete` subcommand (`v1.0-to-100-percent-production-plan.md` §2 T2.1).
//!
//! Security invariants (`AGENTS.md` §7.3 & §15):
//! - Interactive input uses masked terminal prompt (`rpassword`), or reads piped stdin cleanly.
//! - NEVER echoes, prints, or logs raw secret material to stdout or stderr.

#[path = "auth_cmd_probe.rs"]
mod auth_cmd_probe;

use std::io::{self, BufRead, Write};

use clap::{Subcommand, ValueEnum};
use p2a_ports::{SecretKey, SecretString};

use crate::commands::input::{read_bounded_secret, read_bounded_secret_from_reader};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition::{self, CliWorkspaceReadAccess, ReadOnlyCliRuntime, WritableCliRuntime};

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

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Store a BYOK API key securely in the OS Keyring (reads masked stdin; never echoed).
    Set {
        /// Target AI provider.
        #[arg(value_enum)]
        provider: AuthProviderArg,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Report provider credential readiness (`configured` / `not-configured`); never prints secrets.
    Status {
        /// Emit machine-readable JSON status to stdout.
        #[arg(long)]
        json: bool,
    },
    /// Remove a stored BYOK API key from the OS Keyring (idempotent).
    Delete {
        /// Target AI provider.
        #[arg(value_enum)]
        provider: AuthProviderArg,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Probe live network connectivity for a configured BYOK provider (SSRF-guarded).
    Test {
        /// Target AI provider.
        #[arg(value_enum)]
        provider: AuthProviderArg,
        /// Optional model override.
        #[arg(long)]
        model: Option<String>,
        /// Optional custom endpoint base URL.
        #[arg(long)]
        base_url: Option<String>,
        /// Optional AWS region (for Bedrock).
        #[arg(long)]
        region: Option<String>,
        /// Optional cooperative deadline in milliseconds.
        #[arg(long)]
        deadline_ms: Option<u64>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

/// Executes `prompt2aws auth` using read-only or writable runtime according to subcommand.
pub fn run_auth_cli(
    cmd: AuthCommands,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    match cmd {
        AuthCommands::Set { provider, json } => {
            let runtime = composition::build_auth_write_runtime(global)?;
            let prompt = format!("Enter {} API key (input hidden): ", provider.as_str());
            let secret = read_bounded_secret(&prompt)?;
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return Err(CliFailure::runtime("API key must not be empty"));
            }
            runtime
                .services()
                .auth_model()
                .auth_set_secret(provider.as_str(), &SecretString::new(trimmed))
                .map_err(|e| {
                    CliFailure::runtime(format!(
                        "failed saving {} credential: {e}",
                        provider.as_str()
                    ))
                })?;
            if json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "action": "set",
                    "provider": provider.as_str(),
                    "stored": true,
                }))
                .map_err(|e| CliFailure::runtime(e.to_string()))?;
                let _ = writeln!(out, "{pretty}");
            } else {
                let _ = writeln!(
                    out,
                    "Stored {} API key securely in OS keyring (service: prompt2aws).",
                    provider.as_str()
                );
            }
            Ok(())
        }
        AuthCommands::Status { json } => {
            let ro = composition::build_auth_read_runtime(global)?;
            render_auth_status(&ro, json, &mut out).map_err(CliFailure::runtime)
        }
        AuthCommands::Test {
            provider,
            model,
            base_url,
            region,
            deadline_ms,
            json,
        } => auth_cmd_probe::run_auth_test_cmd(
            auth_cmd_probe::AuthTestOpts {
                provider,
                model,
                base_url,
                region,
                deadline_ms,
                json,
            },
            global,
            tokio_rt,
            &mut out,
        ),
        other @ AuthCommands::Delete { .. } => {
            let runtime = composition::build_auth_write_runtime(global)?;
            run_auth_with_backend(other, &runtime, io::empty(), &mut out, &mut err)
                .map_err(CliFailure::runtime)
        }
    }
}

trait AuthReadBackend {
    fn is_provider_configured(&self, provider: AuthProviderArg) -> bool;
    fn has_env_override(&self, provider: AuthProviderArg) -> bool;
    fn provider_source(&self, provider: AuthProviderArg) -> &'static str {
        match (
            self.is_provider_configured(provider),
            self.has_env_override(provider),
        ) {
            (true, true) => "keyring+env",
            (true, false) => "keyring",
            (false, true) => "env",
            (false, false) => "none",
        }
    }
    fn ollama_readiness(&self) -> (bool, &'static str) {
        (true, "local")
    }
}

trait AuthSecretBackend: AuthReadBackend {
    fn set_provider_secret(
        &self,
        provider: AuthProviderArg,
        secret: &SecretString,
    ) -> Result<(), String>;
    fn delete_provider_secret(&self, provider: AuthProviderArg) -> Result<bool, String>;
}

fn read_auth_provider_source<R: CliWorkspaceReadAccess>(
    runtime: &R,
    provider: AuthProviderArg,
) -> &'static str {
    let byok = runtime.workspace_read_services().byok_status();
    let src_str = match provider {
        AuthProviderArg::Openai => byok.sources.source_of("openai"),
        AuthProviderArg::Gemini => byok.sources.source_of("gemini"),
        AuthProviderArg::Bedrock => byok.sources.source_of("bedrock"),
        AuthProviderArg::OpenaiCompatible => byok.sources.source_of("openai_compatible"),
        AuthProviderArg::AnthropicCompatible => byok.sources.source_of("anthropic_compatible"),
    };
    let has_env = auth_cmd_probe::has_active_env_override(&provider.secret_key());
    match (src_str, has_env) {
        ("none", true) | ("env", _) => "env",
        ("none", false) => "none",
        (_, true) => "keyring+env",
        ("memory", false) => "memory",
        (_, false) => "keyring",
    }
}

fn read_ollama_readiness<R: CliWorkspaceReadAccess>(runtime: &R) -> (bool, &'static str) {
    let byok = runtime.workspace_read_services().byok_status();
    let configured = byok.providers.is_ready("ollama");
    let src = if byok.sources.source_of("ollama") == "local" {
        "local"
    } else {
        "none"
    };
    (configured, src)
}

macro_rules! impl_workspace_auth_read {
    ($ty:ty) => {
        impl AuthReadBackend for $ty {
            fn is_provider_configured(&self, provider: AuthProviderArg) -> bool {
                self.workspace_read_services()
                    .auth_status()
                    .into_iter()
                    .find(|(name, _)| *name == provider.as_str())
                    .is_some_and(|(_, configured)| configured)
            }

            fn has_env_override(&self, provider: AuthProviderArg) -> bool {
                auth_cmd_probe::has_active_env_override(&provider.secret_key())
            }

            fn provider_source(&self, provider: AuthProviderArg) -> &'static str {
                read_auth_provider_source(self, provider)
            }

            fn ollama_readiness(&self) -> (bool, &'static str) {
                read_ollama_readiness(self)
            }
        }
    };
}

impl_workspace_auth_read!(ReadOnlyCliRuntime);
impl_workspace_auth_read!(WritableCliRuntime);

impl AuthSecretBackend for WritableCliRuntime {
    fn set_provider_secret(
        &self,
        provider: AuthProviderArg,
        secret: &SecretString,
    ) -> Result<(), String> {
        self.services()
            .auth_model()
            .auth_set_secret(provider.as_str(), secret)
            .map_err(|e| format!("failed saving {} credential: {e}", provider.as_str()))
    }

    fn delete_provider_secret(&self, provider: AuthProviderArg) -> Result<bool, String> {
        self.services()
            .auth_model()
            .auth_delete_secret(provider.as_str())
            .map(|out| out.still_present_in_store)
            .map_err(|e| format!("failed deleting {} credential: {e}", provider.as_str()))
    }
}

fn render_auth_status<B: AuthReadBackend + ?Sized, W: Write>(
    backend: &B,
    json: bool,
    out: &mut W,
) -> Result<(), String> {
    let providers = [
        AuthProviderArg::Openai,
        AuthProviderArg::Gemini,
        AuthProviderArg::Bedrock,
        AuthProviderArg::OpenaiCompatible,
        AuthProviderArg::AnthropicCompatible,
    ];
    let mut rows: Vec<(&'static str, bool, &'static str)> = Vec::with_capacity(providers.len() + 1);
    for p in providers {
        rows.push((
            p.as_str(),
            backend.is_provider_configured(p),
            backend.provider_source(p),
        ));
    }
    let (ollama_ready, ollama_src) = backend.ollama_readiness();
    rows.push(("ollama", ollama_ready, ollama_src));
    if json {
        let mut map = serde_json::Map::new();
        let mut details = serde_json::Map::new();
        for &(name, configured, source) in &rows {
            let status = if configured {
                "configured"
            } else {
                "not-configured"
            };
            map.insert(
                name.to_string(),
                serde_json::Value::String(status.to_string()),
            );
            details.insert(
                name.to_string(),
                serde_json::json!({
                    "configured": configured,
                    "status": status,
                    "source": source,
                }),
            );
        }
        map.insert("details".to_string(), serde_json::Value::Object(details));
        let pretty = serde_json::to_string_pretty(&serde_json::Value::Object(map))
            .map_err(|e| e.to_string())?;
        let _ = writeln!(out, "{pretty}");
    } else {
        let width = rows
            .iter()
            .map(|(n, _, _)| n.len())
            .max()
            .unwrap_or(20)
            .saturating_add(2);
        for (name, configured, source) in rows {
            let status = if configured {
                "configured"
            } else {
                "not-configured"
            };
            let _ = writeln!(out, "{name:<width$} {status:<15} (source: {source})");
        }
    }
    Ok(())
}

fn run_auth_with_backend<B: AuthSecretBackend + ?Sized, R: BufRead, W1: Write, W2: Write>(
    cmd: AuthCommands,
    backend: &B,
    mut input: R,
    out: &mut W1,
    err: &mut W2,
) -> Result<(), String> {
    match cmd {
        AuthCommands::Set { provider, json } => {
            let raw = read_bounded_secret_from_reader(&mut input)?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("API key must not be empty".to_string());
            }
            backend.set_provider_secret(provider, &SecretString::new(trimmed))?;
            if json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "action": "set",
                    "provider": provider.as_str(),
                    "stored": true,
                }))
                .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "{pretty}");
            } else {
                let _ = writeln!(
                    out,
                    "Stored {} API key securely (never echoed).",
                    provider.as_str()
                );
            }
            Ok(())
        }
        AuthCommands::Status { json } => render_auth_status(backend, json, out),
        AuthCommands::Delete { provider, json } => {
            let still_present = backend.delete_provider_secret(provider)?;
            if still_present {
                if backend.has_env_override(provider) {
                    if !json {
                        let _ = writeln!(
                            err,
                            "Removed {} API key from writable store (environment variable override is still set).",
                            provider.as_str()
                        );
                    }
                } else {
                    return Err(format!(
                        "verification failed: {} API key is still present after delete",
                        provider.as_str()
                    ));
                }
            }
            if json {
                let pretty = serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "action": "delete",
                    "provider": provider.as_str(),
                    "deleted": true,
                    "still_present_in_store": still_present,
                }))
                .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "{pretty}");
            } else {
                let _ = writeln!(out, "Removed {} API key.", provider.as_str());
            }
            Ok(())
        }
        AuthCommands::Test { .. } => {
            Err("auth test requires application runtime probe service".to_string())
        }
    }
}

#[cfg(test)]
#[path = "auth_cmd_test.rs"]
mod tests;
