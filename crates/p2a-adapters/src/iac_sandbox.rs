//! Opt-in sandboxed `validate -json` CLI adapter implementing `IacCliValidatorPort` (§4 A3 & §7.1).
//!
//! Security guarantees:
//! - Uses ONLY an explicitly configured, allowlisted executable path (never hardcoded, never accepts AI args).
//! - Callers in `p2a-application` MUST run pure offline `p2a_iac::validate_hcl_files` pre-flight checks
//!   BEFORE invoking this adapter so `p2a-adapters` has zero reverse dependency on `p2a-iac` (`P1-2`).
//! - Checks cooperative `CancellationCheck`, validates staged `.tf` filenames against path traversal,
//!   validates optional read-only `plugin_dir` mirror (`-plugin-dir` / `TF_PLUGIN_CACHE_DIR`),
//!   runs inside a fresh isolated temp directory with cleared environment, hard process timeout + kill
//!   on timeout/cancellation, bounded streaming stdout/stderr reader threads (`max_bytes` RAM cap),
//!   mandatory `Redactor` over stdout/stderr, and unconditional cleanup (`P1-6`, `CORE-P1-4`).
//! - NEVER executes `apply`, `destroy`, or remote state mutations.

#[path = "iac_sandbox_guard.rs"]
mod iac_sandbox_guard;
#[path = "iac_sandbox_parse.rs"]
mod iac_sandbox_parse;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, CancellationCheck, IacCliValidationOutcome, IacCliValidationRequest,
    IacCliValidatorPort, PortError, PortErrorCategory, MAX_IAC_CLI_OUTPUT_BYTES,
};

use iac_sandbox_guard::{
    validate_and_canonicalize_plugin_dir, validate_executable_allowlist, validate_staged_filenames,
    SandboxWorkspace,
};
use iac_sandbox_parse::{
    finish_reader_handle, redact_sandbox_outcome, spawn_bounded_reader, BoundedCommandOutput,
};

/// Default hard execution timeout for sandboxed `terraform/tofu validate` (`P1-6`).
pub const DEFAULT_IAC_CLI_TIMEOUT_SECS: u64 = 20;
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(15);

#[derive(Debug, Clone)]
pub struct SandboxedIacCliValidator {
    executable_path: PathBuf,
    timeout: Duration,
}

impl SandboxedIacCliValidator {
    /// Creates a sandboxed validator bound strictly to an explicitly configured binary path
    /// with the default hard timeout (`DEFAULT_IAC_CLI_TIMEOUT_SECS = 20s`).
    pub fn new(executable_path: impl Into<PathBuf>) -> Result<Self, PortError> {
        let path = executable_path.into();
        validate_executable_allowlist(&path)?;
        Ok(Self {
            executable_path: path,
            timeout: Duration::from_secs(DEFAULT_IAC_CLI_TIMEOUT_SECS),
        })
    }

    /// Overrides the hard execution timeout (minimum 50ms).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.max(Duration::from_millis(50));
        self
    }

    pub fn executable_path(&self) -> &Path {
        &self.executable_path
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Computes effective execution timeout honoring `requested_secs` clamped by policy max `self.timeout`.
    pub fn effective_timeout(&self, requested_secs: u64) -> Duration {
        if requested_secs == 0 {
            self.timeout
        } else {
            Duration::from_secs(requested_secs).min(self.timeout)
        }
    }
}

fn configure_sandbox_env(cmd: &mut Command, work_dir: &Path, plugin_dir: Option<&Path>) {
    cmd.current_dir(work_dir).env_clear();
    if let Ok(path_env) = std::env::var("PATH") {
        cmd.env("PATH", path_env);
    }
    #[cfg(windows)]
    if let Ok(sysroot) = std::env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sysroot);
    }
    cmd.env("TF_IN_AUTOMATION", "1");
    cmd.env("CHECKPOINT_DISABLE", "1");
    if let Some(dir) = plugin_dir {
        cmd.env("TF_PLUGIN_CACHE_DIR", dir);
    }
}

