//! DQA-1b / Wave U3 / Wave U7 tests for `p2a-ai-prompt/8`, `summarizer.rs` non-mutating 512-char projection,
//! `edge.description` parser/budget/redaction enforcement, stubbed provider flows, retry warning
//! feedback, and prompt context byte budgets across Standard/Long/UltraLong tiers.

mod support;

mod iam_hygiene;
mod prompt_and_description;
mod quality_self_heal;
mod retry_feedback;
