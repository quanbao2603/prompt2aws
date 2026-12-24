//! MCP `logging/setLevel` handler and redacted, rate-limited `notifications/message` emitter (`MCP-6`).

use serde_json::{json, Value};

pub use crate::era::{apply_logging_set_level, McpLogLevel};
use crate::state::{McpExecutionContext, McpSharedState};

const LOG_MIN_INTERVAL_MS: u64 = 125;

/// Builds a sanitized `notifications/message` JSON-RPC frame if `level >= min_log_level`.
pub fn format_log_notification(
    shared: &McpSharedState,
    level: McpLogLevel,
    logger: &str,
    mut data: Value,
) -> Option<String> {
    let min_level = shared.min_log_level()?;
    if level < min_level {
        return None;
    }
    let now_ms = crate::rpc_framing::unix_now_secs().saturating_mul(1000);
    if !shared.try_claim_log_window(now_ms, LOG_MIN_INTERVAL_MS, level >= McpLogLevel::Error) {
        return None;
    }

    crate::budget::sanitize_mcp_value(&mut data);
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

pub(crate) fn refresh_workspace_policy_logged(shared: &McpSharedState) -> bool {
    let outcome = shared.refresh_workspace_policy_outcome();
    if outcome.visibility_changed {
        let level = if outcome.diagnostics.failed_closed {
            McpLogLevel::Warning
        } else {
            McpLogLevel::Notice
        };
        emit_mcp_log_notification(
            shared,
            level,
            "policy",
            json!({
                "event": "workspace_policy_changed",
                "policy_status": outcome.diagnostics.policy_status,
                "failed_closed": outcome.diagnostics.failed_closed,
            }),
        );
    }
    outcome.visibility_changed
}

pub(crate) fn refresh_workspace_policy_logged_ctx(ctx: &McpExecutionContext) -> bool {
    let outcome = ctx.refresh_workspace_policy_outcome();
    if outcome.visibility_changed {
        let Some(tx) = ctx.stdio_notify_sender() else {
            return true;
        };
        let level = if outcome.diagnostics.failed_closed {
            McpLogLevel::Warning
        } else {
            McpLogLevel::Notice
        };
        let min_level = ctx.min_log_level();
        if let Some(min) = min_level {
            if level >= min {
                let now_ms = crate::rpc_framing::unix_now_secs().saturating_mul(1000);
                if ctx.try_claim_log_window(
                    now_ms,
                    LOG_MIN_INTERVAL_MS,
                    level >= McpLogLevel::Error,
                ) {
                    let mut data = json!({
                        "event": "workspace_policy_changed",
                        "policy_status": outcome.diagnostics.policy_status,
                        "failed_closed": outcome.diagnostics.failed_closed,
                    });
                    crate::budget::sanitize_mcp_value(&mut data);
                    let frame = json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/message",
                        "params": {
                            "level": level.as_str(),
                            "logger": "policy",
                            "data": data
                        }
                    });
                    let _ = tx.try_send(frame.to_string());
                }
            }
        }
    }
    outcome.visibility_changed
}
