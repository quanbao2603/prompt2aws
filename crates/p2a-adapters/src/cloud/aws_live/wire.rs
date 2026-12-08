//! Protocol-specific AWS wire execution (`QueryXml`, `RestXml`, `RestJson`, `JsonRpc`),
//! lexicographically sorted SigV4 query parameters, CloudFront `us-east-1` signing,
//! and multi-step ECS / ELBv2 discovery orchestration.

use std::collections::BTreeMap;
use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use reqwest::Method;
use serde_json::{json, Value};

use crate::ai::http_transport::{read_bounded_response_bytes, validate_and_build_pinned_client};
use crate::cloud::sigv4::{sign_aws_request, AwsCredentials, SigV4Request};

use super::actions::{DiscoveryAction, WireProtocol};
use super::client::{
    build_sorted_query, classify_aws_http_status, redact_reqwest_error, AwsLiveConfig,
    MAX_THROTTLE_ATTEMPTS, PER_REQUEST_TIMEOUT,
};
use super::discovery::handle_action_error;
use super::discovery_extract::ExtractionAccumulator;
use super::xml::parse_aws_xml;

const MAX_PAGES: usize = 50;

pub(super) struct WireContext<'a> {
    pub config: &'a AwsLiveConfig,
    pub client: &'a reqwest::Client,
    pub creds: &'a AwsCredentials,
    pub region: &'a str,
}

struct SignedCall<'a> {
    service: &'a str,
    sigv4_service: &'a str,
    sigv4_region: &'a str,
    action: &'a str,
    method: Method,
    url: String,
    host: String,
    canonical_uri: String,
    canonical_query: String,
    extra_headers: &'a [(&'a str, &'a str)],
    payload: Vec<u8>,
}

struct JsonRpcCall<'a> {
    service: &'a str,
    sigv4_service: &'a str,
    action: &'a str,
    amz_target: &'a str,
    content_type: &'a str,
    payload: String,
}

async fn execute_signed_bytes(
    ctx: &WireContext<'_>,
    call: &SignedCall<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let _ = ctx.client;
    let (_endpoint, pinned_client) = validate_and_build_pinned_client(
        &ctx.config.net_policy,
        &call.url,
        Duration::from_secs(5),
        PER_REQUEST_TIMEOUT,
    )
    .await?;
    let context = format!("AWS {}:{}", call.service, call.action);
    let mut last_err = PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        "request failed",
        true,
    );

    for attempt in 0..MAX_THROTTLE_ATTEMPTS {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let signed = sign_aws_request(
            ctx.creds,
            &SigV4Request {
                service: call.sigv4_service,
                region: call.sigv4_region,
                method: call.method.as_str(),
                host: &call.host,
                canonical_uri: &call.canonical_uri,
                canonical_query: &call.canonical_query,
                payload: &call.payload,
            },
        );
        let mut rb = pinned_client
            .request(call.method.clone(), &call.url)
            .body(call.payload.clone());
        for &(k, v) in call.extra_headers {
            rb = rb.header(k, v);
        }
        for (k, v) in signed {
            rb = rb.header(k, v);
        }

        let mut resp = match rb.send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = redact_reqwest_error(&context, &e);
                if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(25 * (1u64 << attempt))).await;
                    continue;
                }
                return Err(last_err);
            }
        };

        let status = resp.status().as_u16();
        let bytes =
            read_bounded_response_bytes(&context, &mut resp, ctx.config.max_body_bytes, cancel)
                .await?;
        if !(200..300).contains(&status) {
            let err = classify_aws_http_status(call.service, call.action, status, &bytes);
            if err.is_retryable() && attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                last_err = err;
                tokio::time::sleep(Duration::from_millis(30 * (1u64 << attempt))).await;
                continue;
            }
            return Err(err);
        }
        return Ok(bytes);
    }
    Err(last_err)
}

fn parse_json_bytes(service: &str, action: &str, bytes: &[u8]) -> Result<Value, PortError> {
    serde_json::from_slice(bytes).map_err(|e| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("AWS {service}:{action} invalid JSON response: {e}"),
            false,
        )
    })
}

fn parse_xml_or_json_bytes(service: &str, action: &str, bytes: &[u8]) -> Result<Value, PortError> {
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<') {
        parse_aws_xml(bytes)
    } else {
        parse_json_bytes(service, action, bytes)
    }
}

