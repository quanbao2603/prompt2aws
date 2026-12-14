//! MCP `logging/setLevel` handler and redacted, rate-limited `notifications/message` emitter (`MCP-6`).

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::protocol::budget::sanitize_mcp_value;
use crate::protocol::rpc_framing::unix_now_secs;
use crate::protocol::McpSharedState;

/// RFC 5424 severity levels supported by MCP `2025-03-26` `logging/setLevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum McpLogLevel {
    Debug = 0,
    Info = 1,
    Notice = 2,
    Warning = 3,
    Error = 4,
    Critical = 5,
    Alert = 6,
    Emergency = 7,
}

impl McpLogLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
            Self::Alert => "alert",
            Self::Emergency => "emergency",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, (i32, String)> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "notice" => Ok(Self::Notice),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            "critical" => Ok(Self::Critical),
            "alert" => Ok(Self::Alert),
            "emergency" => Ok(Self::Emergency),
            other => Err((
                -32602,
                format!(
                    "invalid logging level '{other}'; expected one of debug, info, notice, warning, error, critical, alert, emergency"
                ),
            )),
        }
    }
}

static LAST_LOG_MS: AtomicU64 = AtomicU64::new(0);
const LOG_MIN_INTERVAL_MS: u64 = 125;

pub(crate) fn apply_logging_set_level(
    ctrl: &mut crate::protocol::SessionControlState,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let raw = params.get("level").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "missing 'level' parameter for logging/setLevel".to_string(),
        )
    })?;
    ctrl.min_log_level = McpLogLevel::parse(raw)?;
    Ok(json!({}))
}

/// Builds a sanitized `notifications/message` JSON-RPC frame if `level >= min_log_level`.
pub fn format_log_notification(
    shared: &McpSharedState,
    level: McpLogLevel,
    logger: &str,
    mut data: Value,
) -> Option<String> {
    let min_level = shared.control.lock().ok().map(|c| c.min_log_level)?;
    if level < min_level {
        return None;
    }
    let now_ms = unix_now_secs().saturating_mul(1000);
    let prev = LAST_LOG_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(prev) < LOG_MIN_INTERVAL_MS && level < McpLogLevel::Error {
        return None;
    }
    LAST_LOG_MS.store(now_ms, Ordering::Relaxed);

    sanitize_mcp_value(&mut data);
    let frame = json!({
        "jsonrpc": "2.0",
        "method": "notifications/message",
        "params": {
            "level": level.as_str(),
            "logger": logger,
            "data": data
        }
    });
    Some(frame.to_string())
}

/// Best-effort non-blocking log emission through the active stdio notification channel (no-op on HTTP).
pub fn emit_mcp_log_notification(
    shared: &McpSharedState,
    level: McpLogLevel,
    logger: &str,
    data: Value,
) {
    let Some(tx) = shared.stdio_notify_sender() else {
        return;
    };
    if let Some(frame) = format_log_notification(shared, level, logger, data) {
        let _ = tx.try_send(frame);
    }
}

pub(crate) fn emit_stdio_log(
    shared: &McpSharedState,
    level: McpLogLevel,
    logger: &str,
    data: Value,
) {
    emit_mcp_log_notification(shared, level, logger, data);
}
