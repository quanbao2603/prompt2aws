//! `ops` subcommands: `setup`, `icons`, `mcp-config`, `doctor`, `completions`, and `multicall`.

mod completions;
mod doctor;
mod doctor_fix;
mod icons;
mod icons_status;
mod mcp_config;
mod mcp_config_clients;
mod mcp_config_verify;
mod multicall;
mod setup;

pub use completions::run_completions;
pub use doctor::{run_doctor, DoctorArgs};
pub use icons::{run_icons, IconsCommands};
pub use mcp_config::{run_mcp_config, McpConfigArgs};
pub use multicall::{run_mcp_multicall, run_serve_multicall, McpMulticallArgs, ServeMulticallArgs};
pub use setup::{run_setup, SetupArgs};

#[cfg(test)]
#[path = "mcp_config_test.rs"]
mod mcp_config_test;
