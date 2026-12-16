//! Trusted workspace waiver resolution & fail-closed guardrail helpers (`M1-3`, `S2-7`, `S4-2`).
//!
//! MCP tool arguments NEVER supply raw `PolicyWaiver` objects (preventing `approved_by` forgery).
//! All workspace file reads and waiver parsing delegate to `p2a_application::WaiverService`.

use std::sync::Arc;

use p2a_application::{GovernanceFailOn, PolicyWaiver};
use serde_json::Value;

use crate::protocol::rpc_framing::ToolExecError;

/// Optional override hook injected in tests for workspace waiver loading.
pub type TrustedWaiverLoaderFn =
    Arc<dyn Fn(u64, Option<&[String]>) -> Result<Vec<PolicyWaiver>, ToolExecError> + Send + Sync>;

pub(crate) fn evaluate_policy_guardrails<T: serde::Serialize>(
    findings: &[T],
    expired_waivers_count: usize,
    fail_on: GovernanceFailOn,
    fail_on_expired_waivers: bool,
) -> bool {
    if fail_on_expired_waivers && expired_waivers_count > 0 {
        return false;
    }
    if fail_on == GovernanceFailOn::None {
        return true;
    }
    let Ok(val) = serde_json::to_value(findings) else {
        return false;
    };
    let Some(arr) = val.as_array() else {
        return false;
    };
    !arr.iter().any(|f| {
        if f.get("status").and_then(Value::as_str) != Some("open") {
            return false;
        }
        let sev = f.get("severity").and_then(Value::as_str).unwrap_or("");
        match fail_on {
            GovernanceFailOn::None => false,
            GovernanceFailOn::Critical => sev == "critical",
            GovernanceFailOn::High => matches!(sev, "critical" | "high"),
            GovernanceFailOn::Medium => matches!(sev, "critical" | "high" | "medium"),
            GovernanceFailOn::Low => matches!(sev, "critical" | "high" | "medium" | "low"),
        }
    })
}
