use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{AtomicCancelFlag, CancellationCheck, PortError, PortErrorCategory};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::shared::aws_sigv4::AwsCredentials;

use super::super::actions::{
    AwsResourceDiscoverer, DiscovererFetchContext, DiscovererFetchOutput, DiscovererTaskResult,
    PaginatedDiscoverer,
};
use super::super::client::{AwsLiveConfig, TOTAL_SCAN_TIMEOUT};
use super::super::discovery_extract::ExtractionAccumulator;
use super::super::extract_network::{extract_target_groups, extract_target_health_for_lbs};
use super::super::wire::{call_action_page, call_query_xml_raw, str_cursor, WireContext};

const MAX_PAGES: usize = 50;
pub(super) const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

pub(super) struct DiscovererTaskInput {
    pub(super) idx: usize,
    pub(super) discoverer: Arc<dyn AwsResourceDiscoverer>,
    pub(super) config: AwsLiveConfig,
    pub(super) creds: AwsCredentials,
    pub(super) region: String,
    pub(super) cap: usize,
    pub(super) started: Instant,
    pub(super) sem: Arc<Semaphore>,
    pub(super) cancel: Arc<AtomicCancelFlag>,
}

pub(in super::super) struct ElbTargetHealthCtx<'a> {
    pub(super) config: &'a AwsLiveConfig,
    pub(super) creds: &'a AwsCredentials,
    pub(super) started: Instant,
    pub(super) sem: &'a Arc<Semaphore>,
}

