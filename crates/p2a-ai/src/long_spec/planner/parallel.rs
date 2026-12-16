//! Bounded `2..=3` concurrent page synthesis scheduler using pure `std::future::poll_fn`
//! over `BoxFuture`s (zero `tokio`/`futures` dependencies for Gate 1 compliance).

use std::sync::Mutex;
use std::task::Poll;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderPort, BoxFuture, CancellationCheck, ClockPort};
use p2a_schema::ArchitecturePage;

use crate::budget::MonotonicBudgetTracker;
use crate::error::AiError;
use crate::healer::{HygieneMode, NormalizationReport, SemanticHealConfig};
use crate::long_spec::blueprint::ArchitectureBlueprint;
use crate::progress::{AiProgressEvent, AiProgressSink, AiProgressStage};
use crate::spec::SpecAnalysis;

use super::budget::wire_err;
use super::page_worker::synthesize_single_page;

/// Bounded concurrent page synthesis ceiling (`2..=3` pages in flight simultaneously).
pub(super) const MAX_PARALLEL_PAGES: usize = 3;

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

fn record_elapsed_locked(
    ctx: &SharedPageContext<'_>,
    stage: &str,
    elapsed_ms: u64,
) -> Result<(), AiError> {
    let mut guard = ctx.tracker.lock().unwrap_or_else(|e| e.into_inner());
    guard.record_elapsed_and_check(stage, elapsed_ms)
}

/// Runs page synthesis across `blueprint.pages` with bounded concurrency (`<= MAX_PARALLEL_PAGES`)
/// using pure `std::future::poll_fn` on `BoxFuture`s and returns pages in deterministic blueprint order.
pub(super) async fn synthesize_pages_bounded_parallel(
    ctx: &SharedPageContext<'_>,
    max_concurrency: usize,
) -> Result<Vec<PageSynthesisOutcome>, AiError> {
    let total_pages = ctx.blueprint.pages.len();
    if total_pages == 0 {
        return Ok(Vec::new());
    }
    let concurrency = max_concurrency.clamp(1, MAX_PARALLEL_PAGES);
    let provider_id = ctx.provider.provider_id().to_string();
    let max_num = u8::try_from(total_pages).unwrap_or(u8::MAX);

    let mut next_idx: usize = 0;
    let mut in_flight: Vec<(usize, BoxFuture<'_, Result<PageSynthesisOutcome, AiError>>)> =
        Vec::with_capacity(concurrency);
    let mut results: Vec<Option<PageSynthesisOutcome>> = (0..total_pages).map(|_| None).collect();

    std::future::poll_fn(|cx| {
        if ctx.cancel.is_cancelled() {
            in_flight.clear();
            return Poll::Ready(Err(AiError::Cancelled));
        }

        loop {
            while in_flight.len() < concurrency && next_idx < total_pages {
                if ctx.cancel.is_cancelled() {
                    in_flight.clear();
                    return Poll::Ready(Err(AiError::Cancelled));
                }
                let planned = &ctx.blueprint.pages[next_idx];
                let stage_tag = format!("synthesize_page_{}", planned.page_id);
                if let Err(err) =
                    check_pre_round_locked(ctx, &stage_tag, ctx.clock.now_monotonic_ms())
                {
                    in_flight.clear();
                    return Poll::Ready(Err(err));
                }
                let page_num = u8::try_from(next_idx + 1).unwrap_or(u8::MAX);
                let msg = format!(
                    "Synthesizing Page {}/{total_pages}: {} ({})...",
                    next_idx + 1,
                    planned.page_name,
                    planned.page_id
                );
                ctx.progress.on_progress(AiProgressEvent::new(
                    ctx.document_id,
                    provider_id.clone(),
                    AiProgressStage::SynthesizingPage,
                    page_num,
                    max_num,
                    msg,
                ));
                let ordinal = next_idx + 1;
                let fut = Box::pin(synthesize_single_page(ctx, planned, ordinal));
                in_flight.push((next_idx, fut));
                next_idx += 1;
            }

            let mut completed_any = false;
            let mut idx = 0;
            while idx < in_flight.len() {
                match in_flight[idx].1.as_mut().poll(cx) {
                    Poll::Ready(Ok(outcome)) => {
                        let (page_idx, _) = in_flight.remove(idx);
                        let stage_done = format!(
                            "synthesize_page_{}_done",
                            ctx.blueprint.pages[page_idx].page_id
                        );
                        if let Err(err) =
                            record_elapsed_locked(ctx, &stage_done, ctx.clock.now_monotonic_ms())
                        {
                            in_flight.clear();
                            return Poll::Ready(Err(err));
                        }
                        results[page_idx] = Some(outcome);
                        completed_any = true;
                    }
                    Poll::Ready(Err(err)) => {
                        in_flight.clear();
                        return Poll::Ready(Err(err));
                    }
                    Poll::Pending => {
                        idx += 1;
                    }
                }
            }

            if in_flight.is_empty() && next_idx >= total_pages {
                let mut ordered = Vec::with_capacity(total_pages);
                for slot in &mut results {
                    let Some(item) = slot.take() else {
                        return Poll::Ready(Err(wire_err(
                            "parallel page synthesis missing page slot".to_string(),
                        )));
                    };
                    ordered.push(item);
                }
                return Poll::Ready(Ok(ordered));
            }

            if !completed_any || next_idx >= total_pages {
                return Poll::Pending;
            }
        }
    })
    .await
}
