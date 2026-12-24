//! Pure suite aggregation and Markdown report rendering (`crates/p2a-ai/src/benchmark/report`).
//!
//! Zero OS, filesystem, network, or async runtime dependencies (pure core).

mod json_summary;
mod markdown;

pub use json_summary::aggregate_suite_report;
pub use markdown::render_markdown_report;
