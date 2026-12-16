//! Online cloud pricing quotes with transparent fallback onto the offline baseline.

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{CancellationCheck, CloudPricingPort, PortError, PriceQuote, PriceQuoteRequest};
use p2a_schema::model::Node;
use p2a_schema::{canonicalize_document, ArchitectureDocument};

use super::offline::{
    container_parent_map, resolve_node_quantity, rollup_container_ancestors,
    shared_resource_dedup_key,
};
use super::{
    compare_pricing_reports, estimate_architecture_cost_offline, round2, NodeCostLine,
    OnlinePricingOutcome, PricingEstimateOptions, PricingReport, PRICING_ENGINE_VERSION,
};
use crate::ApplicationError;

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

    fn apply_node_quote(
        &mut self,
        node: &Node,
        service_key: String,
        qty: f64,
        quote: Option<PriceQuote>,
        baseline_by_node: &BTreeMap<&str, &NodeCostLine>,
        parent_by_container: &BTreeMap<&str, Option<&str>>,
    ) {
        if let Some(q) = quote {
            let est_v = round2(q.monthly_usd_est * qty);
            let min_v = round2(est_v * 0.85);
            let max_v = round2(est_v * 1.25);
            self.total_min += min_v;
            self.total_est += est_v;
            self.total_max += max_v;
            if !q.effective_date.trim().is_empty() {
                self.effective_date = q.effective_date.clone();
            }
            if !q.source.trim().is_empty() {
                self.online_source = q.source.clone();
            }
            self.unknown_sku_node_ids.remove(&node.id);
            rollup_container_ancestors(
                node.parent.as_deref(),
                parent_by_container,
                est_v,
                &mut self.totals_by_container,
            );
            self.live_quoted_nodes.push(node.id.clone());
            self.line_items.push(NodeCostLine {
                node_id: node.id.clone(),
                label: node.label.clone(),
                service_key,
                monthly_usd_min: min_v,
                monthly_usd_est: est_v,
                monthly_usd_max: max_v,
                assumption: format!(
                    "Live quote ({}, ${:.4}/hr x qty {:.2})",
                    q.source, q.hourly_usd, qty
                ),
            });
        } else if let Some(base_line) = baseline_by_node.get(node.id.as_str()) {
            self.total_min += base_line.monthly_usd_min;
            self.total_est += base_line.monthly_usd_est;
            self.total_max += base_line.monthly_usd_max;
            rollup_container_ancestors(
                node.parent.as_deref(),
                parent_by_container,
                base_line.monthly_usd_est,
                &mut self.totals_by_container,
            );
            self.fallback_nodes.push(node.id.clone());
            self.line_items.push((*base_line).clone());
        } else if !self.unknown_sku_node_ids.contains(&node.id) {
            self.unpriced_node_ids.push(node.id.clone());
        }
    }
}

/// Options-aware online pricing entrypoint rejecting unsupported `--page` or `--what-if` overrides.
pub async fn estimate_online_cost_with_options(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
    pricing_port: &dyn CloudPricingPort,
    cancel: &dyn CancellationCheck,
) -> Result<OnlinePricingOutcome, ApplicationError> {
    if options
        .page_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || !options.what_if_overrides.is_empty()
    {
        return Err(ApplicationError::Port(PortError::not_supported(
            "UNSUPPORTED_CAPABILITY: online pricing does not support --page or --what-if overrides",
        )));
    }
    estimate_online_cost(doc, options.region.as_deref(), pricing_port, cancel).await
}

