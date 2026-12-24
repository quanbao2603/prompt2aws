//! Shared multi-page synthesis context and budget-check helpers for parallel planners.

use std::sync::Mutex;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderPort, CancellationCheck, ClockPort};
use p2a_schema::ArchitecturePage;

use crate::budget::MonotonicBudgetTracker;
use crate::error::AiError;
use crate::healer::{HygieneMode, NormalizationReport, SemanticHealConfig};
use crate::long_spec::blueprint::ArchitectureBlueprint;
use crate::progress::AiProgressSink;
use crate::spec::SpecAnalysis;

pub(super) type PageSynthesisOutcome = (ArchitecturePage, Vec<String>, NormalizationReport);

pub(super) struct SharedPageContext<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub registry: &'a CatalogRegistry,
    pub document_id: &'a str,
    pub document_title: &'a str,
    pub prompt: &'a str,
    pub analysis: &'a SpecAnalysis,
    pub blueprint: &'a ArchitectureBlueprint,
    pub config: &'a SemanticHealConfig,
    pub tracker: Mutex<&'a mut MonotonicBudgetTracker>,
    pub clock: &'a dyn ClockPort,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
    pub hygiene_mode: HygieneMode,
    pub effective_max_context_bytes: usize,
    pub stage_budget_tokens: u32,
}

pub(super) fn check_pre_round_locked(
    ctx: &SharedPageContext<'_>,
    stage: &str,
    elapsed_ms: u64,
) -> Result<(), AiError> {
    let mut guard = ctx.tracker.lock().unwrap_or_else(|e| e.into_inner());
    guard.check_pre_round(stage, elapsed_ms)
}

pub(super) fn record_tokens_and_elapsed_locked(
    ctx: &SharedPageContext<'_>,
    tokens: u32,
    stage: &str,
    elapsed_ms: u64,
) -> Result<(), AiError> {
    let mut guard = ctx.tracker.lock().unwrap_or_else(|e| e.into_inner());
    guard.record_tokens(tokens);
    guard.record_elapsed_and_check(stage, elapsed_ms)
}

pub(super) fn record_elapsed_locked(
    ctx: &SharedPageContext<'_>,
    stage: &str,
    elapsed_ms: u64,
) -> Result<(), AiError> {
    let mut guard = ctx.tracker.lock().unwrap_or_else(|e| e.into_inner());
    guard.record_elapsed_and_check(stage, elapsed_ms)
}
