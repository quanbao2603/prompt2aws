//! Read-only AWS Live Discovery adapter (`AwsLiveDiscoveryAdapter`) and exhaustive
//! `DiscoveryAction` pagination runner.

use std::collections::BTreeMap;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind, DiscoveredGraph,
    DiscoveryRequest, PortError, PortErrorCategory, MAX_DISCOVERED_RESOURCES,
};
use p2a_schema::catalog::CapabilityMatrix;
use serde_json::Value;

use crate::cloud::capabilities::aws_live_capabilities;
use crate::cloud::sigv4::AwsCredentials;

use super::actions::DiscoveryAction;
pub use super::actions::DISCOVERY_IAM_ACTIONS;
use super::client::{
    build_aws_http_client, unwrap_pooled_client, AwsLiveConfig, TOTAL_SCAN_TIMEOUT,
};
use super::discovery_extract::ExtractionAccumulator;
use super::extract_network::{extract_target_groups, extract_target_health_for_lbs};
use super::wire::{
    call_action_page, call_query_xml_raw, run_ecs_discovery, str_cursor, WireContext,
};

const MAX_PAGES: usize = 50;

/// Read-only AWS Live Discovery adapter supporting all 22 read-only discovery actions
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

    async fn paginate_action(
        &self,
        client: &reqwest::Client,
        creds: &AwsCredentials,
        action_kind: DiscoveryAction,
        acc: &mut ExtractionAccumulator<'_>,
        partial_failures: &mut Vec<String>,
        cancel: &dyn CancellationCheck,
    ) -> Result<(), PortError> {
        let ctx = WireContext {
            config: &self.config,
            client,
            creds,
            region: acc.region,
        };
        if action_kind == DiscoveryAction::EcsListServices {
            return run_ecs_discovery(&ctx, acc, partial_failures, cancel).await;
        }
        if action_kind == DiscoveryAction::ElbDescribeTargetHealth {
            return run_elb_target_health(&ctx, acc, partial_failures, cancel).await;
        }

        let service = action_kind.service();
        let action = action_kind.action_name();
        let mut next_token: Option<String> = None;

        for _page_idx in 0..MAX_PAGES {
            match call_action_page(&ctx, action_kind, next_token.as_deref(), cancel).await {
                Ok(val) => {
                    acc.extract(action_kind, &val);
                    if acc.truncated {
                        return Ok(());
                    }
                    next_token = extract_next_token_for_action(action_kind, &val);
                    if next_token.is_none() {
                        break;
                    }
                }
                Err(err) => {
                    handle_action_error(service, action, err, partial_failures)?;
                    break;
                }
            }
        }
        Ok(())
    }
}

async fn run_elb_target_health(
    ctx: &WireContext<'_>,
    acc: &mut ExtractionAccumulator<'_>,
    partial_failures: &mut Vec<String>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if !acc.has_load_balancers() {
        return Ok(());
    }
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
            ctx,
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

    for (tg_arn, lb_arns) in target_groups {
        if lb_arns.is_empty() {
            continue;
        }
        let params = BTreeMap::from([
            ("Action", "DescribeTargetHealth".to_string()),
            ("TargetGroupArn", tg_arn),
            ("Version", "2015-12-01".to_string()),
        ]);
        match call_query_xml_raw(
            ctx,
            "elasticloadbalancing",
            "DescribeTargetHealth",
            &params,
            cancel,
        )
        .await
        {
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

pub(super) fn handle_action_error(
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

pub(super) fn extract_next_token_for_action(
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
            if is_truncated {
                non_empty_str(dl.get("NextMarker"))
            } else {
                None
            }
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
        | DiscoveryAction::EcsListServices => {
            non_empty_str(val.get("nextToken").or_else(|| val.get("NextToken")))
        }
        DiscoveryAction::CognitoListUserPools | DiscoveryAction::EventBridgeListEventBuses => {
            non_empty_str(val.get("NextToken").or_else(|| val.get("nextToken")))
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
            let client = unwrap_pooled_client(&self.client)?;
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let started = Instant::now();

            let mut acc = ExtractionAccumulator::new(&region, cap);
            let mut partial_failures: Vec<String> = Vec::new();

            for &action_kind in DiscoveryAction::ALL {
                let service = action_kind.service();
                let action = action_kind.action_name();
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                if started.elapsed() > TOTAL_SCAN_TIMEOUT {
                    partial_failures.push(format!(
                        "scan timeout ({}s) reached before {service}:{action}",
                        TOTAL_SCAN_TIMEOUT.as_secs()
                    ));
                    break;
                }
                if !request.requested_services.is_empty()
                    && !request
                        .requested_services
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(service))
                {
                    continue;
                }

                self.paginate_action(
                    client,
                    &creds,
                    action_kind,
                    &mut acc,
                    &mut partial_failures,
                    cancel,
                )
                .await?;
                if acc.truncated {
                    break;
                }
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