/// Spawns `cmd` with piped stdout/stderr, enforces hard `timeout` and cooperative `cancel`
/// (killing and reaping the child immediately on either), and bounds stdout/stderr capture to
/// `max_bytes` per stream (`P1-6`).
fn run_command_with_limits(
    cmd: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    cancel: &dyn CancellationCheck,
) -> Result<BoundedCommandOutput, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed executing sandboxed IaC CLI validate: {e}"),
                false,
            )
        })?;

    let stdout_handle = child
        .stdout
        .take()
        .map(|out| spawn_bounded_reader(out, max_bytes));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| spawn_bounded_reader(err, max_bytes));

    let started = Instant::now();
    let status = loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = finish_reader_handle(stdout_handle);
            let _ = finish_reader_handle(stderr_handle);
            return Err(PortError::cancelled());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = finish_reader_handle(stdout_handle);
                    let _ = finish_reader_handle(stderr_handle);
                    return Err(PortError::new(
                        port_error_codes::TIMEOUT,
                        PortErrorCategory::Timeout,
                        format!(
                            "sandboxed IaC CLI validate timed out after {}ms",
                            timeout.as_millis()
                        ),
                        true,
                    ));
                }
                std::thread::sleep(PROCESS_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = finish_reader_handle(stdout_handle);
                let _ = finish_reader_handle(stderr_handle);
                return Err(PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    format!("failed polling sandboxed IaC CLI process: {e}"),
                    false,
                ));
            }
        }
    };

    let (stdout, stdout_truncated) = finish_reader_handle(stdout_handle);
    let (stderr, stderr_truncated) = finish_reader_handle(stderr_handle);

    Ok(BoundedCommandOutput {
        success: status.success(),
        exit_code: status.code().unwrap_or(-1),
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
    })
}

impl IacCliValidatorPort for SandboxedIacCliValidator {
    fn validate_hcl(
        &self,
        request: &IacCliValidationRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacCliValidationOutcome, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }

        // 1. Validate staged filenames and optional read-only plugin_dir mirror before FS/process calls.
        validate_staged_filenames(&request.files)?;
        let plugin_dir = match request.plugin_dir.as_deref() {
            Some(raw) => Some(validate_and_canonicalize_plugin_dir(raw)?),
            None => None,
        };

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

