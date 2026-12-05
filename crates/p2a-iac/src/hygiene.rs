//! Pre-generation secret hygiene scanning across IaC variables and node custom arguments.

use p2a_schema::{ArchitectureDocument, ArchitecturePage};
use p2a_security_core::Redactor;

use crate::error::IacError;

/// Blocks Terraform generation if plaintext secrets appear in `profiles.iac.variables` or node `custom_args`.
pub(crate) fn scan_secret_hygiene(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
) -> Result<(), IacError> {
    let redactor = Redactor::new();
    if let Some(iac) = canonical.profiles.iac.as_ref() {
        for (k, v) in &iac.variables {
            if redactor.contains_secret(&format!("{k}={v}")) {
                return Err(IacError::SecretDetected {
                    location: format!("profiles.iac.variables.{k}"),
                });
            }
        }
    }
    for node in &page.topology.nodes {
        if let Some(slot) = node.iac.as_ref() {
            for (k, v) in &slot.custom_args {
                if redactor.contains_secret(&format!("{k}={v}")) {
                    return Err(IacError::SecretDetected {
                        location: format!("nodes.{}.iac.custom_args.{k}", node.id),
                    });
                }
            }
        }
    }
    Ok(())
}
