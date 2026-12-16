//! Read-only AWS Live Discovery adapter (`AwsLiveDiscoveryAdapter`) and bounded-parallel
//! [`AwsResourceDiscoverer`] runner (`CORE-P1-4`, `S3-4`).

#[path = "discovery_tasks.rs"]
mod discovery_tasks;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    AtomicCancelFlag, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveryRequest, PortError, MAX_DISCOVERED_RESOURCES,
};
use p2a_schema::catalog::CapabilityMatrix;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::cloud::capabilities::aws_live_capabilities;

pub use super::actions::DISCOVERY_IAM_ACTIONS;
use super::actions::{
    AwsDiscovererRegistry, AwsResourceDiscoverer, DiscovererFetchOutput, DiscovererTaskResult,
};
use super::client::{AwsLiveConfig, TOTAL_SCAN_TIMEOUT};
use super::discovery_extract::ExtractionAccumulator;

use discovery_tasks::{fetch_discoverer_task, DiscovererTaskInput, CANCEL_POLL_INTERVAL};
pub(super) use discovery_tasks::{
    fetch_paginated_pages, handle_action_error, run_elb_target_health, ElbTargetHealthCtx,
};

const DISCOVERY_MAX_CONCURRENCY: usize = 5;

/// Read-only AWS Live Discovery adapter supporting bounded-parallel read-only discoverers
/// across Query-XML, REST-XML, REST-JSON, and AWS JSON-RPC wire protocols.
#[derive(Debug, Clone)]
pub struct AwsLiveDiscoveryAdapter {
    config: AwsLiveConfig,
}

impl AwsLiveDiscoveryAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }
}

impl CloudDiscoveryPort for AwsLiveDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        aws_live_capabilities()
    }

    fn discover<'a>(
        &'a self,
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.config.validate_endpoint_override()?;
            let region = if request.region.trim().is_empty() {
                self.config.region.clone()
            } else {
                request.region.clone()
            };
            let registry = AwsDiscovererRegistry::default_registry();
            if self.config.endpoint_override.is_none() {
                let first_discoverer = registry.all().iter().find(|d| {
                    discoverer_matches_requested(d.as_ref(), &request.requested_services)
                });
                let probe_host = first_discoverer.map_or_else(
                    || format!("ec2.{region}.amazonaws.com"),
                    |d| d.default_host(&region),
                );
                let _ = self.config.resolve_target(&probe_host, "/aws/ec2", None)?;
            }
            let creds = self.config.resolve_creds_async().await?;
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let started = Instant::now();
            let sem = Arc::new(Semaphore::new(DISCOVERY_MAX_CONCURRENCY));
            let task_cancel = Arc::new(AtomicCancelFlag::new());
            let mut join_set = JoinSet::new();
            let mut post_pass_discoverers: Vec<Arc<dyn AwsResourceDiscoverer>> = Vec::new();

            for (idx, discoverer) in registry.all().iter().enumerate() {
                if !discoverer_matches_requested(discoverer.as_ref(), &request.requested_services) {
                    continue;
                }
                if discoverer.is_post_pass() {
                    post_pass_discoverers.push(Arc::clone(discoverer));
                    continue;
                }
                join_set.spawn(fetch_discoverer_task(DiscovererTaskInput {
                    idx,
                    discoverer: Arc::clone(discoverer),
                    config: self.config.clone(),
                    creds: creds.clone(),
                    region: region.clone(),
                    cap,
                    started,
                    sem: Arc::clone(&sem),
                    cancel: Arc::clone(&task_cancel),
                }));
            }

            let mut ordered: BTreeMap<usize, DiscovererTaskResult> = BTreeMap::new();
            let mut timed_out = false;
            while !join_set.is_empty() {
                tokio::select! {
                    res = join_set.join_next() => {
                        if let Some(Ok(item)) = res {
                            if let Err(ref fatal) = item.output {
                                task_cancel.cancel();
                                join_set.abort_all();
                                return Err(fatal.clone());
                            }
                            ordered.insert(item.idx, item);
                        }
                    }
                    () = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {
                        if cancel.is_cancelled() {
                            task_cancel.cancel();
                            join_set.abort_all();
                            return Err(PortError::cancelled());
                        }
                        if started.elapsed() > TOTAL_SCAN_TIMEOUT {
                            timed_out = true;
                            task_cancel.cancel();
                            join_set.abort_all();
                            break;
                        }
                    }
                }
            }

            let mut acc = ExtractionAccumulator::new(&region, cap);
            let mut partial_failures: Vec<String> = Vec::new();
            if timed_out {
                partial_failures.push(format!(
                    "scan timeout ({}s) reached",
                    TOTAL_SCAN_TIMEOUT.as_secs()
                ));
            }

            for (_idx, item) in ordered {
                partial_failures.extend(item.partial_failures);
                match item.output {
                    Ok(DiscovererFetchOutput::Pages(pages)) => {
                        for val in pages {
                            item.discoverer.extract(&mut acc, &val);
                            if acc.truncated {
                                break;
                            }
                        }
                    }
                    Ok(DiscovererFetchOutput::Resources(resources)) => {
                        for r in resources {
                            acc.push_resource(r);
                            if acc.truncated {
                                break;
                            }
                        }
                    }
                    Err(fatal) => return Err(fatal),
                }
                if acc.truncated {
                    break;
                }
            }

            for discoverer in &post_pass_discoverers {
                if acc.truncated || cancel.is_cancelled() || started.elapsed() > TOTAL_SCAN_TIMEOUT
                {
                    break;
                }
                discoverer
                    .run_post_pass(
                        ElbTargetHealthCtx {
                            config: &self.config,
                            creds: &creds,
                            started,
                            sem: &sem,
                        },
                        &mut acc,
                        &mut partial_failures,
                        cancel,
                    )
                    .await?;
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let ExtractionAccumulator {
                resources,
                relations,
                truncated,
                ..
            } = acc;

            Ok(DiscoveredGraph {
                scan_id: format!("scan_aws_live_{region}_{now}"),
                target_kind: CloudTargetKind::AwsLive,
                region,
                account_alias: request
                    .account_alias
                    .or_else(|| self.config.profile.clone())
                    .or_else(|| Some("aws-live".to_string())),
                scanned_at_epoch_secs: now,
                resources,
                relations,
                partial_failures,
                truncated_at_limit: truncated,
            })
        })
    }
}