pub(super) async fn call_query_xml_raw(
    ctx: &WireContext<'_>,
    service: &str,
    action: &str,
    params: &BTreeMap<&str, String>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let canonical_query = build_sorted_query(params);
    let default_host = format!("{service}.{}.amazonaws.com", ctx.region);
    let override_path = format!("/aws/{service}");
    let (url, host, canonical_uri) =
        ctx.config
            .resolve_target(&default_host, &override_path, Some(&canonical_query))?;
    let bytes = execute_signed_bytes(
        ctx,
        &SignedCall {
            service,
            sigv4_service: service,
            sigv4_region: ctx.region,
            action,
            method: Method::GET,
            url,
            host,
            canonical_uri,
            canonical_query,
            extra_headers: &[],
            payload: Vec::new(),
        },
        cancel,
    )
    .await?;
    parse_xml_or_json_bytes(service, action, &bytes)
}

async fn call_rest_raw(
    ctx: &WireContext<'_>,
    action_kind: DiscoveryAction,
    path: &str,
    cursor_key: &str,
    next_token: Option<&str>,
    expect_xml: bool,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let mut params = BTreeMap::new();
    if let Some(tok) = next_token {
        params.insert(cursor_key, tok.to_string());
    }
    let canonical_query = build_sorted_query(&params);
    let query_opt = (!canonical_query.is_empty()).then_some(canonical_query.as_str());
    let service = action_kind.service();
    let action = action_kind.action_name();
    let default_host = action_kind.default_host(ctx.region);
    let override_prefix = format!("/aws/{service}");
    let (url, host, canonical_uri) =
        ctx.config
            .resolve_rest_target(&default_host, path, &override_prefix, query_opt)?;
    let extra: &[(&str, &str)] = if expect_xml {
        &[]
    } else {
        &[("Accept", "application/json")]
    };
    let bytes = execute_signed_bytes(
        ctx,
        &SignedCall {
            service,
            sigv4_service: action_kind.sigv4_service(),
            sigv4_region: action_kind.sigv4_region(ctx.region),
            action,
            method: Method::GET,
            url,
            host,
            canonical_uri,
            canonical_query,
            extra_headers: extra,
            payload: Vec::new(),
        },
        cancel,
    )
    .await?;
    if expect_xml {
        parse_aws_xml(&bytes)
    } else {
        parse_json_bytes(service, action, &bytes)
    }
}

async fn call_json_rpc_raw(
    ctx: &WireContext<'_>,
    rpc: JsonRpcCall<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let default_host = format!("{}.{}.amazonaws.com", rpc.sigv4_service, ctx.region);
    let override_path = format!("/aws/{}", rpc.service);
    let (url, host, canonical_uri) =
        ctx.config
            .resolve_target(&default_host, &override_path, None)?;
    let bytes = execute_signed_bytes(
        ctx,
        &SignedCall {
            service: rpc.service,
            sigv4_service: rpc.sigv4_service,
            sigv4_region: ctx.region,
            action: rpc.action,
            method: Method::POST,
            url,
            host,
            canonical_uri,
            canonical_query: String::new(),
            extra_headers: &[
                ("Content-Type", rpc.content_type),
                ("X-Amz-Target", rpc.amz_target),
            ],
            payload: rpc.payload.into_bytes(),
        },
        cancel,
    )
    .await?;
    parse_json_bytes(rpc.service, rpc.action, &bytes)
}

pub(super) async fn call_action_page(
    ctx: &WireContext<'_>,
    action_kind: DiscoveryAction,
    next_token: Option<&str>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let service = action_kind.service();
    let action = action_kind.action_name();
    let cursor_key = action_kind.cursor_param_key();
    match action_kind.protocol() {
        WireProtocol::QueryXml { version } => {
            let mut params = BTreeMap::from([
                ("Action", action.to_string()),
                ("Version", version.to_string()),
            ]);
            if let Some(tok) = next_token {
                params.insert(cursor_key, tok.to_string());
            }
            call_query_xml_raw(ctx, service, action, &params, cancel).await
        }
        WireProtocol::RestXml { path } => {
            call_rest_raw(ctx, action_kind, path, cursor_key, next_token, true, cancel).await
        }
        WireProtocol::RestJson { path } => {
            call_rest_raw(
                ctx,
                action_kind,
                path,
                cursor_key,
                next_token,
                false,
                cancel,
            )
            .await
        }
        WireProtocol::JsonRpc {
            amz_target,
            content_type,
            default_body,
        } => {
            let payload = action_kind.json_rpc_payload(default_body, next_token);
            call_json_rpc_raw(
                ctx,
                JsonRpcCall {
                    service,
                    sigv4_service: action_kind.sigv4_service(),
                    action,
                    amz_target,
                    content_type,
                    payload,
                },
                cancel,
            )
            .await
        }
    }
}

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
                    acc.extract(DiscoveryAction::EcsListServices, &val);
                    if acc.truncated {
                        return Ok(());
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
    }
    Ok(())
}

pub(super) fn str_cursor(val: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|&k| {
        val.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}
