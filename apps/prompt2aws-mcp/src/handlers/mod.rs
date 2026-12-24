//! Standalone domain-handler dispatch facade (`AGENTS.md` §10, `S4-2`).

mod ai;
mod analysis;
mod call_ctx;
mod dispatch;
mod documents;
mod proposal_store;
mod resources;
mod workbench;

pub(crate) use call_ctx::{McpAsyncCall, McpSyncCall};
#[cfg(test)]
pub(crate) use dispatch::has_registered_handler;
pub(crate) use dispatch::{dispatch_async_tool, dispatch_sync_tool};
pub(crate) use resources::{read_handler_resource, HandlerResourceOutcome};
