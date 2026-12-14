use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    AtomicCancelFlag, CancellationCheck, DiscoveredResource, PortError, PortErrorCategory,
};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::cloud::sigv4::AwsCredentials;

use super::super::actions::DiscoveryAction;
use super::super::client::{AwsLiveConfig, TOTAL_SCAN_TIMEOUT};
use super::super::discovery_extract::ExtractionAccumulator;
use super::super::extract_network::{extract_target_groups, extract_target_health_for_lbs};
use super::super::wire::{
    call_action_page, call_query_xml_raw, run_ecs_discovery, str_cursor, WireContext,
};

const MAX_PAGES: usize = 50;
pub(super) const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

pub(super) enum ActionFetchOutput {
    Pages(Vec<Value>),
    EcsResources(Vec<DiscoveredResource>),
}

pub(super) struct ActionTaskResult {
    pub(super) idx: usize,
    pub(super) action: DiscoveryAction,
    pub(super) output: Result<ActionFetchOutput, PortError>,
    pub(super) partial_failures: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn fetch_action_task(
    idx: usize,
    action_kind: DiscoveryAction,
    config: AwsLiveConfig,
    client: reqwest::Client,
    creds: AwsCredentials,
    region: String,
    cap: usize,
    started: Instant,
    sem: Arc<Semaphore>,
    cancel: Arc<AtomicCancelFlag>,
) -> ActionTaskResult {
    let Ok(_permit) = sem.acquire_owned().await else {
        return ActionTaskResult {
            idx,
            action: action_kind,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    };
    if cancel.is_cancelled() {
        return ActionTaskResult {
            idx,
            action: action_kind,
            output: Err(PortError::cancelled()),
            partial_failures: Vec::new(),
        };
    }
    let service = action_kind.service();
    let action = action_kind.action_name();
    if started.elapsed() > TOTAL_SCAN_TIMEOUT {
        return ActionTaskResult {
            idx,
            action: action_kind,
            output: Ok(ActionFetchOutput::Pages(Vec::new())),
            partial_failures: vec![format!(
                "scan timeout ({}s) reached before {service}:{action}",
                TOTAL_SCAN_TIMEOUT.as_secs()
            )],
        };
    }

    let ctx = WireContext {
        config: &config,
        client: &client,
        creds: &creds,
        region: &region,
    };
    let mut partial_failures = Vec::new();
    if action_kind == DiscoveryAction::EcsListServices {
        let mut ecs_acc = ExtractionAccumulator::new(&region, cap);
        let output = run_ecs_discovery(&ctx, &mut ecs_acc, &mut partial_failures, cancel.as_ref())
            .await
            .map(|()| ActionFetchOutput::EcsResources(ecs_acc.resources));
        return ActionTaskResult {
            idx,
            action: action_kind,
            output,
            partial_failures,
        };
    }

    let mut pages = Vec::new();
    let mut next_token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        if cancel.is_cancelled() {
            return ActionTaskResult {
                idx,
                action: action_kind,
                output: Err(PortError::cancelled()),
                partial_failures,
            };
        }
        match call_action_page(&ctx, action_kind, next_token.as_deref(), cancel.as_ref()).await {
            Ok(val) => {
                next_token = extract_next_token_for_action(action_kind, &val);
                pages.push(val);
                if next_token.is_none() || started.elapsed() > TOTAL_SCAN_TIMEOUT {
                    break;
                }
            }
            Err(err) => {
                if let Err(fatal) = handle_action_error(service, action, err, &mut partial_failures)
                {
                    return ActionTaskResult {
                        idx,
                        action: action_kind,
                        output: Err(fatal),
                        partial_failures,
                    };
                }
                break;
            }
        }
    }
    ActionTaskResult {
        idx,
        action: action_kind,
        output: Ok(ActionFetchOutput::Pages(pages)),
        partial_failures,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_elb_target_health(
    config: &AwsLiveConfig,
    client: &reqwest::Client,
    creds: &AwsCredentials,
    acc: &mut ExtractionAccumulator<'_>,
    partial_failures: &mut Vec<String>,
    started: Instant,
    sem: &Arc<Semaphore>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if !acc.has_load_balancers() {
        return Ok(());
    }
    let ctx = WireContext {
        config,
        client,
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
        let client_c = client.clone();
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
                client: &client_c,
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

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_ec2_next_token(val: &Value) -> Option<String> {
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            if k.starts_with("Describe") && k.ends_with("Response") {
                if let Some(tok) = non_empty_str(v.get("nextToken").or_else(|| v.get("NextToken")))
                {
                    return Some(tok);
                }
            }
        }
    }
    non_empty_str(
        val.get("NextToken")
            .or_else(|| val.get("nextToken"))
            .or_else(|| val.get("next_token")),
    )
}

pub(in super::super) fn extract_next_token_for_action(
    action_kind: DiscoveryAction,
    val: &Value,
) -> Option<String> {
    match action_kind {
        DiscoveryAction::Ec2DescribeVpcs
        | DiscoveryAction::Ec2DescribeRouteTables
        | DiscoveryAction::Ec2DescribeSubnets
        | DiscoveryAction::Ec2DescribeInstances
        | DiscoveryAction::Ec2DescribeNatGateways
        | DiscoveryAction::Ec2DescribeInternetGateways => extract_ec2_next_token(val),
        DiscoveryAction::ElbDescribeLoadBalancers | DiscoveryAction::ElbDescribeTargetHealth => {
            non_empty_str(
                val.get("DescribeLoadBalancersResponse")
                    .and_then(|r| r.get("DescribeLoadBalancersResult"))
                    .and_then(|r| r.get("NextMarker"))
                    .or_else(|| val.get("NextMarker"))
                    .or_else(|| val.get("Marker")),
            )
        }
        DiscoveryAction::RdsDescribeDbInstances => non_empty_str(
            val.get("DescribeDBInstancesResponse")
                .and_then(|r| r.get("DescribeDBInstancesResult"))
                .and_then(|r| r.get("Marker"))
                .or_else(|| val.get("Marker")),
        ),
        DiscoveryAction::ElastiCacheDescribeCacheClusters => non_empty_str(
            val.get("DescribeCacheClustersResponse")
                .and_then(|r| r.get("DescribeCacheClustersResult"))
                .and_then(|r| r.get("Marker"))
                .or_else(|| val.get("Marker")),
        ),
        DiscoveryAction::S3ListBuckets => non_empty_str(
            val.get("ListAllMyBucketsResult")
                .and_then(|r| {
                    r.get("ContinuationToken")
                        .or_else(|| r.get("NextContinuationToken"))
                })
                .or_else(|| val.get("ContinuationToken")),
        ),
        DiscoveryAction::CloudFrontListDistributions => {
            let dl = val.get("DistributionList").unwrap_or(val);
            let is_truncated = dl
                .get("IsTruncated")
                .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
            is_truncated
                .then(|| non_empty_str(dl.get("NextMarker")))
                .flatten()
        }
        DiscoveryAction::Route53ListHostedZones => {
            let hz = val.get("ListHostedZonesResponse").unwrap_or(val);
            let is_truncated = hz
                .get("IsTruncated")
                .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
            is_truncated
                .then(|| non_empty_str(hz.get("NextMarker")))
                .flatten()
        }
        DiscoveryAction::LambdaListFunctions | DiscoveryAction::LambdaListEventSourceMappings => {
            non_empty_str(val.get("NextMarker").or_else(|| val.get("Marker")))
        }
        DiscoveryAction::DynamoDbListTables => non_empty_str(val.get("LastEvaluatedTableName")),
        DiscoveryAction::SqsListQueues => non_empty_str(
            val.get("ListQueuesResponse")
                .and_then(|r| r.get("ListQueuesResult"))
                .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
                .or_else(|| val.get("NextToken"))
                .or_else(|| val.get("nextToken")),
        ),
        DiscoveryAction::SnsListTopics => non_empty_str(
            val.get("ListTopicsResponse")
                .and_then(|r| r.get("ListTopicsResult"))
                .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
                .or_else(|| val.get("NextToken"))
                .or_else(|| val.get("nextToken")),
        ),
        DiscoveryAction::ApiGatewayGetApis
        | DiscoveryAction::AppSyncListGraphqlApis
        | DiscoveryAction::StepFunctionsListStateMachines
        | DiscoveryAction::EcsListServices
        | DiscoveryAction::EksListClusters
        | DiscoveryAction::EcrDescribeRepositories => {
            non_empty_str(val.get("nextToken").or_else(|| val.get("NextToken")))
        }
        DiscoveryAction::ApiGatewayGetRestApis => non_empty_str(val.get("position")),
        DiscoveryAction::CognitoListUserPools
        | DiscoveryAction::EventBridgeListEventBuses
        | DiscoveryAction::SecretsManagerListSecrets => {
            non_empty_str(val.get("NextToken").or_else(|| val.get("nextToken")))
        }
        DiscoveryAction::Wafv2ListWebAcls | DiscoveryAction::EfsDescribeFileSystems => {
            non_empty_str(val.get("NextMarker"))
        }
        DiscoveryAction::KmsListKeys => {
            let truncated = val.get("Truncated").and_then(Value::as_bool) == Some(true);
            truncated
                .then(|| non_empty_str(val.get("NextMarker")))
                .flatten()
        }
        DiscoveryAction::OpenSearchListDomainNames => None,
    }
}
