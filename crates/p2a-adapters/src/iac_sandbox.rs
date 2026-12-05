//! Opt-in sandboxed `validate -json` CLI adapter implementing `IacCliValidatorPort` (§4 A3 & §7.1).
//!
//! Security guarantees:
//! - Uses ONLY an explicitly configured, allowlisted executable path (never hardcoded, never accepts AI args).
//! - Callers in `p2a-application` MUST run pure offline `p2a_iac::validate_hcl_files` pre-flight checks
//!   BEFORE invoking this adapter so `p2a-adapters` has zero reverse dependency on `p2a-iac` (`P1-2`).
//! - Checks cooperative `CancellationCheck`, validates staged `.tf` filenames against path traversal,
//!   runs inside a fresh isolated temp directory with cleared environment, hard process timeout + kill
//!   on timeout/cancellation, bounded streaming stdout/stderr reader threads (`max_bytes` RAM cap),
//!   mandatory `Redactor` over stdout/stderr, and unconditional cleanup (`P1-6`).
//! - NEVER executes `apply`, `destroy`, or remote state mutations.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, CancellationCheck, IacCliValidationOutcome, IacCliValidationRequest,
    IacCliValidatorPort, PortError, PortErrorCategory, MAX_IAC_CLI_OUTPUT_BYTES,
};
use p2a_security::Redactor;

/// Default hard execution timeout for sandboxed `terraform/tofu validate` (`P1-6`).
pub const DEFAULT_IAC_CLI_TIMEOUT_SECS: u64 = 20;
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(15);
const STREAM_CHUNK_BYTES: usize = 4096;

static SANDBOX_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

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
}

#[derive(Debug)]
struct BoundedCommandOutput {
    success: bool,
    exit_code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    #[cfg_attr(not(test), allow(dead_code))]
    stdout_truncated: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    stderr_truncated: bool,
}

/// Drains `reader` incrementally on a background thread while capping RAM retention strictly at
/// `max_bytes`. Excess bytes are discarded through a fixed stack buffer so pipes never deadlock
/// and memory stays strictly `O(max_bytes)`.
fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
) -> JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut captured = Vec::with_capacity(max_bytes.min(8192));
        let mut truncated = false;
        let mut chunk = [0u8; STREAM_CHUNK_BYTES];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let remaining = max_bytes.saturating_sub(captured.len());
                    if remaining > 0 {
                        let take = n.min(remaining);
                        captured.extend_from_slice(&chunk[..take]);
                        if n > take {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        (captured, truncated)
    })
}

fn finish_reader_handle(handle: Option<JoinHandle<(Vec<u8>, bool)>>) -> (Vec<u8>, bool) {
    handle
        .and_then(|h| h.join().ok())
        .unwrap_or_else(|| (Vec::new(), false))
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

        // 1. Validate staged filenames strictly before touching the filesystem or OS process APIs.
        for name in request.files.keys() {
            if name.is_empty()
                || name.contains("..")
                || name.contains('/')
                || name.contains('\\')
                || !name.ends_with(".tf")
            {
                return Err(PortError::new(
                    port_error_codes::POLICY_DENIED,
                    PortErrorCategory::PolicyDenied,
                    format!("disallowed staged HCL filename '{name}'"),
                    false,
                ));
            }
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

        if cancel.is_cancelled() {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(PortError::cancelled());
        }

        // 3. Execute ONLY read-only `validate -json -no-color` with stripped environment (zero AWS/TF secrets).
        let mut cmd = Command::new(&self.executable_path);
        cmd.arg("validate")
            .arg("-json")
            .arg("-no-color")
            .current_dir(&temp_dir)
            .env_clear();
        if let Ok(path_env) = std::env::var("PATH") {
            cmd.env("PATH", path_env);
        }
        #[cfg(windows)]
        if let Ok(sysroot) = std::env::var("SYSTEMROOT") {
            cmd.env("SYSTEMROOT", sysroot);
        }
        cmd.env("TF_IN_AUTOMATION", "1");
        cmd.env("CHECKPOINT_DISABLE", "1");

        let max_bytes = request.max_output_bytes.min(MAX_IAC_CLI_OUTPUT_BYTES);
        let output_res = run_command_with_limits(&mut cmd, self.timeout, max_bytes, cancel);
        // Unconditional temp workspace cleanup.
        let _ = fs::remove_dir_all(&temp_dir);

        let output = output_res?;
        let raw_stdout = String::from_utf8_lossy(&output.stdout);
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        let redactor = Redactor::new();
        let (stdout_redacted, _) = redactor.redact_text(&raw_stdout);
        let (stderr_redacted, _) = redactor.redact_text(&raw_stderr);

        Ok(IacCliValidationOutcome {
            valid: output.success,
            exit_code: output.exit_code,
            stdout_redacted,
            stderr_redacted,
            runner_version: "p2a-iac-sandbox/2".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Arc;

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

        // Cooperative cancellation is honoured immediately before touching FS/process.
        let cancelled = AtomicCancelFlag::new();
        cancelled.cancel();
        let cancel_res = validator.validate_hcl(&IacCliValidationRequest::default(), &cancelled);
        assert_eq!(
            cancel_res.err().map(|e| e.category),
            Some(PortErrorCategory::Cancelled)
        );

        // Path traversal / non-.tf filenames are rejected before touching FS/process.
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

        // Clean staged files reach missing-binary NotFound cleanly.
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
        let mut cmd = slow_sleep_command();
        let started = Instant::now();
        let res =
            run_command_with_limits(&mut cmd, Duration::from_millis(250), 4096, &NeverCancelled);
        let elapsed = started.elapsed();
        assert_eq!(
            res.err().map(|e| e.category),
            Some(PortErrorCategory::Timeout)
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "slow process should have been killed promptly, elapsed={elapsed:?}"
        );
    }

    #[test]
    fn sandboxed_command_runner_kills_process_on_mid_flight_cancellation() {
        let mut cmd = slow_sleep_command();
        let cancel = Arc::new(AtomicCancelFlag::new());
        let cancel_trigger = Arc::clone(&cancel);
        let trigger_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            cancel_trigger.cancel();
        });

        let started = Instant::now();
        let res = run_command_with_limits(&mut cmd, Duration::from_secs(15), 4096, cancel.as_ref());
        let _ = trigger_thread.join();
        assert_eq!(
            res.err().map(|e| e.category),
            Some(PortErrorCategory::Cancelled)
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancelled process must terminate promptly"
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
