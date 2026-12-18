//! Workbench `/api/v1` endpoints: built-in AWS samples, YAML/Draw.io import, Terraform/Pricing,
//! pure simulation, read-only cloud discovery, RAM-only BYOK/custom models, MCP proposal review,
//! and bounded SSE events (`AGENTS.md` §3.2 & §16.0).
//!
//! All handlers are thin HTTP adapters delegating strictly to `Arc<AppServices>` (zero
//! `p2a-infrastructure` imports, zero duplicate sample templates, zero direct domain bypasses).

pub mod discovery;
pub mod events;
pub mod iac;
pub mod iac_bundle;
pub mod import;
pub mod mcp_approvals;
pub mod models;
pub mod pricing;
pub mod samples;
pub mod simulation;
pub mod wal_watcher;