/// Queries `CloudPricingPort` per unique AWS service in `doc`, substituting live quotes onto
/// the offline baseline and falling back cleanly when a service quote is unavailable.
pub async fn estimate_online_cost(
    doc: &ArchitectureDocument,
    region_override: Option<&str>,
    pricing_port: &dyn CloudPricingPort,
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

    let offline_baseline = estimate_architecture_cost_offline(doc, region_override)?;
    let canonical = canonicalize_document(doc);
    let region = offline_baseline.region.clone();

    let mut quote_cache: BTreeMap<String, Option<PriceQuote>> = BTreeMap::new();
    let mut seen_shared_resources: BTreeSet<String> = BTreeSet::new();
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

    for page in &canonical.pages {
        let parent_by_container = container_parent_map(page);
        for node in &page.topology.nodes {
            if cancel.is_cancelled() {
                return Err(ApplicationError::Port(PortError::cancelled()));
            }
            if !seen_shared_resources.insert(shared_resource_dedup_key(node)) {
                continue;
            }
            let service_key = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str())
                .to_string();
            let qty =
                resolve_node_quantity(node.pricing.as_ref().and_then(|p| p.quantity), &node.id)?;
            let instance_hint = node.pricing.as_ref().and_then(|p| p.sku.clone());
            let quote = fetch_cached_quote(
                pricing_port,
                &mut quote_cache,
                &region,
                &service_key,
                instance_hint,
                cancel,
            )
            .await?;
            acc.apply_node_quote(
                node,
                service_key,
                qty,
                quote,
                &baseline_by_node,
                &parent_by_container,
            );
        }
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

/// Maps a `p2a-catalog` kebab-case slug (or short alias / canonical PascalCase code) to the
/// official AWS Price List API `ServiceCode` (`CORE-P0-2`, unified SSOT `S3-4`).
pub fn catalog_slug_to_aws_service_code(slug: &str) -> Option<&'static str> {
    super::rates::lookup_aws_service_code(slug)
}

async fn fetch_cached_quote(
    pricing_port: &dyn CloudPricingPort,
    quote_cache: &mut BTreeMap<String, Option<PriceQuote>>,
    region: &str,
    service_key: &str,
    instance_hint: Option<String>,
    cancel: &dyn CancellationCheck,
) -> Result<Option<PriceQuote>, ApplicationError> {
    let Some(aws_service_code) = catalog_slug_to_aws_service_code(service_key) else {
        return Ok(None);
    };
    let cache_key = format!(
        "{}|{}",
        aws_service_code,
        instance_hint.as_deref().unwrap_or("")
    );
    if let Some(cached) = quote_cache.get(&cache_key) {
        return Ok(cached.clone());
    }
    let fetched = pricing_port
        .quote_service(
            PriceQuoteRequest {
                region: region.to_string(),
                service_code: aws_service_code.to_string(),
                instance_type_hint: instance_hint,
            },
            cancel,
        )
        .await
        .map_err(ApplicationError::Port)?;
    quote_cache.insert(cache_key, fetched.clone());
    Ok(fetched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_slug_maps_to_canonical_aws_service_codes() {
        for (slug, expected) in [
            ("amazon-ec2", "AmazonEC2"),
            ("amazon-simple-storage-service", "AmazonS3"),
            ("amazon-rds", "AmazonRDS"),
            ("aws-lambda", "AWSLambda"),
            ("amazon-dynamodb", "AmazonDynamoDB"),
            ("amazon-elastic-container-service", "AmazonECS"),
            ("amazon-elastic-kubernetes-service", "AmazonEKS"),
            ("amazon-elasticache", "AmazonElastiCache"),
            ("amazon-api-gateway", "AmazonApiGateway"),
            ("amazon-cloudfront", "AmazonCloudFront"),
            ("amazon-simple-queue-service", "AmazonSQS"),
            ("amazon-simple-notification-service", "AmazonSNS"),
            ("amazon-eventbridge", "AWSEvents"),
            ("amazon-virtual-private-cloud", "AmazonVPC"),
            ("amazon-bedrock", "AmazonBedrock"),
            ("service:compute:aws-lambda", "AWSLambda"),
        ] {
            assert_eq!(
                catalog_slug_to_aws_service_code(slug),
                Some(expected),
                "slug '{slug}'"
            );
        }
        assert_eq!(
            catalog_slug_to_aws_service_code("custom-unknown-widget"),
            None
        );
    }
}
