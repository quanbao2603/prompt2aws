//! Read-only AWS Live Discovery adapter (`AwsLiveDiscoveryAdapter`) and bounded-parallel
//! `DiscoveryAction` pagination runner (`CORE-P1-4`).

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

use super::actions::DiscoveryAction;
pub use super::actions::DISCOVERY_IAM_ACTIONS;
use super::client::{
    build_aws_http_client, unwrap_pooled_client, AwsLiveConfig, TOTAL_SCAN_TIMEOUT,
};
use super::discovery_extract::ExtractionAccumulator;

pub(super) use discovery_tasks::handle_action_error;
use discovery_tasks::{
    fetch_action_task, run_elb_target_health, ActionFetchOutput, ActionTaskResult,
    CANCEL_POLL_INTERVAL,
};

const DISCOVERY_MAX_CONCURRENCY: usize = 5;

/// Read-only AWS Live Discovery adapter supporting bounded-parallel read-only discovery actions
/// across Query-XML, REST-XML, REST-JSON, and AWS JSON-RPC wire protocols.
#[derive(Debug, Clone)]
pub struct AwsLiveDiscoveryAdapter {
    config: AwsLiveConfig,
    client: Result<reqwest::Client, String>,
}

impl AwsLiveDiscoveryAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self {
            config,
            client: build_aws_http_client(),
        }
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
            if self.config.endpoint_override.is_none() {
                let first_action = DiscoveryAction::ALL.iter().find(|a| {
                    request.requested_services.is_empty()
                        || request
                            .requested_services
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(a.service()))
                });
                let probe_host = first_action.map_or_else(
                    || format!("ec2.{region}.amazonaws.com"),
                    |a| a.default_host(&region),
                );
                let _ = self.config.resolve_target(&probe_host, "/aws/ec2", None)?;
            }
            let creds = self.config.resolve_creds_async().await?;
            let client = unwrap_pooled_client(&self.client)?.clone();
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let started = Instant::now();
            let sem = Arc::new(Semaphore::new(DISCOVERY_MAX_CONCURRENCY));
            let task_cancel = Arc::new(AtomicCancelFlag::new());
            let mut join_set = JoinSet::new();
            let mut run_target_health = false;

            for (idx, &action_kind) in DiscoveryAction::ALL.iter().enumerate() {
                let service = action_kind.service();
                if !request.requested_services.is_empty()
                    && !request
                        .requested_services
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(service))
                {
                    continue;
                }
                if action_kind == DiscoveryAction::ElbDescribeTargetHealth {
                    run_target_health = true;
                    continue;
                }
                join_set.spawn(fetch_action_task(
                    idx,
                    action_kind,
                    self.config.clone(),
                    client.clone(),
                    creds.clone(),
                    region.clone(),
                    cap,
                    started,
                    Arc::clone(&sem),
                    Arc::clone(&task_cancel),
                ));
            }

            let mut ordered: BTreeMap<usize, ActionTaskResult> = BTreeMap::new();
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
                    Ok(ActionFetchOutput::Pages(pages)) => {
                        for val in pages {
                            acc.extract(item.action, &val);
                            if acc.truncated {
                                break;
                            }
                        }
                    }
                    Ok(ActionFetchOutput::EcsResources(resources)) => {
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

            if run_target_health
                && acc.has_load_balancers()
                && !acc.truncated
                && !cancel.is_cancelled()
                && started.elapsed() <= TOTAL_SCAN_TIMEOUT
            {
                run_elb_target_health(
                    &self.config,
                    &client,
                    &creds,
                    &mut acc,
                    &mut partial_failures,
                    started,
                    &sem,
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
