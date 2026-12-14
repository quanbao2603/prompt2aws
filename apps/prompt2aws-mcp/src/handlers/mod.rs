//! Modular MCP tool handler implementations grouped by bounded context (`AGENTS.md` §10).
//!
//! All handlers operate on `McpSession` and delegate strictly through `Arc<AppServices>` —
//! ZERO `p2a-infrastructure` or concrete outbound adapter imports live here.

pub mod ai_generate;
pub mod ai_proposals;
pub mod ai_workbench;
pub mod analysis;
pub(crate) mod analysis_proposal;
pub mod discovery;
pub mod documents;
pub(crate) mod export_bundle;
pub mod iac_sim;
pub mod import_preview;
pub mod pages;
pub mod proposals;
pub mod topology_paging;
pub mod versions;
pub mod visual_preview;
pub(crate) mod visual_preview_target;
pub mod workspace_drift;
