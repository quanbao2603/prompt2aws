//! Modular CLI subcommand handlers (`AGENTS.md` §3.2 & §10).
//!
//! All handlers delegate business rules to `p2a_application::AppServices` through
//! `crate::composition_builders::{ComputeCliRuntime, ReadOnlyCliRuntime, WritableCliRuntime}` —
//! ZERO `p2a_infrastructure` imports exist under `commands/`.

pub mod ai;
pub mod authoring;
pub mod cloud;
pub mod config;
pub mod docs;
pub mod formatting;
pub mod iac;
pub mod input;
pub mod ops;
pub mod output;
pub mod proposals;
pub mod render;
pub mod review;
pub mod watch;

pub use crate::cli_types::{unix_now_secs, CliFailure, GlobalCliArgs};
