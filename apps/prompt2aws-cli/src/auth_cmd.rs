//! CLI `prompt2aws auth set|status|delete` subcommand (`v1.0-to-100-percent-production-plan.md` §2 T2.1).
//!
//! Security invariants (`AGENTS.md` §7.3 & §15):
//! - Interactive input uses masked terminal prompt (`rpassword`), or reads piped stdin cleanly.
//! - NEVER echoes, prints, or logs raw secret material to stdout or stderr.

use std::io::{self, BufRead, IsTerminal as _, Write};

use clap::{Subcommand, ValueEnum};
use p2a_ports::{SecretKey, SecretStore, SecretString};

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
}

/// Executes `prompt2aws auth` using the real OS Keyring + Env layered store.
pub fn run_auth_cli(cmd: AuthCommands, store: &dyn SecretStore) -> Result<(), String> {
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    match cmd {
        AuthCommands::Set { provider } => {
            let secret = if io::stdin().is_terminal() {
                let prompt = format!("Enter {} API key (input hidden): ", provider.as_str());
                rpassword::prompt_password(&prompt)
                    .map_err(|e| format!("failed reading masked credential from terminal: {e}"))?
            } else {
                let mut line = String::new();
                io::stdin()
                    .lock()
                    .read_line(&mut line)
                    .map_err(|e| format!("failed reading credential from stdin: {e}"))?;
                line
            };
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return Err("API key must not be empty".to_string());
            }
            store
                .set_secret(&provider.secret_key(), &SecretString::new(trimmed))
                .map_err(|e| format!("failed saving {} credential: {e}", provider.as_str()))?;
            let _ = writeln!(
                out,
                "Stored {} API key securely in OS keyring (service: prompt2aws).",
                provider.as_str()
            );
            Ok(())
        }
        other => run_auth_with_io(other, store, io::empty(), &mut out, &mut err),
    }
}

/// Pure testable handler accepting injected `SecretStore` + `BufRead`/`Write` streams.
pub fn run_auth_with_io<R: BufRead, W1: Write, W2: Write>(
    cmd: AuthCommands,
    store: &dyn SecretStore,
    mut input: R,
    out: &mut W1,
    _err: &mut W2,
) -> Result<(), String> {
    match cmd {
        AuthCommands::Set { provider } => {
            let mut raw = String::new();
            input
                .read_line(&mut raw)
                .map_err(|e| format!("failed reading credential: {e}"))?;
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
            store
                .delete_secret(&provider.secret_key())
                .map_err(|e| format!("failed deleting {} credential: {e}", provider.as_str()))?;
            let _ = writeln!(out, "Removed {} API key.", provider.as_str());
            Ok(())
        }
    }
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
}
