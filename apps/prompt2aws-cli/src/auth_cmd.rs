//! CLI `prompt2aws auth set|status|delete` subcommand (`v1.0-to-100-percent-production-plan.md` §2 T2.1).
//!
//! Security invariants (`AGENTS.md` §7.3 & §15):
//! - Interactive input uses masked terminal prompt (`rpassword`), or reads piped stdin cleanly.
//! - NEVER echoes, prints, or logs raw secret material to stdout or stderr.

use std::io::{self, BufRead, Write};

use clap::{Subcommand, ValueEnum};
use p2a_application::{AppServices, ProbeModelRequest};
use p2a_ports::{CancellationCheck, SecretKey, SecretStore, SecretString};

use crate::commands::input::{read_bounded_secret, read_bounded_secret_from_reader};
use crate::commands::progress::run_cancellable_async;
use crate::commands::CliFailure;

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
        match self {
            Self::Openai => SecretKey::openai_api_key(),
            Self::Gemini => SecretKey::gemini_api_key(),
            Self::Bedrock => SecretKey::bedrock_api_key(),
            Self::OpenaiCompatible => SecretKey::openai_compatible_api_key(),
            Self::AnthropicCompatible => SecretKey::anthropic_compatible_api_key(),
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Store a BYOK API key securely in the OS Keyring (reads masked stdin; never echoed).
    Set {
        /// Target AI provider.
        #[arg(value_enum)]
        provider: AuthProviderArg,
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

/// Executes `prompt2aws auth` using the real OS Keyring + Env layered store.
pub fn run_auth_cli(
    cmd: AuthCommands,
    services: &AppServices,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let store = services.secret_store.as_ref();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    match cmd {
        AuthCommands::Set { provider } => {
            let prompt = format!("Enter {} API key (input hidden): ", provider.as_str());
            let secret = read_bounded_secret(&prompt)?;
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return Err(CliFailure::runtime("API key must not be empty"));
            }
            store
                .set_secret(&provider.secret_key(), &SecretString::new(trimmed))
                .map_err(|e| {
                    CliFailure::runtime(format!(
                        "failed saving {} credential: {e}",
                        provider.as_str()
                    ))
                })?;
            let _ = writeln!(
                out,
                "Stored {} API key securely in OS keyring (service: prompt2aws).",
                provider.as_str()
            );
            Ok(())
        }
        AuthCommands::Test {
            provider,
            model,
            base_url,
            region,
            deadline_ms,
            json,
        } => {
            let (probe, _, _) = run_cancellable_async(tokio_rt, deadline_ms, |cancel| {
                let models = &services.models;
                let proto = provider.as_str().to_string();
                async move {
                    let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
                    models
                        .probe_provider(
                            ProbeModelRequest {
                                profile_id: None,
                                protocol_or_provider: proto,
                                model_id: model,
                                base_url,
                                aws_region: region,
                                inline_api_key: None,
                                use_session_byok_fallback: true,
                            },
                            cancel_ref,
                        )
                        .await
                }
            })?;
            if json {
                let pretty = serde_json::to_string_pretty(&probe)
                    .map_err(|e| CliFailure::runtime(e.to_string()))?;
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
                    provider.as_str(),
                    probe.message
                )));
            }
            Ok(())
        }
        other => run_auth_with_io(other, store, io::empty(), &mut out, &mut err)
            .map_err(CliFailure::runtime),
    }
}

/// Pure testable handler accepting injected `SecretStore` + `BufRead`/`Write` streams.
pub fn run_auth_with_io<R: BufRead, W1: Write, W2: Write>(
    cmd: AuthCommands,
    store: &dyn SecretStore,
    mut input: R,
    out: &mut W1,
    err: &mut W2,
) -> Result<(), String> {
    match cmd {
        AuthCommands::Set { provider } => {
            let raw = read_bounded_secret_from_reader(&mut input)?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("API key must not be empty".to_string());
            }
            store
                .set_secret(&provider.secret_key(), &SecretString::new(trimmed))
                .map_err(|e| format!("failed saving {} credential: {e}", provider.as_str()))?;
            let _ = writeln!(
                out,
                "Stored {} API key securely (never echoed).",
                provider.as_str()
            );
            Ok(())
        }
        AuthCommands::Status { json } => {
            let providers = [
                AuthProviderArg::Openai,
                AuthProviderArg::Gemini,
                AuthProviderArg::Bedrock,
                AuthProviderArg::OpenaiCompatible,
                AuthProviderArg::AnthropicCompatible,
            ];
            let mut rows = Vec::with_capacity(providers.len());
            for p in providers {
                let configured = store.get_secret(&p.secret_key()).ok().flatten().is_some();
                rows.push((p.as_str(), configured));
            }
            if json {
                let mut map = serde_json::Map::new();
                for (name, configured) in rows {
                    map.insert(
                        name.to_string(),
                        serde_json::Value::String(if configured {
                            "configured".to_string()
                        } else {
                            "not-configured".to_string()
                        }),
                    );
                }
                let pretty = serde_json::to_string_pretty(&serde_json::Value::Object(map))
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(out, "{pretty}");
            } else {
                for (name, configured) in rows {
                    let status = if configured {
                        "configured"
                    } else {
                        "not-configured"
                    };
                    let _ = writeln!(out, "{name:<10} {status}");
                }
            }
            Ok(())
        }
        AuthCommands::Delete { provider } => {
            let key = provider.secret_key();
            store
                .delete_secret(&key)
                .map_err(|e| format!("failed deleting {} credential: {e}", provider.as_str()))?;
            if let Ok(Some(_)) = store.get_secret(&key) {
                if has_active_env_override(&key) {
                    let _ = writeln!(
                        err,
                        "Removed {} API key from writable store (environment variable override is still set).",
                        provider.as_str()
                    );
                } else {
                    return Err(format!(
                        "verification failed: {} API key is still present after delete",
                        provider.as_str()
                    ));
                }
            }
            let _ = writeln!(out, "Removed {} API key.", provider.as_str());
            Ok(())
        }
        AuthCommands::Test { .. } => {
            Err("auth test requires application runtime probe service".to_string())
        }
    }
}

