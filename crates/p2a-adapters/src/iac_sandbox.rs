//! Opt-in sandboxed `validate -json` CLI adapter implementing `IacCliValidatorPort` (§4 A3 & §7.1).
//!
//! Security guarantees:
//! - Uses ONLY an explicitly configured, allowlisted executable path (never hardcoded, never accepts AI args).
//! - Runs pure offline `p2a_iac::validate_hcl_files` pre-flight check FIRST to block remote backends,
//!   `local-exec`/`remote-exec` provisioners, module path escapes, and plaintext secrets BEFORE spawning.
//! - Runs inside a fresh isolated temp directory with cleared environment, bounded output size,
//!   mandatory `Redactor` over stdout/stderr, and unconditional cleanup.
//! - NEVER executes `apply`, `destroy`, or remote state mutations.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static SANDBOX_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

use p2a_iac::validate_hcl_files;
use p2a_ports::{
    port_error_codes, IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    PortError, PortErrorCategory, MAX_IAC_CLI_OUTPUT_BYTES,
};
use p2a_security::Redactor;

#[derive(Debug, Clone)]
pub struct SandboxedIacCliValidator {
    executable_path: PathBuf,
}

impl SandboxedIacCliValidator {
    /// Creates a sandboxed validator bound strictly to an explicitly configured binary path.
    pub fn new(executable_path: impl Into<PathBuf>) -> Result<Self, PortError> {
        let path = executable_path.into();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let allowed = matches!(
            file_name.as_str(),
            "terraform" | "terraform.exe" | "tofu" | "tofu.exe"
        );
        if !allowed {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                format!(
                    "IaC CLI validator binary '{file_name}' is not in the allowlist (terraform/tofu)"
                ),
                false,
            ));
        }
        Ok(Self {
            executable_path: path,
        })
    }

    pub fn executable_path(&self) -> &Path {
        &self.executable_path
    }
}

impl IacCliValidatorPort for SandboxedIacCliValidator {
    fn validate_hcl(
        &self,
        request: &IacCliValidationRequest,
    ) -> Result<IacCliValidationOutcome, PortError> {
        // 1. Mandatory offline static security pre-flight check before touching OS process APIs.
        let static_rep = validate_hcl_files(&request.files);
        if !static_rep.valid {
            let summary: Vec<String> = static_rep
                .diagnostics
                .iter()
                .map(|d| format!("[{}] {}:{} {}", d.code, d.file, d.line, d.message))
                .collect();
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                format!(
                    "static HCL security gate blocked CLI execution: {}",
                    summary.join("; ")
                ),
                false,
            ));
        }

        if !self.executable_path.exists() {
            return Err(PortError::new(
                port_error_codes::NOT_FOUND,
                PortErrorCategory::NotFound,
                format!(
                    "configured IaC validator binary does not exist: '{}'",
                    self.executable_path.display()
                ),
                false,
            ));
        }

        // 2. Stage files safely in a dedicated unique temp workspace (thread-safe & rejects path traversal).
        let seq = SANDBOX_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_dir = std::env::temp_dir().join(format!(
            "p2a_iac_validate_sandbox_{}_{}_{}",
            std::process::id(),
            seq,
            request.files.len()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed creating sandbox temp workspace: {e}"),
                false,
            )
        })?;

        for (name, content) in &request.files {
            if name.contains("..")
                || name.contains('/')
                || name.contains('\\')
                || !name.ends_with(".tf")
            {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(PortError::new(
                    port_error_codes::POLICY_DENIED,
                    PortErrorCategory::PolicyDenied,
                    format!("disallowed staged HCL filename '{name}'"),
                    false,
                ));
            }
            if let Err(e) = fs::write(temp_dir.join(name), content.as_bytes()) {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    format!("failed staging HCL file '{name}': {e}"),
                    false,
                ));
            }
        }

        // 3. Execute ONLY read-only `validate -json -no-color` with stripped environment (zero AWS/TF secrets).
        let mut cmd = Command::new(&self.executable_path);
        cmd.arg("validate")
            .arg("-json")
            .arg("-no-color")
            .current_dir(&temp_dir)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Ok(path_env) = std::env::var("PATH") {
            cmd.env("PATH", path_env);
        }
        cmd.env("TF_IN_AUTOMATION", "1");
        cmd.env("CHECKPOINT_DISABLE", "1");

        let output_res = cmd.output();
        // Unconditional temp workspace cleanup.
        let _ = fs::remove_dir_all(&temp_dir);

        let output = output_res.map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed executing sandboxed IaC CLI validate: {e}"),
                false,
            )
        })?;

        let max_bytes = request.max_output_bytes.min(MAX_IAC_CLI_OUTPUT_BYTES);
        let raw_stdout =
            String::from_utf8_lossy(&output.stdout[..output.stdout.len().min(max_bytes)]);
        let raw_stderr =
            String::from_utf8_lossy(&output.stderr[..output.stderr.len().min(max_bytes)]);
        let redactor = Redactor::new();
        let (stdout_redacted, _) = redactor.redact_text(&raw_stdout);
        let (stderr_redacted, _) = redactor.redact_text(&raw_stderr);
        let exit_code = output.status.code().unwrap_or(-1);

        Ok(IacCliValidationOutcome {
            valid: output.status.success(),
            exit_code,
            stdout_redacted,
            stderr_redacted,
            runner_version: "p2a-iac-sandbox/1".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn sandboxed_validator_enforces_allowlist_and_blocks_hostile_hcl_before_exec() {
        assert!(SandboxedIacCliValidator::new("/usr/bin/bash").is_err());

        let fake_tf = std::env::temp_dir()
            .join("p2a_nonexistent_iac_cli_bin_dir")
            .join("terraform");
        let validator = SandboxedIacCliValidator::new(&fake_tf)
            .ok()
            .unwrap_or_else(|| unreachable!());

        let mut hostile = BTreeMap::new();
        hostile.insert(
            "main.tf".to_string(),
            r#"resource "aws_instance" "x" { provisioner "local-exec" { command = "id" } }"#
                .to_string(),
        );
        let res = validator.validate_hcl(&IacCliValidationRequest {
            files: hostile,
            ..Default::default()
        });
        assert_eq!(
            res.err().map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );

        let mut clean = BTreeMap::new();
        clean.insert(
            "main.tf".to_string(),
            r#"resource "aws_s3_bucket" "ok" { bucket = "safe-bucket" }"#.to_string(),
        );
        let missing = validator.validate_hcl(&IacCliValidationRequest {
            files: clean,
            ..Default::default()
        });
        assert_eq!(
            missing.err().map(|e| e.category),
            Some(PortErrorCategory::NotFound)
        );
    }
}
