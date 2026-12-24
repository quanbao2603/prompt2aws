//! MCP tool output schema structs grouped by domain (`MCP-0`, `S3-5`).

mod extra;
mod nested;
mod outputs;
mod proposals;

pub(crate) use extra::*;
pub(crate) use outputs::*;
pub(crate) use proposals::*;
