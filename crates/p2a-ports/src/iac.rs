//! Pure port for optional sandboxed external IaC CLI validation (`terraform validate -json`).
//!
//! Never exposes `apply` or `destroy`; all mutations are forbidden at the port boundary (§4 A3 & §7.1).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cancellation::CancellationCheck;
use crate::error::PortError;

pub const DEFAULT_IAC_CLI_TIMEOUT_SECS: u64 = 20;
pub const MAX_IAC_CLI_OUTPUT_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacCliValidationRequest {
    pub files: BTreeMap<String, String>,
    pub timeout_secs: u64,
    pub max_output_bytes: usize,
    #[serde(default)]
    pub plugin_dir: Option<String>,
}

impl Default for IacCliValidationRequest {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            timeout_secs: DEFAULT_IAC_CLI_TIMEOUT_SECS,
            max_output_bytes: MAX_IAC_CLI_OUTPUT_BYTES,
            plugin_dir: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacCliValidationOutcome {
    pub valid: bool,
    pub exit_code: i32,
    pub stdout_redacted: String,
    pub stderr_redacted: String,
    pub runner_version: String,
}

/// Optional read-only IaC CLI validator port (implemented by sandboxed adapter in `p2a-adapters`).
///
/// Callers in `p2a-application` MUST run offline static security validation (`p2a_iac::validate_hcl_files`)
/// BEFORE invoking this port so outbound adapters never depend on `p2a-iac` (`P1-2`).
pub trait IacCliValidatorPort: Send + Sync {
    fn validate_hcl(
        &self,
        request: &IacCliValidationRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacCliValidationOutcome, PortError>;
}
