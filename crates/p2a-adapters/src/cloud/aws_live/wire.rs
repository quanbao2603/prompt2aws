//! Protocol-specific AWS wire execution (`QueryXml`, `RestXml`, `RestJson`, `JsonRpc`),
//! lexicographically sorted SigV4 query parameters, CloudFront `us-east-1` signing,
//! and multi-step ECS / ELBv2 discovery orchestration.

use std::collections::BTreeMap;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use reqwest::Method;
use serde_json::{json, Value};

use crate::shared::aws_sigv4::AwsCredentials;

use super::actions::{AwsResourceDiscoverer, PaginatedDiscoverer, WireProtocol};
use super::client::{build_sorted_query, scrub_port_error_credentials, AwsLiveConfig};
use super::discovery::handle_action_error;
use super::discovery_extract::ExtractionAccumulator;
use super::extract_services;
use super::transport::{execute_signed_aws_http, SignedAwsHttpCall};
use super::xml::parse_aws_xml;

const MAX_PAGES: usize = 50;

pub(super) struct WireContext<'a> {
    pub config: &'a AwsLiveConfig,
    pub creds: &'a AwsCredentials,
    pub region: &'a str,
}

pub(super) struct JsonRpcCall<'a> {
    pub(super) service: &'a str,
    pub(super) sigv4_service: &'a str,
    pub(super) action: &'a str,
    pub(super) amz_target: &'a str,
    pub(super) content_type: &'a str,
    pub(super) payload: String,
}

pub(super) struct RestJsonCall<'a> {
    pub(super) service: &'a str,
    pub(super) sigv4_service: &'a str,
    pub(super) action: &'a str,
    pub(super) method: Method,
    pub(super) path: &'a str,
    pub(super) query: &'a BTreeMap<&'a str, String>,
    pub(super) payload: Option<String>,
}

async fn execute_signed_bytes(
    ctx: &WireContext<'_>,
    call: &SignedAwsHttpCall<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    execute_signed_aws_http(ctx.config, ctx.creds, call, cancel).await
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
        &SignedAwsHttpCall {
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
        .map_err(|e| scrub_port_error_credentials(e, ctx.creds))
}

async fn call_rest_raw(
    ctx: &WireContext<'_>,
    discoverer: &PaginatedDiscoverer,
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
    let service = discoverer.service();
    let action = discoverer.action_name();
    let default_host = discoverer.default_host(ctx.region);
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
        &SignedAwsHttpCall {
            service,
            sigv4_service: discoverer.sigv4_service(),
            sigv4_region: discoverer.sigv4_region(ctx.region),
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
    .map_err(|e| scrub_port_error_credentials(e, ctx.creds))
}

pub(super) async fn call_rest_json_raw(
    ctx: &WireContext<'_>,
    request: RestJsonCall<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let canonical_query = build_sorted_query(request.query);
    let query_opt = (!canonical_query.is_empty()).then_some(canonical_query.as_str());
    let default_host = format!("{}.{}.amazonaws.com", request.service, ctx.region);
    let override_prefix = format!("/aws/{}", request.service);
    let (url, host, canonical_uri) =
        ctx.config
            .resolve_rest_target(&default_host, request.path, &override_prefix, query_opt)?;
    let payload_bytes = request.payload.unwrap_or_default().into_bytes();
    let mut headers = vec![("Accept", "application/json")];
    if !payload_bytes.is_empty() {
        headers.push(("Content-Type", "application/json"));
    }
    let bytes = execute_signed_bytes(
        ctx,
        &SignedAwsHttpCall {
            service: request.service,
            sigv4_service: request.sigv4_service,
            sigv4_region: ctx.region,
            action: request.action,
            method: request.method,
            url,
            host,
            canonical_uri,
            canonical_query,
            extra_headers: &headers,
            payload: payload_bytes,
        },
        cancel,
    )
    .await?;
    parse_json_bytes(request.service, request.action, &bytes)
        .map_err(|e| scrub_port_error_credentials(e, ctx.creds))
}

pub(super) async fn call_json_rpc_raw(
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
        &SignedAwsHttpCall {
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
        .map_err(|e| scrub_port_error_credentials(e, ctx.creds))
}

pub(super) async fn call_action_page(
    ctx: &WireContext<'_>,
    discoverer: &PaginatedDiscoverer,
    next_token: Option<&str>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let spec = discoverer.spec();
    let service = spec.service;
    let action = spec.action_name;
    let cursor_key = spec.cursor_param_key;
    match spec.protocol {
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
            call_rest_raw(ctx, discoverer, path, cursor_key, next_token, true, cancel).await
        }
        WireProtocol::RestJson { path } => {
            call_rest_raw(ctx, discoverer, path, cursor_key, next_token, false, cancel).await
        }
        WireProtocol::JsonRpc {
            amz_target,
            content_type,
            default_body,
        } => {
            let payload = spec.json_cursor.build_payload(default_body, next_token);
            call_json_rpc_raw(
                ctx,
                JsonRpcCall {
                    service,
                    sigv4_service: spec.sigv4_service,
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
                    extract_services::extract_ecs_services(acc, &val);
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
