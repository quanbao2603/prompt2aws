use std::io::{self, BufRead, Write};

use p2a_ports::{PortError, SecretKey, SecretReader, SecretStore, SecretString, SecretWriter};
use p2a_security::{EnvSecretStore, InMemorySecretStore, LayeredSecretStore};

use super::auth::{
    run_auth_with_backend, AuthCommands, AuthProviderArg, AuthReadBackend, AuthSecretBackend,
};

struct StoreBackend<'a>(&'a dyn SecretStore);

impl AuthReadBackend for StoreBackend<'_> {
    fn is_provider_configured(&self, provider: AuthProviderArg) -> bool {
        self.0
            .get_secret(&provider.secret_key())
            .ok()
            .flatten()
            .is_some()
    }

    fn has_env_override(&self, _provider: AuthProviderArg) -> bool {
        false
    }
}

impl AuthSecretBackend for StoreBackend<'_> {
    fn set_provider_secret(
        &self,
        provider: AuthProviderArg,
        secret: &SecretString,
    ) -> Result<(), String> {
        self.0
            .set_secret(&provider.secret_key(), secret)
            .map_err(|e| format!("failed saving {} credential: {e}", provider.as_str()))
    }

    fn delete_provider_secret(&self, provider: AuthProviderArg) -> Result<bool, String> {
        let key = provider.secret_key();
        self.0
            .delete_secret(&key)
            .map_err(|e| format!("failed deleting {} credential: {e}", provider.as_str()))?;
        Ok(self.0.get_secret(&key).ok().flatten().is_some())
    }
}

fn run_auth_with_io<R: BufRead, W1: Write, W2: Write>(
    cmd: AuthCommands,
    store: &dyn SecretStore,
    input: R,
    out: &mut W1,
    err: &mut W2,
) -> Result<(), String> {
    run_auth_with_backend(cmd, &StoreBackend(store), input, out, err)
}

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
            json: false,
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
    assert!(status_json.contains("\"ollama\": \"configured\""));
    assert!(status_json.contains("\"source\": \"keyring\""));

    // 3. Delete
    out.clear();
    let res = run_auth_with_io(
        AuthCommands::Delete {
            provider: AuthProviderArg::Openai,
            json: false,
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
    assert!(after.contains("openai                 not-configured  (source: none)"));
    assert!(after.contains("openai_compatible      not-configured  (source: none)"));
    assert!(after.contains("anthropic_compatible   not-configured  (source: none)"));
    assert!(after.contains("ollama                 configured      (source: local)"));
    assert!(!after.contains(secret_val));

    // 5. Compatible providers (`openai_compatible`, `anthropic_compatible`) round-trip cleanly with `--json`.
    for provider in [
        AuthProviderArg::OpenaiCompatible,
        AuthProviderArg::AnthropicCompatible,
    ] {
        out.clear();
        let res = run_auth_with_io(
            AuthCommands::Set {
                provider,
                json: true,
            },
            &store,
            "sk-compat-secret-xyz\n".as_bytes(),
            &mut out,
            &mut err,
        );
        assert!(res.is_ok());
        let set_out = String::from_utf8_lossy(&out);
        assert!(!set_out.contains("sk-compat-secret-xyz"));
        assert!(set_out.contains("\"stored\": true"));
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

    let layered = LayeredSecretStore::default()
        .with_read_write(Arc::clone(&primary))
        .with_read_write(Arc::clone(&secondary))
        .with_read_only(Arc::new(EnvSecretStore::new(false)));

    let mut out = Vec::new();
    let mut err = Vec::new();
    let res = run_auth_with_io(
        AuthCommands::Delete {
            provider: AuthProviderArg::Openai,
            json: false,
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
    impl SecretReader for StickySecretStore {
        fn get_secret(&self, _key: &SecretKey) -> Result<Option<SecretString>, PortError> {
            Ok(Some(SecretString::new("sk-still-stuck")))
        }
    }
    impl SecretWriter for StickySecretStore {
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
            json: false,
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
