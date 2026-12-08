//! Pre-generation secret hygiene scanning across IaC variables, node custom arguments, and metadata.

use p2a_schema::{ArchitectureDocument, ArchitecturePage};
use p2a_security_core::Redactor;
use serde_json::Value;

use crate::error::IacError;

/// Blocks IaC generation if plaintext secrets appear in `profiles.iac.variables`,
/// node `custom_args`, or node `metadata`.
pub(crate) fn scan_secret_hygiene(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
) -> Result<(), IacError> {
    let redactor = Redactor::new();
    if let Some(iac) = canonical.profiles.iac.as_ref() {
        for (k, v) in &iac.variables {
            if value_contains_secret(&redactor, k, v, 0) {
                return Err(IacError::SecretDetected {
                    location: format!("profiles.iac.variables.{k}"),
                });
            }
        }
    }
    for node in &page.topology.nodes {
        if let Some(slot) = node.iac.as_ref() {
            for (k, v) in &slot.custom_args {
                if value_contains_secret(&redactor, k, v, 0) {
                    return Err(IacError::SecretDetected {
                        location: format!("nodes.{}.iac.custom_args.{k}", node.id),
                    });
                }
            }
        }
        for (k, v) in &node.metadata {
            if value_contains_secret(&redactor, k, v, 0) {
                return Err(IacError::SecretDetected {
                    location: format!("nodes.{}.metadata.{k}", node.id),
                });
            }
        }
    }
    Ok(())
}

fn value_contains_secret(redactor: &Redactor, key: &str, val: &Value, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    match val {
        Value::String(s) => redactor.contains_secret(&format!("{key}={s}")),
        Value::Array(arr) => arr
            .iter()
            .any(|item| value_contains_secret(redactor, key, item, depth + 1)),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| value_contains_secret(redactor, k, v, depth + 1)),
        _ => false,
    }
}

/// Redacts any secret sentinel that may appear in untrusted diagram labels or descriptions.
pub(crate) fn redact_untrusted_text(raw: &str) -> String {
    let (clean, _) = Redactor::new().redact_text(raw);
    clean
}