pub(super) fn discoverer_matches_requested(
    discoverer: &dyn AwsResourceDiscoverer,
    requested: &[String],
) -> bool {
    if requested.is_empty() {
        return true;
    }
    requested.iter().any(|raw| {
        let s = raw.trim();
        !s.is_empty() && discoverer.matches_requested(s)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn aws_live_capabilities_and_extractors_have_100_percent_parity() {
        let caps = aws_live_capabilities();
        let discoverable_caps: BTreeSet<String> = caps
            .iter()
            .filter(|(_, m)| m.can_discover)
            .map(|(k, _)| k.clone())
            .collect();

        let registry = AwsDiscovererRegistry::default_registry();
        let mut unique_ids = BTreeSet::new();
        let mut acc = ExtractionAccumulator::new("us-east-1", 1_000);
        for discoverer in registry.all() {
            assert!(
                unique_ids.insert(discoverer.id()),
                "duplicate discoverer id '{}'",
                discoverer.id()
            );
            discoverer.extract(&mut acc, &discoverer.sample_payload());
        }
        let extracted_kinds: BTreeSet<String> = acc
            .resources
            .iter()
            .map(|r| r.resource_kind.clone())
            .collect();

        assert_eq!(
            discoverable_caps, extracted_kinds,
            "aws_live_capabilities() can_discover=true keys must match registered discoverer resource_kinds 1-to-1"
        );
        let registered_cap_keys: BTreeSet<String> = registry
            .capability_keys()
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(
            discoverable_caps, registered_cap_keys,
            "aws_live_capabilities() can_discover=true keys must match registered discoverer capability_keys 1-to-1"
        );

        for key in &discoverable_caps {
            let filter = vec![key.clone()];
            assert!(
                registry
                    .all()
                    .iter()
                    .any(|d| discoverer_matches_requested(d.as_ref(), &filter)),
                "capability key '{key}' does not activate any AwsResourceDiscoverer"
            );
        }

        for phantom in ["aurora", "neptune", "fargate"] {
            assert!(
                !caps.get(phantom).is_some_and(|m| m.can_discover),
                "phantom '{phantom}' must not report can_discover=true"
            );
        }
        for non_priced in ["vpc", "subnet", "igw"] {
            let mat = caps.get(non_priced).unwrap_or_else(|| unreachable!());
            assert!(!mat.can_price, "'{non_priced}' must report can_price=false");
            assert!(mat.can_discover);
        }
        assert!(caps
            .get("nat_gateway")
            .is_some_and(|m| m.can_discover && m.can_price));
        assert!(caps.get("waf").is_some_and(|m| m.can_discover));
        assert!(!caps.contains_key("wafv2"));
    }
}