fn has_active_env_override(key: &SecretKey) -> bool {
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

#[cfg(test)]
mod tests {
    use p2a_security::InMemorySecretStore;

    use super::*;

    #[test]
    fn auth_set_status_delete_never_leaks_secret_to_stdout_or_stderr() {
        let store = InMemorySecretStore::new();
        let secret_val = "sk-live-super-secret-do-not-print-987654";

        // 1. Set
        let mut out = Vec::new();
        let mut err = Vec::new();
        let res = run_auth_with_io(
            AuthCommands::Set {
                provider: AuthProviderArg::Openai,
            },
            &store,
            format!("{secret_val}\n").as_bytes(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());
        let out_str = String::from_utf8_lossy(&out);
        let err_str = String::from_utf8_lossy(&err);
        assert!(!out_str.contains(secret_val));
        assert!(!err_str.contains(secret_val));

        // 2. Status (text & JSON)
        out.clear();
        err.clear();
        let res = run_auth_with_io(
            AuthCommands::Status { json: true },
            &store,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());
        let status_json = String::from_utf8_lossy(&out);
        assert!(!status_json.contains(secret_val));
        assert!(status_json.contains("\"openai\": \"configured\""));
        assert!(status_json.contains("\"gemini\": \"not-configured\""));

        // 3. Delete
        out.clear();
        let res = run_auth_with_io(
            AuthCommands::Delete {
                provider: AuthProviderArg::Openai,
            },
            &store,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());

        // 4. Status after delete -> not-configured
        out.clear();
        let res = run_auth_with_io(
            AuthCommands::Status { json: false },
            &store,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());
        let after = String::from_utf8_lossy(&out);
        assert!(after.contains("openai     not-configured"));
        assert!(after.contains("openai_compatible not-configured"));
        assert!(after.contains("anthropic_compatible not-configured"));
        assert!(!after.contains(secret_val));

        // 5. Compatible providers (`openai_compatible`, `anthropic_compatible`) round-trip cleanly.
        for provider in [
            AuthProviderArg::OpenaiCompatible,
            AuthProviderArg::AnthropicCompatible,
        ] {
            out.clear();
            let res = run_auth_with_io(
                AuthCommands::Set { provider },
                &store,
                "sk-compat-secret-xyz\n".as_bytes(),
                &mut out,
                &mut err,
            );
            assert!(res.is_ok());
            assert!(!String::from_utf8_lossy(&out).contains("sk-compat-secret-xyz"));
        }
        out.clear();
        let res = run_auth_with_io(
            AuthCommands::Status { json: true },
            &store,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());
        let compat_json = String::from_utf8_lossy(&out);
        assert!(compat_json.contains("\"openai_compatible\": \"configured\""));
        assert!(compat_json.contains("\"anthropic_compatible\": \"configured\""));
    }

    #[test]
    fn auth_delete_clears_all_writable_layers_and_verifies_removal() {
        use p2a_ports::PortError;
        use p2a_security::{EnvSecretStore, LayeredSecretStore};
        use std::sync::Arc;

        let primary = Arc::new(InMemorySecretStore::new());
        let secondary = Arc::new(InMemorySecretStore::new());
        let key = AuthProviderArg::Openai.secret_key();
        assert!(primary
            .set_secret(&key, &SecretString::new("sk-primary-secret"))
            .is_ok());
        assert!(secondary
            .set_secret(&key, &SecretString::new("sk-secondary-secret"))
            .is_ok());

        let layered = LayeredSecretStore::new(vec![
            Box::new(Arc::clone(&primary)),
            Box::new(Arc::clone(&secondary)),
            Box::new(EnvSecretStore::new(false)),
        ]);

        let mut out = Vec::new();
        let mut err = Vec::new();
        let res = run_auth_with_io(
            AuthCommands::Delete {
                provider: AuthProviderArg::Openai,
            },
            &layered,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok(), "delete failed: {:?}", res.err());
        assert_eq!(primary.get_secret(&key).ok().flatten(), None);
        assert_eq!(secondary.get_secret(&key).ok().flatten(), None);
        assert_eq!(layered.get_secret(&key).ok().flatten(), None);

        // Broken store that silently ignores delete must fail post-delete verification.
        struct StickySecretStore;
        impl SecretStore for StickySecretStore {
            fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
                Ok(Some(SecretString::new("sk-still-stuck")))
            }
            fn set_secret(&self, _key: &SecretKey, _v: &SecretString) -> Result<(), PortError> {
                Ok(())
            }
            fn delete_secret(&self, _key: &SecretKey) -> Result<(), PortError> {
                Ok(())
            }
        }
        let sticky_res = run_auth_with_io(
            AuthCommands::Delete {
                provider: AuthProviderArg::Gemini,
            },
            &StickySecretStore,
            io::empty(),
            &mut out,
            &mut err,
        );
        assert!(sticky_res.is_err());
        assert!(sticky_res
            .err()
            .unwrap_or_default()
            .contains("verification failed"));
    }
}
