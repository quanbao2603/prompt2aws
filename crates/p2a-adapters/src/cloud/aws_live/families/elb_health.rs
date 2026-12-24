//! ELBv2 target group & target health multi-step post-pass discovery (`S3-4`).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_ports::{AtomicCancelFlag, CancellationCheck, PortError};
use serde_json::Value;
use tokio::task::JoinSet;

use crate::cloud::aws_live::client::TOTAL_SCAN_TIMEOUT;
use crate::cloud::aws_live::extract::{
    extract_target_groups, extract_target_health_for_lbs, ExtractionAccumulator,
};
use crate::cloud::aws_live::pagination::{handle_action_error, ElbTargetHealthCtx};
use crate::cloud::aws_live::wire::{call_query_xml_raw, WireContext};
use crate::cloud::aws_live::xml::str_cursor;

const MAX_PAGES: usize = 50;

pub(super) async fn run_elb_target_health(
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
    let cancel_poll = std::time::Duration::from_millis(25);
    while !join_set.is_empty() {
        tokio::select! {
            res = join_set.join_next() => {
                if let Some(Ok((idx, lb_arns, out))) = res {
                    ordered.insert(idx, (lb_arns, out));
                }
            }
            () = tokio::time::sleep(cancel_poll) => {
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
