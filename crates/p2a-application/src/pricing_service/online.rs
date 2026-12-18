//! Online cloud pricing quotes with unit-correct formulas, bounded concurrency (`<= 4`),
//! optional SQLite v9 quote caching, and transparent fallback onto the offline baseline (Wave P2).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{
    CancellationCheck, ClockPort, CloudPricingPort, PortError, PriceQuote, PriceQuoteRequest,
    PriceUnit, PricingQuoteCachePort,
};
use p2a_schema::model::Node;
use p2a_schema::{canonicalize_document, ArchitectureDocument, ArchitecturePage};

use super::offline::{
    container_parent_map, resolve_node_quantity, rollup_container_ancestors,
    shared_resource_dedup_key,
};
use super::online_join::{
    build_filter_hash, catalog_slug_to_aws_service_code, fetch_quotes_bounded, QuoteTask,
};
use super::workload::{NodeUsageProfile, PriceBasis, WorkloadPreset};
use super::{
    compare_pricing_reports, estimate_offline_for_page_with_snapshot, round2, NodeCostLine,
    OnlinePricingOutcome, PricingEstimateOptions, PricingReport, PRICING_ENGINE_VERSION,
};
use crate::ApplicationError;

pub(super) const MAX_CONCURRENT_QUOTES: usize = 4;
const QUOTE_CACHE_TTL_SECS: u64 = 86_400;

/// Optional persistent quote cache + pure clock context for live pricing (`Wave P2`).
#[derive(Clone, Copy, Default)]
pub struct OnlineQuoteContext<'a> {
    pub cache: Option<&'a dyn PricingQuoteCachePort>,
    pub clock: Option<&'a dyn ClockPort>,
    pub bulk_snapshot: Option<&'a p2a_ports::BulkPricingSnapshotData>,
}

impl std::fmt::Debug for OnlineQuoteContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnlineQuoteContext")
            .field("has_cache", &self.cache.is_some())
            .field("has_clock", &self.clock.is_some())
            .field("has_bulk_snapshot", &self.bulk_snapshot.is_some())
            .finish()
    }
}

struct PlannedNode<'a> {
    node: &'a Node,
    page_idx: usize,
    service_key: String,
    qty: f64,
    instance_hint: Option<String>,
    usage: NodeUsageProfile,
    quote_key: String,
}

struct OnlineAccum {
    line_items: Vec<NodeCostLine>,
    totals_by_container: BTreeMap<String, f64>,
    unpriced_node_ids: Vec<String>,
    unknown_sku_node_ids: BTreeSet<String>,
    live_quoted_nodes: Vec<String>,
    fallback_nodes: Vec<String>,
    total_min: f64,
    total_est: f64,
    total_max: f64,
    effective_date: String,
    online_source: String,
}

impl OnlineAccum {
    fn new(
        effective_date: String,
        online_source: String,
        unknown_sku_node_ids: BTreeSet<String>,
    ) -> Self {
        Self {
            line_items: Vec::new(),
            totals_by_container: BTreeMap::new(),
            unpriced_node_ids: Vec::new(),
            unknown_sku_node_ids,
            live_quoted_nodes: Vec::new(),
            fallback_nodes: Vec::new(),
            total_min: 0.0,
            total_est: 0.0,
            total_max: 0.0,
            effective_date,
            online_source,
        }
    }

    fn push_line(
        &mut self,
        line: NodeCostLine,
        direct_parent: Option<&str>,
        parent_map: &BTreeMap<&str, Option<&str>>,
    ) {
        self.total_min += line.monthly_usd_min;
        self.total_est += line.monthly_usd_est;
        self.total_max += line.monthly_usd_max;
        rollup_container_ancestors(
            direct_parent,
            parent_map,
            line.monthly_usd_est,
            &mut self.totals_by_container,
        );
        self.line_items.push(line);
    }

