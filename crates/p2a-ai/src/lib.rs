//! Pure AI semantic engine for `prompt2aws` (`p2a-ai`).
//!
//! Architectural invariants (`AGENTS.md` §4 & §7):
//! - Zero HTTP client, async runtime (`tokio`), filesystem, or OS dependencies (`wasm32` clean).
//! - AI is a semantic assistant, never an authority: every provider output MUST pass
//!   `p2a_schema::parse_ai_wire_response` (rejecting coordinates/waypoints/XML) and
//!   `p2a_validator::ArchitectureValidator` before preview.
//! - Self-healing is strictly bounded (`1..=5`, default `3`) and never auto-commits.

pub mod context;
pub mod diff;
pub mod error;
pub mod healer;
pub mod parser;
pub mod progress;
pub mod prompt;

pub use context::{select_catalog_hints, DEFAULT_MAX_CATALOG_HINTS};
pub use diff::{summarize_topology_patch, TopologyDiffSummary};
pub use error::{ai_error_codes, AiError};
pub use healer::{
    run_semantic_healing, run_semantic_healing_with_progress, AiEgressPolicy, HealRoundOutcome,
    HealRoundTrace, SemanticHealConfig, SemanticHealOutcome, SemanticHealStatus,
    MAX_ALLOWED_HEAL_ROUNDS,
};
pub use parser::{extract_and_parse_wire_patch, MAX_AI_RESPONSE_BYTES};
pub use progress::{
    AiProgressEvent, AiProgressSink, AiProgressStage, FnProgressSink, NoopProgressSink,
};
pub use prompt::{
    build_completion_request, PromptBuildInput, FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE,
    FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE, LARGE_TOPOLOGY_NODE_THRESHOLD, SYSTEM_PROMPT_VERSION,
};
