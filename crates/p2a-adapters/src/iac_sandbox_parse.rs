use std::io::Read;
use std::thread::JoinHandle;

use p2a_ports::IacCliValidationOutcome;
use p2a_security::Redactor;

const STREAM_CHUNK_BYTES: usize = 4096;

#[derive(Debug)]
pub(super) struct BoundedCommandOutput {
    pub(super) success: bool,
    pub(super) exit_code: i32,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) stdout_truncated: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) stderr_truncated: bool,
}

/// Drains `reader` incrementally on a background thread while capping RAM retention strictly at
/// `max_bytes`. Excess bytes are discarded through a fixed stack buffer so pipes never deadlock
/// and memory stays strictly `O(max_bytes)`.
pub(super) fn spawn_bounded_reader<R: Read + Send + 'static>(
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

pub(super) fn finish_reader_handle(handle: Option<JoinHandle<(Vec<u8>, bool)>>) -> (Vec<u8>, bool) {
    handle
        .and_then(|h| h.join().ok())
        .unwrap_or_else(|| (Vec::new(), false))
}

pub(super) fn redact_sandbox_outcome(output: &BoundedCommandOutput) -> IacCliValidationOutcome {
    let raw_stdout = String::from_utf8_lossy(&output.stdout);
    let raw_stderr = String::from_utf8_lossy(&output.stderr);
    let redactor = Redactor::new();
    let (stdout_redacted, _) = redactor.redact_text(&raw_stdout);
    let (stderr_redacted, _) = redactor.redact_text(&raw_stderr);

    IacCliValidationOutcome {
        valid: output.success,
        exit_code: output.exit_code,
        stdout_redacted,
        stderr_redacted,
        runner_version: "p2a-iac-sandbox/2".to_string(),
    }
}
