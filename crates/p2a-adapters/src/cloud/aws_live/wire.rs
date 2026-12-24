//! Protocol-specific AWS wire execution (`QueryXml`, `RestXml`, `RestJson`, `JsonRpc`),
//! lexicographically sorted SigV4 query parameters, and pagination call dispatch.

use std::collections::BTreeMap;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use reqwest::Method;
use serde_json::Value;

use crate::shared::aws_sigv4::AwsCredentials;

use super::client::{build_sorted_query, scrub_port_error_credentials, AwsLiveConfig};
use super::transport::{execute_signed_aws_http, SignedAwsHttpCall};
use super::xml::parse_aws_xml;

pub(super) struct WireContext<'a> {
    pub config: &'a AwsLiveConfig,
    pub creds: &'a AwsCredentials,
    pub region: &'a str,
}

/// Wire protocol family and endpoint metadata for an AWS discovery call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WireProtocol {
    QueryXml {
        version: &'static str,
    },
    RestXml {
        path: &'static str,
    },
    RestJson {
        path: &'static str,
    },
    JsonRpc {
        amz_target: &'static str,
        content_type: &'static str,
        default_body: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostStyle {
    Regional,
    GlobalFixed(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JsonCursorField {
    None,
    ExclusiveStartTableName,
    CognitoNextToken,
    PascalNextToken,
    CamelNextToken,
    WafNextMarker,
    KmsMarker,
}

impl JsonCursorField {
    pub(super) fn build_payload(self, default_body: &str, next_token: Option<&str>) -> String {
        let Some(tok) = next_token else {
            return default_body.to_string();
        };
        let escaped = Value::String(tok.to_string()).to_string();
        match self {
            Self::None => default_body.to_string(),
            Self::ExclusiveStartTableName => {
                format!("{{\"ExclusiveStartTableName\":{escaped}}}")
            }
            Self::CognitoNextToken => {
                format!("{{\"MaxResults\":60,\"NextToken\":{escaped}}}")
            }
            Self::PascalNextToken => format!("{{\"NextToken\":{escaped}}}"),
            Self::CamelNextToken => format!("{{\"nextToken\":{escaped}}}"),
            Self::WafNextMarker => {
                format!("{{\"Scope\":\"REGIONAL\",\"NextMarker\":{escaped}}}")
            }
            Self::KmsMarker => format!("{{\"Marker\":{escaped}}}"),
        }
    }
}

/// Declarative configuration for a standard single-endpoint paginated AWS discoverer.
#[derive(Clone, Copy)]
pub(super) struct PaginatedDiscovererSpec {
    #[cfg(test)]
    pub(super) id: &'static str,
    pub(super) service: &'static str,
    pub(super) sigv4_service: &'static str,
    pub(super) host_style: HostStyle,
    pub(super) is_global_us_east_1: bool,
    pub(super) action_name: &'static str,
    pub(super) protocol: WireProtocol,
    pub(super) cursor_param_key: &'static str,
    pub(super) json_cursor: JsonCursorField,
    #[cfg(test)]
    pub(super) iam_actions: &'static [&'static str],
    pub(super) aliases: &'static [&'static str],
    #[cfg(test)]
    pub(super) capability_keys: &'static [&'static str],
    pub(super) next_token: fn(&Value) -> Option<String>,
    pub(super) extractor: super::extract::ExtractorId,
    #[cfg(test)]
    pub(super) sample_payload: fn() -> Value,
}

impl PaginatedDiscovererSpec {
    fn sigv4_region<'r>(&self, request_region: &'r str) -> &'r str {
        if self.is_global_us_east_1 {
            "us-east-1"
        } else {
            request_region
        }
    }

    fn default_host(&self, region: &str) -> String {
        match self.host_style {
            HostStyle::GlobalFixed(host) => host.to_string(),
            HostStyle::Regional => format!("{}.{}.amazonaws.com", self.sigv4_service, region),
        }
    }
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
    spec: &PaginatedDiscovererSpec,
    path: &str,
    next_token: Option<&str>,
    expect_xml: bool,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let mut params = BTreeMap::new();
    if let Some(tok) = next_token {
        params.insert(spec.cursor_param_key, tok.to_string());
    }
    let canonical_query = build_sorted_query(&params);
    let query_opt = (!canonical_query.is_empty()).then_some(canonical_query.as_str());
    let service = spec.service;
    let action = spec.action_name;
    let default_host = spec.default_host(ctx.region);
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
            sigv4_service: spec.sigv4_service,
            sigv4_region: spec.sigv4_region(ctx.region),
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
    spec: &PaginatedDiscovererSpec,
    next_token: Option<&str>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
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
            call_rest_raw(ctx, spec, path, next_token, true, cancel).await
        }
        WireProtocol::RestJson { path } => {
            call_rest_raw(ctx, spec, path, next_token, false, cancel).await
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
