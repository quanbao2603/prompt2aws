//! Stage-2 page-scoped bounded synthesizer & multi-page deterministic merger (`B7-1`).

mod budget;
mod context;
mod page_worker;
mod parallel;
mod sections;

use std::sync::Mutex;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderPort, CancellationCheck, ClockPort};
use p2a_schema::{ArchitectureDocument, CatalogSnapshotRef, DocumentMeta};

use crate::budget::MonotonicBudgetTracker;
use crate::error::AiError;
use crate::healer::{NormalizationReport, SemanticHealConfig};
use crate::long_spec::blueprint::ArchitectureBlueprint;
use crate::progress::AiProgressSink;
use crate::spec::SpecAnalysis;

use budget::resolve_planner_hygiene_mode;
use context::SharedPageContext;
use parallel::{synthesize_pages_bounded_parallel, MAX_PARALLEL_PAGES};

pub struct PlannerInput<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub registry: &'a CatalogRegistry,
    pub document_id: &'a str,
    pub document_title: &'a str,
    pub prompt: &'a str,
    pub analysis: &'a SpecAnalysis,
    pub blueprint: &'a ArchitectureBlueprint,
    pub config: &'a SemanticHealConfig,
    pub tracker: &'a mut MonotonicBudgetTracker,
    pub clock: &'a dyn ClockPort,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
}

impl std::fmt::Debug for PlannerInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlannerInput")
            .field("provider", &self.provider.provider_id())
            .field("document_id", &self.document_id)
            .finish()
    }
}

pub async fn synthesize_blueprint_pages(
    input: PlannerInput<'_>,
) -> Result<(ArchitectureDocument, Vec<String>), AiError> {
    let (doc, warnings, _) = synthesize_blueprint_pages_with_report(input).await?;
    Ok((doc, warnings))
}

pub async fn synthesize_blueprint_pages_with_report(
    input: PlannerInput<'_>,
) -> Result<(ArchitectureDocument, Vec<String>, NormalizationReport), AiError> {
    let total_pages = input.blueprint.pages.len();
    let mode = resolve_planner_hygiene_mode(input.blueprint, input.config);
    let effective_max_context_bytes = input.tracker.budget.effective_max_context_bytes;
    let stage_budget_tokens = input.tracker.budget.stage_budget_tokens;

    let ctx = SharedPageContext {
        provider: input.provider,
        registry: input.registry,
        document_id: input.document_id,
        document_title: input.document_title,
        prompt: input.prompt,
        analysis: input.analysis,
        blueprint: input.blueprint,
        config: input.config,
        tracker: Mutex::new(input.tracker),
        clock: input.clock,
        cancel: input.cancel,
        progress: input.progress,
        hygiene_mode: mode,
        effective_max_context_bytes,
        stage_budget_tokens,
    };

    let ordered_outcomes = synthesize_pages_bounded_parallel(&ctx, MAX_PARALLEL_PAGES).await?;

    let mut pages = Vec::with_capacity(total_pages);
    let mut warnings = Vec::new();
    let mut aggregate_report = NormalizationReport::new(mode);
    for (page, page_warnings, page_report) in ordered_outcomes {
        warnings.extend(page_warnings);
        aggregate_report.merge_from(page_report);
        pages.push(page);
    }

    let catalog_ref = Some(CatalogSnapshotRef {
        catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
        schema_version: input.registry.catalog().schema_version,
        content_hash: input.registry.catalog().content_hash.clone(),
    });
    let doc = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: input.document_id.to_string(),
            title: input.document_title.to_string(),
            description: Some(input.blueprint.project_summary.clone()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref,
            tags: Vec::new(),
        },
        pages,
        profiles: Default::default(),
        extensions: Default::default(),
    };
    Ok((doc, warnings, aggregate_report))
}