    fn apply_node_quote(
        &mut self,
        planned: &PlannedNode<'_>,
        page_parents: &BTreeMap<&str, Option<&str>>,
        service_key: String,
        quote: Option<PriceQuote>,
        baseline_by_node: &BTreeMap<&str, &NodeCostLine>,
        preset: WorkloadPreset,
    ) {
        if let Some(q) = quote {
            let computed = compute_live_quote_monthly(&q, &planned.usage, planned.qty, preset);
            let est_v = round2(computed);
            let min_v = round2(est_v * 0.85);
            let max_v = round2(est_v * 1.25);
            if !q.effective_date.trim().is_empty() {
                self.effective_date = q.effective_date.clone();
            }
            if !q.source.trim().is_empty() {
                self.online_source = q.source.clone();
            }
            self.unknown_sku_node_ids.remove(&planned.node.id);
            self.live_quoted_nodes.push(planned.node.id.clone());
            let unit_label = q.unit.as_str();
            let formula = format!(
                "Live API {} (${:.4}/{unit_label}) x qty {:.2}",
                q.service_code, q.unit_price_usd, planned.qty
            );
            let line = NodeCostLine {
                node_id: planned.node.id.clone(),
                label: planned.node.label.clone(),
                service_key,
                sku: q.sku_code.clone().or_else(|| planned.instance_hint.clone()),
                quantity: Some(planned.qty),
                unit_monthly_usd: Some(round2(if planned.qty.abs() > 1e-9 {
                    est_v / planned.qty
                } else {
                    est_v
                })),
                monthly_usd_min: min_v,
                monthly_usd_est: est_v,
                monthly_usd_max: max_v,
                assumption: formula.clone(),
                price_basis: PriceBasis::AwsLiveApi,
                billing_unit: unit_label.to_string(),
                formula_breakdown: formula,
            };
            self.push_line(line, planned.node.parent.as_deref(), page_parents);
        } else if let Some(base_line) = baseline_by_node.get(planned.node.id.as_str()) {
            self.fallback_nodes.push(planned.node.id.clone());
            let cloned = (*base_line).clone();
            self.push_line(cloned, planned.node.parent.as_deref(), page_parents);
        } else if !self.unknown_sku_node_ids.contains(&planned.node.id) {
            self.unpriced_node_ids.push(planned.node.id.clone());
        }
    }
}

fn compute_live_quote_monthly(
    quote: &PriceQuote,
    usage: &NodeUsageProfile,
    qty: f64,
    preset: WorkloadPreset,
) -> f64 {
    let is_db_like = quote.service_code == "AmazonRDS" || quote.service_code == "AmazonElastiCache";
    let multi_az_factor = if is_db_like && usage.multi_az {
        2.0
    } else {
        1.0
    };
    let preset_factor = preset.default_scale_factor();
    let unit_price = if quote.unit_price_usd.is_finite() && quote.unit_price_usd >= 0.0 {
        quote.unit_price_usd
    } else {
        quote.hourly_usd.max(0.0)
    };
    match quote.unit {
        PriceUnit::PerHour => unit_price * 730.0 * qty * multi_az_factor * preset_factor,
        PriceUnit::PerGbMonth => {
            let gb = usage.storage_gb.unwrap_or(50.0).max(0.0);
            unit_price * gb * qty * multi_az_factor * preset_factor
        }
        PriceUnit::PerMillionRequests => {
            let reqs = usage.requests_per_month.unwrap_or(1_000_000.0).max(0.0);
            unit_price * (reqs / 1_000_000.0) * qty * preset_factor
        }
        PriceUnit::Per1kTokens => {
            let tokens_k = usage.monthly_input_tokens_1k.unwrap_or(0.0).max(0.0)
                + usage.monthly_output_tokens_1k.unwrap_or(0.0).max(0.0);
            if tokens_k == 0.0 {
                quote.monthly_usd_est * qty * preset_factor
            } else {
                unit_price * tokens_k * qty * preset_factor
            }
        }
        PriceUnit::PerGb => {
            let gb = usage.data_transfer_gb.unwrap_or(100.0).max(0.0);
            unit_price * gb * qty * preset_factor
        }
        PriceUnit::PerLcuHour => {
            let lcu = usage.lcu_count.unwrap_or(1.0).max(0.0);
            unit_price * 730.0 * lcu * qty * preset_factor
        }
        PriceUnit::Free => 0.0,
    }
}

