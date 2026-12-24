//! Multi-step ECS / Fargate discovery orchestration (cluster -> services -> describe).

use p2a_ports::{CancellationCheck, PortError};
use serde_json::{json, Value};

use crate::cloud::aws_live::extract::{run_extractor, ExtractionAccumulator, ExtractorId};
use crate::cloud::aws_live::pagination::handle_action_error;
use crate::cloud::aws_live::wire::{call_json_rpc_raw, JsonRpcCall, WireContext};
use crate::cloud::aws_live::xml::str_cursor;

const MAX_PAGES: usize = 50;

async fn ecs_call(
    ctx: &WireContext<'_>,
    action: &str,
    amz_target: &str,
    payload: String,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    call_json_rpc_raw(
        ctx,
        JsonRpcCall {
            service: "ecs",
            sigv4_service: "ecs",
            action,
            amz_target,
            content_type: "application/x-amz-json-1.1",
            payload,
        },
        cancel,
    )
    .await
}

pub(super) async fn run_ecs_discovery(
    ctx: &WireContext<'_>,
    acc: &mut ExtractionAccumulator<'_>,
    partial_failures: &mut Vec<String>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    let mut clusters = Vec::new();
    let mut next_token: Option<String> = None;

    for _ in 0..MAX_PAGES {
        let payload = next_token.as_deref().map_or_else(
            || "{}".to_string(),
            |t| json!({ "nextToken": t }).to_string(),
        );
        let res = ecs_call(
            ctx,
            "ListClusters",
            "AmazonEC2ContainerServiceV20141113.ListClusters",
            payload,
            cancel,
        )
        .await;
        match res {
            Ok(val) => {
                clusters.extend(
                    val.get("clusterArns")
                        .or_else(|| val.get("ClusterArns"))
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
                next_token = str_cursor(&val, &["nextToken", "NextToken"]);
                if next_token.is_none() {
                    break;
                }
            }
            Err(err) => return handle_action_error("ecs", "ListClusters", err, partial_failures),
        }
    }

    for cluster_arn in clusters {
        if discover_cluster_services(ctx, acc, &cluster_arn, partial_failures, cancel).await? {
            return Ok(());
        }
    }
    Ok(())
}

async fn discover_cluster_services(
    ctx: &WireContext<'_>,
    acc: &mut ExtractionAccumulator<'_>,
    cluster_arn: &str,
    partial_failures: &mut Vec<String>,
    cancel: &dyn CancellationCheck,
) -> Result<bool, PortError> {
    let mut svc_next: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let payload = match svc_next.as_deref() {
            Some(tok) => json!({ "cluster": cluster_arn, "nextToken": tok }).to_string(),
            None => json!({ "cluster": cluster_arn }).to_string(),
        };
        let res = ecs_call(
            ctx,
            "ListServices",
            "AmazonEC2ContainerServiceV20141113.ListServices",
            payload,
            cancel,
        )
        .await;
        match res {
            Ok(val) => {
                let arns: Vec<String> = val
                    .get("serviceArns")
                    .or_else(|| val.get("ServiceArns"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if arns.is_empty() {
                    run_extractor(ExtractorId::EcsServices, acc, &val);
                } else {
                    for chunk in arns.chunks(10) {
                        describe_service_chunk(
                            ctx,
                            acc,
                            cluster_arn,
                            chunk,
                            partial_failures,
                            cancel,
                        )
                        .await?;
                        if acc.truncated {
                            return Ok(true);
                        }
                    }
                }
                if acc.truncated {
                    return Ok(true);
                }
                svc_next = str_cursor(&val, &["nextToken", "NextToken"]);
                if svc_next.is_none() {
                    break;
                }
            }
            Err(err) => {
                handle_action_error("ecs", "ListServices", err, partial_failures)?;
                break;
            }
        }
    }
    Ok(false)
}

async fn describe_service_chunk(
    ctx: &WireContext<'_>,
    acc: &mut ExtractionAccumulator<'_>,
    cluster_arn: &str,
    chunk: &[String],
    partial_failures: &mut Vec<String>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    let desc_payload = json!({ "cluster": cluster_arn, "services": chunk }).to_string();
    let desc_res = ecs_call(
        ctx,
        "DescribeServices",
        "AmazonEC2ContainerServiceV20141113.DescribeServices",
        desc_payload,
        cancel,
    )
    .await;
    match desc_res {
        Ok(desc_val) => {
            if desc_val
                .get("services")
                .or_else(|| desc_val.get("Services"))
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                run_extractor(ExtractorId::EcsServices, acc, &desc_val);
            } else {
                for arn in chunk {
                    run_extractor(
                        ExtractorId::EcsServices,
                        acc,
                        &json!({ "serviceArns": [arn] }),
                    );
                }
            }
        }
        Err(err) => {
            handle_action_error("ecs", "DescribeServices", err, partial_failures)?;
            for arn in chunk {
                run_extractor(
                    ExtractorId::EcsServices,
                    acc,
                    &json!({ "serviceArns": [arn] }),
                );
            }
        }
    }
    Ok(())
}