        // 2. Stage files safely in an isolated unique temp workspace (Drop guarantees cleanup).
        let workspace = SandboxWorkspace::create_and_stage(&request.files)?;
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }

        let max_bytes = request.max_output_bytes.min(MAX_IAC_CLI_OUTPUT_BYTES);
        let effective_timeout = self.effective_timeout(request.timeout_secs);
        let started = Instant::now();

        // 3. When a whitelisted local plugin mirror is supplied, run offline `init -backend=false -plugin-dir=...`.
        if let Some(ref mirror_dir) = plugin_dir {
            let mut init_cmd = Command::new(&self.executable_path);
            init_cmd
                .arg("init")
                .arg("-backend=false")
                .arg("-input=false")
                .arg("-no-color")
                .arg("-plugin-dir")
                .arg(mirror_dir);
            configure_sandbox_env(&mut init_cmd, workspace.path(), Some(mirror_dir));
            let init_out =
                run_command_with_limits(&mut init_cmd, effective_timeout, max_bytes, cancel)?;
            if !init_out.success {
                return Ok(redact_sandbox_outcome(&init_out));
            }
        }

        let remaining = effective_timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(PortError::new(
                port_error_codes::TIMEOUT,
                PortErrorCategory::Timeout,
                format!(
                    "sandboxed IaC CLI validate timed out after {}ms",
                    effective_timeout.as_millis()
                ),
                true,
            ));
        }

        // 4. Execute ONLY read-only `validate -json -no-color` with stripped environment (zero AWS/TF secrets).
        let mut cmd = Command::new(&self.executable_path);
        cmd.arg("validate").arg("-json").arg("-no-color");
        configure_sandbox_env(&mut cmd, workspace.path(), plugin_dir.as_deref());

        let output = run_command_with_limits(&mut cmd, remaining, max_bytes, cancel)?;
        Ok(redact_sandbox_outcome(&output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use p2a_ports::{AtomicCancelFlag, NeverCancelled};

    fn slow_sleep_command() -> Command {
        #[cfg(windows)]
        {
            let mut c = Command::new("ping");
            c.args(["-n", "20", "127.0.0.1"]);
            c
        }
        #[cfg(not(windows))]
        {
            let mut c = Command::new("sleep");
            c.arg("20");
            c
        }
    }

    fn oversized_stdout_command() -> Command {
        #[cfg(windows)]
        {
            let mut c = Command::new("powershell");
            c.args([
                "-NoProfile",
                "-Command",
                "[Console]::Out.Write(('A' * 65536))",
            ]);
            c
        }
        #[cfg(not(windows))]
        {
            let mut c = Command::new("sh");
            c.args(["-c", "head -c 65536 /dev/zero | tr '\\0' 'A'"]);
            c
        }
    }

    #[test]
    fn sandboxed_validator_enforces_allowlist_filename_guard_and_cancellation() {
        assert!(SandboxedIacCliValidator::new("/usr/bin/bash").is_err());

        let fake_tf = std::env::temp_dir()
            .join("p2a_nonexistent_iac_cli_bin_dir")
            .join("terraform");
        let validator = SandboxedIacCliValidator::new(&fake_tf)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            validator.timeout(),
            Duration::from_secs(DEFAULT_IAC_CLI_TIMEOUT_SECS)
        );
        let custom = validator.clone().with_timeout(Duration::from_secs(5));
        assert_eq!(custom.timeout(), Duration::from_secs(5));

        let cancelled = AtomicCancelFlag::new();
        cancelled.cancel();
        let cancel_res = validator.validate_hcl(&IacCliValidationRequest::default(), &cancelled);
        assert_eq!(
            cancel_res.err().map(|e| e.category),
            Some(PortErrorCategory::Cancelled)
        );

        let mut traversal = BTreeMap::new();
        traversal.insert(
            "../escape.tf".to_string(),
            r#"resource "aws_s3_bucket" "x" {}"#.to_string(),
        );
        let traversal_res = validator.validate_hcl(
            &IacCliValidationRequest {
                files: traversal,
                ..Default::default()
            },
            &NeverCancelled,
        );
        assert_eq!(
            traversal_res.err().map(|e| e.category),
            Some(PortErrorCategory::PolicyDenied)
        );

        let mut clean = BTreeMap::new();
        clean.insert(
            "main.tf".to_string(),
            r#"resource "aws_s3_bucket" "ok" { bucket = "safe-bucket" }"#.to_string(),
        );
        let missing = validator.validate_hcl(
            &IacCliValidationRequest {
                files: clean,
                ..Default::default()
            },
            &NeverCancelled,
        );
        assert_eq!(
            missing.err().map(|e| e.category),
            Some(PortErrorCategory::NotFound)
        );
    }

    #[test]
    fn sandboxed_command_runner_enforces_hard_timeout_and_kills_slow_process() {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut cmd = slow_sleep_command();
            let res = run_command_with_limits(
                &mut cmd,
                Duration::from_millis(250),
                4096,
                &NeverCancelled,
            );
            let _ = tx.send(res);
        });
        let res = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| {
            Err(PortError::new(
                "TEST_RECV_TIMEOUT",
                PortErrorCategory::Internal,
                "slow process should have been killed promptly",
                false,
            ))
        });
        let _ = worker.join();
        assert_eq!(
            res.err().map(|e| e.category),
            Some(PortErrorCategory::Timeout)
        );
    }

    #[test]
    fn sandboxed_command_runner_kills_process_on_mid_flight_cancellation() {
        struct CancelAfterPolls(std::sync::atomic::AtomicUsize);
        impl CancellationCheck for CancelAfterPolls {
            fn is_cancelled(&self) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut cmd = slow_sleep_command();
            let cancel = CancelAfterPolls(std::sync::atomic::AtomicUsize::new(0));
            let res = run_command_with_limits(&mut cmd, Duration::from_secs(15), 4096, &cancel);
            let _ = tx.send(res);
        });
        let res = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| {
            Err(PortError::new(
                "TEST_RECV_TIMEOUT",
                PortErrorCategory::Internal,
                "cancelled process must terminate promptly",
                false,
            ))
        });
        let _ = worker.join();
        assert_eq!(
            res.err().map(|e| e.category),
            Some(PortErrorCategory::Cancelled)
        );
    }

    #[test]
    fn sandboxed_command_runner_caps_oversized_stdout_streaming_safely() {
        let mut cmd = oversized_stdout_command();
        let out = run_command_with_limits(&mut cmd, Duration::from_secs(15), 512, &NeverCancelled)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(out.success);
        assert_eq!(out.stdout.len(), 512);
        assert!(out.stdout_truncated);
        assert!(!out.stderr_truncated);
        assert!(out.stdout.iter().all(|&b| b == b'A'));
    }
}