/// Backward-compatible online pricing entrypoint using default options and empty context.
pub async fn estimate_online_cost(
    doc: &ArchitectureDocument,
    region_override: Option<&str>,
    pricing_port: &dyn CloudPricingPort,
    cancel: &dyn CancellationCheck,
) -> Result<OnlinePricingOutcome, ApplicationError> {
    let options = PricingEstimateOptions {
        region: region_override.map(str::to_string),
        ..Default::default()
    };
    estimate_online_cost_with_options(doc, &options, pricing_port, cancel).await
}

/// Options-aware online pricing entrypoint supporting `page_id`, `what_if_overrides`,
/// `workload_preset`, and `force_refresh` (Wave P2).
pub async fn estimate_online_cost_with_options(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
    pricing_port: &dyn CloudPricingPort,
    cancel: &dyn CancellationCheck,
) -> Result<OnlinePricingOutcome, ApplicationError> {
    estimate_online_cost_with_context(
        doc,
        options,
        pricing_port,
        &OnlineQuoteContext::default(),
        cancel,
    )
    .await
}

/// Full-context online pricing entrypoint with optional SQLite v9 quote cache and pure clock.
pub async fn estimate_online_cost_with_context(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
    pricing_port: &dyn CloudPricingPort,
    ctx: &OnlineQuoteContext<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<OnlinePricingOutcome, ApplicationError> {
    if cancel.is_cancelled() {
        return Err(ApplicationError::Port(PortError::cancelled()));
    }
    if !pricing_port.can_price() {
        return Err(ApplicationError::Port(PortError::not_supported(format!(
            "UnsupportedCapability: provider '{}' does not support online pricing",
            pricing_port.provider_kind().as_str()
        ))));
    }

    let offline_baseline =
        estimate_offline_for_page_with_snapshot(doc, options, ctx.bulk_snapshot)?;
    let canonical = canonicalize_document(doc);
    let region = offline_baseline.region.clone();
    let preset = options.workload_preset;

    let requested_page = options
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_pages: Vec<&ArchitecturePage> = match requested_page {
        Some(pid) => vec![canonical
            .pages
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: pid.to_string(),
            })?],
        None => canonical.pages.iter().collect(),
    };

    let page_parent_maps: Vec<BTreeMap<&str, Option<&str>>> = target_pages
        .iter()
        .map(|page| container_parent_map(page))
        .collect();
    let mut planned_nodes: Vec<PlannedNode<'_>> = Vec::new();
    let mut seen_shared_resources: BTreeSet<String> = BTreeSet::new();
    let mut unique_tasks: BTreeMap<String, QuoteTask> = BTreeMap::new();
    let mut task_order: Vec<String> = Vec::new();

    for (page_idx, page) in target_pages.iter().enumerate() {
        for node in &page.topology.nodes {
            if !seen_shared_resources.insert(shared_resource_dedup_key(node)) {
                continue;
            }
            let what_if = options.what_if_overrides.get(&node.id);
            let raw_qty = what_if
                .and_then(|o| o.quantity)
                .or_else(|| node.pricing.as_ref().and_then(|p| p.quantity));
            let qty = resolve_node_quantity(raw_qty, &node.id)?;
            let instance_hint = what_if
                .and_then(|o| o.sku.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    node.pricing
                        .as_ref()
                        .and_then(|p| p.sku.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            let service_key = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str())
                .to_string();
            let usage = NodeUsageProfile::from_node(node);
            let aws_service_code = catalog_slug_to_aws_service_code(&service_key);
            let cache_key = aws_service_code.map(|code| {
                build_filter_hash(
                    code,
                    &region,
                    instance_hint.as_deref(),
                    usage.multi_az,
                    usage.database_engine.as_deref(),
                    usage.storage_class.as_deref(),
                )
            });
            if let Some(ref ck) = cache_key {
                if let Some(code) = aws_service_code {
                    if !unique_tasks.contains_key(ck) {
                        task_order.push(ck.clone());
                        unique_tasks.insert(
                            ck.clone(),
                            QuoteTask {
                                cache_key: ck.clone(),
                                request: PriceQuoteRequest {
                                    region: region.clone(),
                                    service_code: code.to_string(),
                                    instance_type_hint: instance_hint.clone(),
                                    multi_az: Some(usage.multi_az),
                                    database_engine: usage.database_engine.clone(),
                                    storage_class: usage.storage_class.clone(),
                                    usage_hint: Some(service_key.clone()),
                                },
                            },
                        );
                    }
                }
            }
            planned_nodes.push(PlannedNode {
                node,
                page_idx,
                service_key,
                qty,
                instance_hint,
                usage,
                quote_key: cache_key.unwrap_or_default(),
            });
        }
    }

    let mut quote_cache: BTreeMap<String, Option<PriceQuote>> = BTreeMap::new();
    let now_epoch = ctx.clock.map(ClockPort::now_unix_secs);
    let mut to_fetch: Vec<QuoteTask> = Vec::new();
    for key in task_order {
        let Some(task) = unique_tasks.remove(&key) else {
            continue;
        };
        let mut cached = None;
        if !options.force_refresh {
            if let (Some(store), Some(now)) = (ctx.cache, now_epoch) {
                cached = store
                    .get_cached_quote(
                        &task.request.service_code,
                        &task.request.region,
                        &task.cache_key,
                        now,
                    )
                    .map_err(ApplicationError::Port)?;
            }
        }
        if cached.is_some() {
            quote_cache.insert(task.cache_key.clone(), cached);
        } else {
            to_fetch.push(task);
        }
    }

    let fetched = fetch_quotes_bounded(to_fetch, pricing_port, cancel).await?;
    for (cache_key, request, result) in fetched {
        if let Some(ref q) = result {
            if let (Some(store), Some(now)) = (ctx.cache, now_epoch) {
                store
                    .put_cached_quote(
                        &request.service_code,
                        &request.region,
                        &cache_key,
                        q,
                        now,
                        QUOTE_CACHE_TTL_SECS,
                    )
                    .map_err(ApplicationError::Port)?;
            }
        }
        quote_cache.insert(cache_key, result);
    }

    let unknown_skus: BTreeSet<String> = offline_baseline
        .unknown_sku_node_ids
        .iter()
        .cloned()
        .collect();
    let mut acc = OnlineAccum::new(
        offline_baseline.effective_date.clone(),
        format!("online_pricing:{}", pricing_port.provider_kind().as_str()),
        unknown_skus,
    );
    let baseline_by_node: BTreeMap<&str, &NodeCostLine> = offline_baseline
        .line_items
        .iter()
        .map(|l| (l.node_id.as_str(), l))
        .collect();

    for planned in &planned_nodes {
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }
        let quote = if planned.quote_key.is_empty() {
            None
        } else {
            quote_cache.get(&planned.quote_key).cloned().flatten()
        };
        let parent_map = &page_parent_maps[planned.page_idx];
        acc.apply_node_quote(
            planned,
            parent_map,
            planned.service_key.clone(),
            quote,
            &baseline_by_node,
            preset,
        );
    }

    let confidence = if acc.live_quoted_nodes.is_empty() {
        "Estimated (offline baseline fallback)".to_string()
    } else if acc.fallback_nodes.is_empty() && acc.unpriced_node_ids.is_empty() {
        "Live cloud quote".to_string()
    } else {
        "Hybrid (live cloud quotes + offline fallback)".to_string()
    };

    let report = PricingReport {
        engine_version: PRICING_ENGINE_VERSION.to_string(),
        price_source: acc.online_source,
        effective_date: acc.effective_date,
        ttl_days: 1,
        price_table_hash: offline_baseline.price_table_hash.clone(),
        confidence,
        currency: offline_baseline.currency.clone(),
        region,
        document_id: offline_baseline.document_id.clone(),
        document_revision: offline_baseline.document_revision,
        topology_fingerprint: offline_baseline.topology_fingerprint.clone(),
        line_items: acc.line_items,
        totals_by_container: acc.totals_by_container,
        total_monthly_usd_min: round2(acc.total_min),
        total_monthly_usd_est: round2(acc.total_est),
        total_monthly_usd_max: round2(acc.total_max),
        unpriced_node_ids: acc.unpriced_node_ids,
        unknown_sku_node_ids: acc.unknown_sku_node_ids.into_iter().collect(),
    };

    let discrepancy = compare_pricing_reports(&offline_baseline, &report);

    Ok(OnlinePricingOutcome {
        report,
        offline_baseline,
        discrepancy,
        live_quoted_nodes: acc.live_quoted_nodes,
        fallback_nodes: acc.fallback_nodes,
    })
}
