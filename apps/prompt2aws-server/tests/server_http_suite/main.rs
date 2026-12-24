//! Integration tests for prompt2aws-server security middleware, CAS concurrency,
//! layout patching, AI preview/commit, version restore, and export (phase-5 §3 5C).

mod support;

mod ai_and_crypto;
mod catalog_pages;
mod core_flows;
mod discovery_and_models;
mod edges_and_byok;
mod system_update;