pub(super) async fn fetch_discoverer_task(input: DiscovererTaskInput) -> DiscovererTaskResult {
    let DiscovererTaskInput {
        idx,
        discoverer,
        config,
        creds,
        region,
        cap,
        started,
        sem,
        cancel,
    } = input;
    let Ok(_permit) = sem.acquire_owned().await else {
        return DiscovererTaskResult {
            idx,
            discoverer,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    };
    if cancel.is_cancelled() {
        return DiscovererTaskResult {
            idx,
            discoverer,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    }

    let wire = WireContext {
        config: &config,
        creds: &creds,
        region: &region,
    };
    let (output, partial_failures) = discoverer
        .fetch_pages(DiscovererFetchContext {
            wire,
            cap,
            started,
            cancel: cancel.as_ref(),
        })
        .await;
    DiscovererTaskResult {
        idx,
        discoverer,
        output,
        partial_failures,
    }
}

pub(in super::super) async fn fetch_paginated_pages(
    discoverer: &PaginatedDiscoverer,
    ctx: &WireContext<'_>,
    started: Instant,
    cancel: &AtomicCancelFlag,
) -> (Result<DiscovererFetchOutput, PortError>, Vec<String>) {
    let spec = discoverer.spec();
    let mut partial_failures = Vec::new();
    let mut pages = Vec::new();
    let mut next_token: Option<String> = None;

    for _ in 0..MAX_PAGES {
        if cancel.is_cancelled() {
            return (Err(PortError::cancelled()), partial_failures);
        }
        match call_action_page(ctx, discoverer, next_token.as_deref(), cancel).await {
            Ok(val) => {
                next_token = (spec.next_token)(&val);
                pages.push(val);
                if next_token.is_none() || started.elapsed() > TOTAL_SCAN_TIMEOUT {
                    break;
                }
            }
            Err(err) => {
                if let Err(fatal) =
                    handle_action_error(spec.service, spec.action_name, err, &mut partial_failures)
                {
                    return (Err(fatal), partial_failures);
                }
                break;
            }
        }
    }

    (Ok(DiscovererFetchOutput::Pages(pages)), partial_failures)
}

pub(in super::super) async fn run_elb_target_health(
    health_ctx: ElbTargetHealthCtx<'_>,
    acc: &mut ExtractionAccumulator<'_>,
    partial_failures: &mut Vec<String>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if !acc.has_load_balancers() {
        return Ok(());
    }
    let ElbTargetHealthCtx {
        config,
        creds,
        started,
        sem,
    } = health_ctx;
    let ctx = WireContext {
        config,
        creds,
        region: acc.region,
    };
    let mut target_groups = Vec::new();
    let mut marker: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut params = BTreeMap::from([
            ("Action", "DescribeTargetGroups".to_string()),
            ("Version", "2015-12-01".to_string()),
        ]);
        if let Some(ref m) = marker {
            params.insert("Marker", m.clone());
        }
        match call_query_xml_raw(
            &ctx,
            "elasticloadbalancing",
            "DescribeTargetGroups",
            &params,
            cancel,
        )
        .await
        {
            Ok(val) => {
                target_groups.extend(extract_target_groups(&val));
                marker = val
                    .get("DescribeTargetGroupsResponse")
                    .and_then(|r| r.get("DescribeTargetGroupsResult"))
                    .and_then(|res| str_cursor(res, &["NextMarker"]))
                    .or_else(|| str_cursor(&val, &["NextMarker"]));
                if marker.is_none() {
                    break;
                }
            }
            Err(err) => {
                return handle_action_error(
                    "elasticloadbalancing",
                    "DescribeTargetGroups",
                    err,
                    partial_failures,
                );
            }
        }
    }

    let task_cancel = Arc::new(AtomicCancelFlag::new());
    let mut join_set: JoinSet<(usize, Vec<String>, Result<Value, PortError>)> = JoinSet::new();
    for (idx, (tg_arn, lb_arns)) in target_groups.into_iter().enumerate() {
        if lb_arns.is_empty() {
            continue;
        }
        let sem_c = Arc::clone(sem);
        let cancel_c = Arc::clone(&task_cancel);
        let cfg_c = config.clone();
        let creds_c = creds.clone();
        let region_c = acc.region.to_string();
        join_set.spawn(async move {
            let Ok(_permit) = sem_c.acquire_owned().await else {
                return (idx, lb_arns, Err(PortError::cancelled()));
            };
            if cancel_c.is_cancelled() || started.elapsed() > TOTAL_SCAN_TIMEOUT {
                return (idx, lb_arns, Err(PortError::cancelled()));
            }
            let tctx = WireContext {
                config: &cfg_c,
                creds: &creds_c,
                region: &region_c,
            };
            let params = BTreeMap::from([
                ("Action", "DescribeTargetHealth".to_string()),
                ("TargetGroupArn", tg_arn),
                ("Version", "2015-12-01".to_string()),
            ]);
            let res = call_query_xml_raw(
                &tctx,
                "elasticloadbalancing",
                "DescribeTargetHealth",
                &params,
                cancel_c.as_ref(),
            )
            .await;
            (idx, lb_arns, res)
        });
    }

    let mut ordered: BTreeMap<usize, (Vec<String>, Result<Value, PortError>)> = BTreeMap::new();
    while !join_set.is_empty() {
        tokio::select! {
            res = join_set.join_next() => {
                if let Some(Ok((idx, lb_arns, out))) = res {
                    ordered.insert(idx, (lb_arns, out));
                }
            }
            () = tokio::time::sleep(CANCEL_POLL_INTERVAL) => {
                if cancel.is_cancelled() {
                    task_cancel.cancel();
                    join_set.abort_all();
                    return Err(PortError::cancelled());
                }
            }
        }
    }
    for (_idx, (lb_arns, res)) in ordered {
        match res {
            Ok(val) => extract_target_health_for_lbs(acc, &val, &lb_arns),
            Err(err) => {
                handle_action_error(
                    "elasticloadbalancing",
                    "DescribeTargetHealth",
                    err,
                    partial_failures,
                )?;
                break;
            }
        }
    }
    Ok(())
}

pub(in super::super) fn handle_action_error(
    service: &str,
    action: &str,
    err: PortError,
    partial_failures: &mut Vec<String>,
) -> Result<(), PortError> {
    if matches!(
        err.category,
        PortErrorCategory::Cancelled
            | PortErrorCategory::SizeLimit
            | PortErrorCategory::PolicyDenied
    ) {
        return Err(err);
    }
    if err.category == PortErrorCategory::Auth {
        partial_failures.push(err.message);
    } else {
        partial_failures.push(format!("{service}:{action}: {}", err.message));
    }
    Ok(())
}
