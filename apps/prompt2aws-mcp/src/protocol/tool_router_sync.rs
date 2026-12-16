//! Sync `tools/call` dispatch via [`MCP_TOOL_REGISTRY`] and typed-argument validation (`M-P1-2`, `S3-5`).

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::protocol::dispatch::QueuedWorkItem;
use crate::protocol::rpc_framing::{json_rpc_error_value, parse_args, ToolExecError};
use crate::protocol::tool_router::{prepare_tool_call, wrap_tool_reply_for_era, EitherErr};
use crate::tools::types::{McpSyncCall, McpToolHandlerFn};

pub(crate) fn invalid_tool_args_error(tool_name: &str, msg: &str) -> ToolExecError {
    let err = ToolExecError::invalid_input("INVALID_TOOL_ARGUMENTS", msg.to_string());
    if tool_name == "p2a_propose_topology_patch" {
        err.with_recovery(
            "Check parameter types or read p2a://schemas/topology-patch for the TopologyPatch schema and 1-op examples.",
            Some("resources/read"),
            Some(json!({
                "tool": tool_name,
                "schema_uri": "p2a://schemas/topology-patch"
            })),
        )
    } else {
        err.with_recovery(
            format!(
                "Inspect parameter types, required fields, and enum values for '{tool_name}' via tools/list."
            ),
            None,
            Some(json!({ "tool": tool_name })),
        )
    }
}

pub(crate) fn parse_tool_args<T: DeserializeOwned>(
    tool_name: &str,
    args: Value,
) -> Result<T, ToolExecError> {
    parse_args(args).map_err(|(_code, msg)| invalid_tool_args_error(tool_name, &msg))
}

pub(crate) fn execute_sync_tool_call(work: &QueuedWorkItem) -> Value {
    let (entry, args) = match prepare_tool_call(work) {
        Ok(pair) => pair,
        Err(EitherErr::Proto((code, msg))) => {
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => {
            return wrap_tool_reply_for_era(&work.req_id, work.protocol_era, Err(err));
        }
    };
    let res = match entry.handler {
        McpToolHandlerFn::Sync(handler) => handler(McpSyncCall {
            ctx: &work.ctx,
            tool_name: entry.name,
            args,
            cancel: work.cancel_signal.as_check(),
        }),
        McpToolHandlerFn::Async(_) => Err(ToolExecError::internal(
            "INTERNAL_DISPATCH",
            "async tool routed to sync worker",
        )),
    };
    wrap_tool_reply_for_era(&work.req_id, work.protocol_era, res)
}
