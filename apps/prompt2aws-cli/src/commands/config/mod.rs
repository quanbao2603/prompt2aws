//! `config` subcommands: `auth`, `models`, `cli-config`, and workspace policy inspection.

mod auth;
mod auth_probe;
mod cli_config;
mod models;
mod models_global;
mod models_types;
mod models_update;
mod policy;

pub use auth::{run_auth_cli, AuthCommands};
pub use cli_config::{load_effective_cli_defaults, SampleKeyArg};
pub use models::{run_models, ModelsCommands};
pub(crate) use models_global::{
    find_global_profile, load_global_profiles, merge_workspace_and_global_profiles,
};
pub use models_types::ReasoningEffortArg;
pub use policy::{run_policy, PolicyCommands};

#[cfg(test)]
#[path = "auth_test.rs"]
mod auth_test;
