//! Redacted structured logging strictly to `stderr` (keeps MCP `stdout` JSON-RPC 100% clean).

use p2a_security::Redactor;

/// Emits a redacted diagnostic line to `stderr` (never `stdout`, never raw secrets).
pub fn log_redacted_stderr(level: &str, component: &str, message: &str) {
    let redactor = Redactor::new();
    let (safe, _) = redactor.redact_text(message);
    eprintln!("[{level}] [{component}] {safe}");
}
