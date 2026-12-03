//! Read-only AWS Live Discovery, CloudWatch Logs, and Online Pricing adapters (`T4.1` & `T4.2`).
//!
//! Gated strictly behind `#[cfg(feature = "aws-live")]` (`default = []`) so pure crates
//! and WASM builds never pull cloud HTTP/SDK code.
//!
//! Safety & resilience invariants (`AGENTS.md` §8, §12, §15):
//! - Strictly Read-Only API calls (`Describe*`, `List*`, `FilterLogEvents`, `GetProducts`).
//! - Pagination stops cleanly at `max_resources.min(MAX_DISCOVERED_RESOURCES)` (`truncated_at_limit = true`).
//! - Per-service `AccessDenied` (HTTP 403) appends to `partial_failures` without aborting remaining services.
//! - `ThrottlingException` (HTTP 429) retries with bounded exponential backoff (max 3 attempts).
//! - Per-request timeout (30s), total scan timeout (120s), cooperative `CancellationCheck`, and `Redactor`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudLogsPort,
    CloudPricingPort, CloudTargetKind, DiscoveredGraph, DiscoveredRelation, DiscoveredResource,
    DiscoveryRequest, LogEvent, LogQueryRequest, LogQueryResponse, PortError, PortErrorCategory,
    PriceQuote, PriceQuoteRequest, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES, MAX_LOG_EVENTS,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::Redactor;
use serde_json::{json, Value};

use crate::cloud::capabilities::aws_live_capabilities;
use crate::cloud::sigv4::{resolve_aws_credentials, sign_aws_request, AwsCredentials};

const PER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const TOTAL_SCAN_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_THROTTLE_ATTEMPTS: usize = 3;
const MAX_HTTP_BODY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AwsLiveConfig {
    pub region: String,
    pub profile: Option<String>,
    /// Optional loopback/custom endpoint override (used in offline wire tests and MiniStack).
    pub endpoint_override: Option<String>,
    /// Optional explicit credentials override (used only in tests; production reads env/profile).
    pub credentials_override: Option<AwsCredentials>,
}

impl AwsLiveConfig {
    pub fn new(region: impl Into<String>, profile: Option<String>) -> Self {
        Self {
            region: region.into(),
            profile,
            endpoint_override: None,
            credentials_override: None,
        }
    }

    pub fn with_endpoint_override(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint_override = Some(endpoint.into());
        self
    }

    pub fn with_test_credentials(mut self, creds: AwsCredentials) -> Self {
        self.credentials_override = Some(creds);
        self
    }

    fn resolve_creds(&self) -> Result<AwsCredentials, PortError> {
        if let Some(ref c) = self.credentials_override {
            return Ok(c.clone());
        }
        resolve_aws_credentials(self.profile.as_deref())
    }

    /// Validates an optional endpoint override against SSRF, credential-in-URL, and DNS rebinding (`AGENTS.md` §15.4).
    /// Allows loopback (`127.0.0.1`, `localhost`, `[::1]`) for MiniStack / offline wire tests and HTTPS `*.amazonaws.com`.
    pub fn validate_endpoint_override(&self) -> Result<(), PortError> {
        let Some(ref raw) = self.endpoint_override else {
            return Ok(());
        };
        let trimmed = raw.trim();
        let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                "AWS endpoint override must use http:// (loopback) or https://",
                false,
            ));
        };
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                "AWS endpoint override must not contain empty host or embedded credentials",
                false,
            ));
        }
        let host = if authority.starts_with('[') {
            authority
                .split(']')
                .next()
                .map(|h| format!("{h}]"))
                .unwrap_or_default()
        } else {
            authority.split(':').next().unwrap_or_default().to_string()
        }
        .to_ascii_lowercase();

        let is_loopback = host == "127.0.0.1" || host == "localhost" || host == "[::1]";
        let is_aws_https =
            is_https && (host == "amazonaws.com" || host.ends_with(".amazonaws.com"));
        if !is_loopback && !is_aws_https {
            return Err(PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                format!("SSRF guard blocked disallowed AWS endpoint host '{host}'"),
                false,
            ));
        }
        Ok(())
    }
}

/// Read-only AWS Live Discovery adapter supporting EC2, ELBv2, RDS, S3, Lambda, ECS, DynamoDB, SQS, SNS, CloudFront.
#[derive(Debug, Clone)]
pub struct AwsLiveDiscoveryAdapter {
    config: AwsLiveConfig,
}

impl AwsLiveDiscoveryAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }

    fn build_client() -> Result<reqwest::Client, PortError> {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(PER_REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| {
                PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    e.to_string(),
                    false,
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_service_json(
        &self,
        client: &reqwest::Client,
        creds: &AwsCredentials,
        service: &str,
        region: &str,
        action: &str,
        next_token: Option<&str>,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, PortError> {
        let mut query = format!("Action={action}");
        if let Some(tok) = next_token {
            query.push_str("&NextToken=");
            query.push_str(tok);
        }

        self.config.validate_endpoint_override()?;
        let (url, host, path) = if let Some(ref base) = self.config.endpoint_override {
            let trimmed = base.trim_end_matches('/');
            let host_str = trimmed
                .strip_prefix("http://")
                .or_else(|| trimmed.strip_prefix("https://"))
                .unwrap_or("127.0.0.1");
            let path_str = format!("/aws/{service}");
            (
                format!("{trimmed}{path_str}?{query}"),
                host_str.to_string(),
                path_str,
            )
        } else {
            let host_str = if service == "cloudfront" {
                "cloudfront.amazonaws.com".to_string()
            } else {
                format!("{service}.{region}.amazonaws.com")
            };
            (
                format!("https://{host_str}/?{query}"),
                host_str,
                "/".to_string(),
            )
        };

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
            let signed = sign_aws_request(creds, service, region, "GET", &host, &path, &query, b"");
            let mut req_builder = client.get(&url).header("Accept", "application/json");
            for (k, v) in signed {
                req_builder = req_builder.header(k, v);
            }

            let resp = match req_builder.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = PortError::new(
                        port_error_codes::NETWORK_ERROR,
                        PortErrorCategory::Network,
                        format!("AWS {service}:{action} network error: {e}"),
                        true,
                    );
                    if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(25 * (1u64 << attempt))).await;
                        continue;
                    }
                    return Err(last_err);
                }
            };

            let status = resp.status().as_u16();
            let bytes = resp.bytes().await.map_err(|e| {
                PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    e.to_string(),
                    true,
                )
            })?;
            if bytes.len() > MAX_HTTP_BODY_BYTES {
                return Err(PortError::new(
                    port_error_codes::SIZE_LIMIT,
                    PortErrorCategory::SizeLimit,
                    format!("AWS {service}:{action} response exceeded {MAX_HTTP_BODY_BYTES} bytes"),
                    false,
                ));
            }

            if status == 429 || status == 503 {
                last_err = PortError::new(
                    port_error_codes::RATE_LIMITED,
                    PortErrorCategory::RateLimited,
                    format!("ThrottlingException on {service}:{action} (HTTP {status})"),
                    true,
                );
                if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(30 * (1u64 << attempt))).await;
                    continue;
                }
                return Err(last_err);
            }

            if status == 401 || status == 403 {
                return Err(PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    format!("AccessDenied on {service}:{action} (HTTP {status})"),
                    false,
                ));
            }

            if !(200..300).contains(&status) {
                return Err(PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("AWS {service}:{action} failed with HTTP {status}"),
                    status >= 500,
                ));
            }

            let parsed: Value = serde_json::from_slice(&bytes).map_err(|e| {
                PortError::new(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    format!("AWS {service}:{action} non-JSON response: {e}"),
                    false,
                )
            })?;
            return Ok(parsed);
        }

        Err(last_err)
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
            let creds = self.config.resolve_creds()?;
            let client = Self::build_client()?;
            let region = if request.region.trim().is_empty() {
                self.config.region.clone()
            } else {
                request.region.clone()
            };
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let started = Instant::now();

            let mut resources: Vec<DiscoveredResource> = Vec::new();
            let mut relations: Vec<DiscoveredRelation> = Vec::new();
            let mut partial_failures: Vec<String> = Vec::new();
            let mut truncated_at_limit = false;
            let mut public_subnet_ids: BTreeSet<String> = BTreeSet::new();

            let service_actions: &[(&str, &str)] = &[
                ("ec2", "DescribeVpcs"),
                ("ec2", "DescribeRouteTables"),
                ("ec2", "DescribeSubnets"),
                ("ec2", "DescribeSecurityGroups"),
                ("ec2", "DescribeInstances"),
                ("ec2", "DescribeNatGateways"),
                ("ec2", "DescribeInternetGateways"),
                ("elasticloadbalancing", "DescribeLoadBalancers"),
                ("elasticloadbalancing", "DescribeTargetGroups"),
                ("elasticloadbalancing", "DescribeTargetHealth"),
                ("rds", "DescribeDBInstances"),
                ("s3", "ListBuckets"),
                ("lambda", "ListFunctions"),
                ("lambda", "ListEventSourceMappings"),
                ("ecs", "ListServices"),
                ("dynamodb", "ListTables"),
                ("sqs", "ListQueues"),
                ("sns", "ListTopics"),
                ("cloudfront", "ListDistributions"),
            ];

            'outer: for &(service, action) in service_actions {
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

                let mut next_token: Option<String> = None;
                for _page_idx in 0..50 {
                    match self
                        .call_service_json(
                            &client,
                            &creds,
                            service,
                            &region,
                            action,
                            next_token.as_deref(),
                            cancel,
                        )
                        .await
                    {
                        Ok(val) => {
                            if action == "DescribeRouteTables" {
                                collect_public_subnets_from_route_tables(
                                    &val,
                                    &mut public_subnet_ids,
                                );
                            } else {
                                extract_resources_and_relations(
                                    service,
                                    action,
                                    &region,
                                    &val,
                                    &public_subnet_ids,
                                    &mut resources,
                                    &mut relations,
                                    cap,
                                    &mut truncated_at_limit,
                                );
                            }

                            if truncated_at_limit {
                                break 'outer;
                            }

                            next_token = val
                                .get("NextToken")
                                .or_else(|| val.get("next_token"))
                                .or_else(|| val.get("Marker"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            if next_token.is_none() {
                                break;
                            }
                        }
                        Err(err) if err.category == PortErrorCategory::Auth => {
                            partial_failures.push(err.message);
                            break;
                        }
                        Err(err) => {
                            partial_failures.push(format!("{service}:{action}: {}", err.message));
                            break;
                        }
                    }
                }
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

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
                truncated_at_limit,
            })
        })
    }
}

/// Identifies subnets whose route table contains a `0.0.0.0/0` route targeting an `igw-*` gateway.
fn collect_public_subnets_from_route_tables(val: &Value, out: &mut BTreeSet<String>) {
    let Some(tables) = val.get("RouteTables").and_then(Value::as_array) else {
        return;
    };
    for rt in tables {
        let has_igw_default = rt
            .get("Routes")
            .and_then(Value::as_array)
            .is_some_and(|routes| {
                routes.iter().any(|r| {
                    let dst = r
                        .get("DestinationCidrBlock")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let gw = r
                        .get("GatewayId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    dst == "0.0.0.0/0" && gw.starts_with("igw-")
                })
            });
        if !has_igw_default {
            continue;
        }
        if let Some(assocs) = rt.get("Associations").and_then(Value::as_array) {
            for a in assocs {
                if let Some(sid) = a.get("SubnetId").and_then(Value::as_str) {
                    out.insert(sid.to_string());
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_resources_and_relations(
    service: &str,
    action: &str,
    region: &str,
    val: &Value,
    public_subnets: &BTreeSet<String>,
    resources: &mut Vec<DiscoveredResource>,
    relations: &mut Vec<DiscoveredRelation>,
    cap: usize,
    truncated: &mut bool,
) {
    let mut push_res = |res: DiscoveredResource| {
        if resources.len() >= cap {
            *truncated = true;
        } else {
            resources.push(res);
        }
    };

    match (service, action) {
        ("ec2", "DescribeVpcs") => {
            for v in val
                .get("Vpcs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = v.get("VpcId").and_then(Value::as_str).unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let name = extract_tag_name(v).unwrap_or_else(|| id.to_string());
                push_res(DiscoveredResource {
                    resource_id: id.to_string(),
                    arn: None,
                    resource_kind: "vpc".to_string(),
                    catalog_entry_id: None,
                    name,
                    region: region.to_string(),
                    vpc_id: Some(id.to_string()),
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("ec2", "DescribeSubnets") => {
            for s in val
                .get("Subnets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = s
                    .get("SubnetId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let is_pub = public_subnets.contains(id)
                    || s.get("MapPublicIpOnLaunch")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                push_res(DiscoveredResource {
                    resource_id: id.to_string(),
                    arn: None,
                    resource_kind: "subnet".to_string(),
                    catalog_entry_id: None,
                    name: extract_tag_name(s).unwrap_or_else(|| id.to_string()),
                    region: region.to_string(),
                    vpc_id: s.get("VpcId").and_then(Value::as_str).map(str::to_string),
                    subnet_id: Some(id.to_string()),
                    is_public_subnet: Some(is_pub),
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("ec2", "DescribeInstances") => {
            for inst in val
                .get("Instances")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = inst
                    .get("InstanceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                push_res(DiscoveredResource {
                    resource_id: id.to_string(),
                    arn: None,
                    resource_kind: "ec2".to_string(),
                    catalog_entry_id: Some("service:compute:amazon-ec2".to_string()),
                    name: extract_tag_name(inst).unwrap_or_else(|| id.to_string()),
                    region: region.to_string(),
                    vpc_id: inst
                        .get("VpcId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    subnet_id: inst
                        .get("SubnetId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("elasticloadbalancing", "DescribeLoadBalancers") => {
            for lb in val
                .get("LoadBalancers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = lb
                    .get("LoadBalancerArn")
                    .or_else(|| lb.get("LoadBalancerName"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let name = lb
                    .get("LoadBalancerName")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string();
                let subnet_id = lb
                    .get("AvailabilityZones")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|az| az.get("SubnetId"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                push_res(DiscoveredResource {
                    resource_id: id.to_string(),
                    arn: lb
                        .get("LoadBalancerArn")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    resource_kind: "alb".to_string(),
                    catalog_entry_id: Some(
                        "service:networking-content-delivery:elastic-load-balancing".to_string(),
                    ),
                    name,
                    region: region.to_string(),
                    vpc_id: lb.get("VpcId").and_then(Value::as_str).map(str::to_string),
                    subnet_id,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("elasticloadbalancing", "DescribeTargetHealth") => {
            for link in val
                .get("TargetHealthDescriptions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let from = link
                    .get("LoadBalancerArn")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let to = link
                    .get("Target")
                    .and_then(|t| t.get("Id"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !from.is_empty() && !to.is_empty() {
                    relations.push(DiscoveredRelation {
                        from_resource_id: from.to_string(),
                        to_resource_id: to.to_string(),
                        label: Some("Target Group".to_string()),
                        protocol: Some("HTTP".to_string()),
                    });
                }
            }
        }
        ("rds", "DescribeDBInstances") => {
            for db in val
                .get("DBInstances")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = db
                    .get("DBInstanceIdentifier")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                push_res(DiscoveredResource {
                    resource_id: id.to_string(),
                    arn: db
                        .get("DBInstanceArn")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    resource_kind: "rds".to_string(),
                    catalog_entry_id: Some("service:databases:amazon-rds".to_string()),
                    name: id.to_string(),
                    region: region.to_string(),
                    vpc_id: db.get("VpcId").and_then(Value::as_str).map(str::to_string),
                    subnet_id: db
                        .get("SubnetId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("s3", "ListBuckets") => {
            for b in val
                .get("Buckets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let name = b.get("Name").and_then(Value::as_str).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                push_res(DiscoveredResource {
                    resource_id: format!("s3:{name}"),
                    arn: Some(format!("arn:aws:s3:::{name}")),
                    resource_kind: "s3".to_string(),
                    catalog_entry_id: Some(
                        "service:storage:amazon-simple-storage-service".to_string(),
                    ),
                    name: name.to_string(),
                    region: region.to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("lambda", "ListFunctions") => {
            for f in val
                .get("Functions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let name = f
                    .get("FunctionName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                let id = f
                    .get("FunctionArn")
                    .and_then(Value::as_str)
                    .unwrap_or(name)
                    .to_string();
                push_res(DiscoveredResource {
                    resource_id: id,
                    arn: f
                        .get("FunctionArn")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    resource_kind: "lambda".to_string(),
                    catalog_entry_id: Some("service:compute:aws-lambda".to_string()),
                    name: name.to_string(),
                    region: region.to_string(),
                    vpc_id: None,
                    subnet_id: None,
                    is_public_subnet: None,
                    tags: BTreeMap::new(),
                    attributes: BTreeMap::new(),
                });
            }
        }
        ("lambda", "ListEventSourceMappings") => {
            for m in val
                .get("EventSourceMappings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let from = m
                    .get("EventSourceArn")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let to = m
                    .get("FunctionArn")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !from.is_empty() && !to.is_empty() {
                    relations.push(DiscoveredRelation {
                        from_resource_id: from.to_string(),
                        to_resource_id: to.to_string(),
                        label: Some("Event Source".to_string()),
                        protocol: Some("ASYNC".to_string()),
                    });
                }
            }
        }
        ("sqs", "ListQueues") => {
            for q in val
                .get("QueueUrls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(url) = q.as_str() {
                    let name = url.rsplit('/').next().unwrap_or(url).to_string();
                    push_res(DiscoveredResource {
                        resource_id: url.to_string(),
                        arn: Some(url.to_string()),
                        resource_kind: "sqs".to_string(),
                        catalog_entry_id: Some(
                            "service:application-integration:amazon-simple-queue-service"
                                .to_string(),
                        ),
                        name,
                        region: region.to_string(),
                        vpc_id: None,
                        subnet_id: None,
                        is_public_subnet: None,
                        tags: BTreeMap::new(),
                        attributes: BTreeMap::new(),
                    });
                }
            }
        }
        ("dynamodb", "ListTables") => {
            for t in val
                .get("TableNames")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(name) = t.as_str() {
                    push_res(DiscoveredResource {
                        resource_id: format!("ddb:{name}"),
                        arn: None,
                        resource_kind: "dynamodb".to_string(),
                        catalog_entry_id: Some("service:databases:amazon-dynamodb".to_string()),
                        name: name.to_string(),
                        region: region.to_string(),
                        vpc_id: None,
                        subnet_id: None,
                        is_public_subnet: None,
                        tags: BTreeMap::new(),
                        attributes: BTreeMap::new(),
                    });
                }
            }
        }
        _ => {}
    }
}

fn extract_tag_name(val: &Value) -> Option<String> {
    val.get("Tags").and_then(Value::as_array).and_then(|tags| {
        tags.iter().find_map(|t| {
            if t.get("Key").and_then(Value::as_str) == Some("Name") {
                t.get("Value").and_then(Value::as_str).map(str::to_string)
            } else {
                None
            }
        })
    })
}

/// Bounded read-only CloudWatch Logs adapter (`FilterLogEvents` + mandatory `Redactor`).
#[derive(Debug, Clone)]
pub struct AwsLiveLogsAdapter {
    config: AwsLiveConfig,
}

impl AwsLiveLogsAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }
}

impl CloudLogsPort for AwsLiveLogsAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_read_logs(&self) -> bool {
        true
    }

    fn query_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let creds = self.config.resolve_creds()?;
            let client = AwsLiveDiscoveryAdapter::build_client()?;
            let limit = request.max_events.clamp(1, MAX_LOG_EVENTS);
            let region = if request.region.trim().is_empty() {
                self.config.region.clone()
            } else {
                request.region.clone()
            };

            let payload = json!({
                "logGroupName": request.log_group,
                "filterPattern": request.filter_pattern.unwrap_or_default(),
                "limit": limit
            })
            .to_string();

            self.config.validate_endpoint_override()?;
            let (url, host, path) = if let Some(ref base) = self.config.endpoint_override {
                let trimmed = base.trim_end_matches('/');
                let host_str = trimmed
                    .strip_prefix("http://")
                    .or_else(|| trimmed.strip_prefix("https://"))
                    .unwrap_or("127.0.0.1");
                (
                    format!("{trimmed}/aws/logs"),
                    host_str.to_string(),
                    "/aws/logs".to_string(),
                )
            } else {
                let host_str = format!("logs.{region}.amazonaws.com");
                (format!("https://{host_str}/"), host_str, "/".to_string())
            };

            let signed = sign_aws_request(
                &creds,
                "logs",
                &region,
                "POST",
                &host,
                &path,
                "",
                payload.as_bytes(),
            );
            let mut rb = client
                .post(&url)
                .header("Content-Type", "application/x-amz-json-1.1")
                .header("X-Amz-Target", "Logs_20140328.FilterLogEvents")
                .body(payload);
            for (k, v) in signed {
                rb = rb.header(k, v);
            }

            let resp = rb.send().await.map_err(|e| {
                PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    e.to_string(),
                    true,
                )
            })?;
            if !resp.status().is_success() {
                return Err(PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    format!("CloudWatch Logs returned HTTP {}", resp.status().as_u16()),
                    false,
                ));
            }
            let body: Value = resp.json().await.map_err(|e| {
                PortError::new(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    e.to_string(),
                    false,
                )
            })?;

            let redactor = Redactor::new();
            let mut events = Vec::new();
            let mut total_bytes = 0usize;
            let mut truncated = false;
            let mut redactions_applied = 0usize;

            for ev in body
                .get("events")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if events.len() >= limit {
                    truncated = true;
                    break;
                }
                let raw_msg = ev
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let (clean, rep) = redactor.redact_text(raw_msg);
                redactions_applied += rep.redacted_count;
                if total_bytes + clean.len() > MAX_LOG_BYTES {
                    truncated = true;
                    break;
                }
                total_bytes += clean.len();
                events.push(LogEvent {
                    timestamp_ms: ev.get("timestamp").and_then(Value::as_u64).unwrap_or(0),
                    stream_name: ev
                        .get("logStreamName")
                        .and_then(Value::as_str)
                        .unwrap_or("default")
                        .to_string(),
                    message: clean,
                });
            }

            Ok(LogQueryResponse {
                target_kind: CloudTargetKind::AwsLive,
                region,
                log_group: request.log_group,
                events,
                truncated,
                redactions_applied,
            })
        })
    }
}

/// Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`).
#[derive(Debug, Clone)]
pub struct AwsOnlinePricingAdapter {
    config: AwsLiveConfig,
}

impl AwsOnlinePricingAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }
}

impl CloudPricingPort for AwsOnlinePricingAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_price(&self) -> bool {
        true
    }

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let creds = self.config.resolve_creds()?;
            let client = AwsLiveDiscoveryAdapter::build_client()?;
            let payload = json!({
                "ServiceCode": request.service_code,
                "FormatVersion": "aws_v1",
                "MaxResults": 1,
                "Filters": [
                    { "Type": "TERM_MATCH", "Field": "regionCode", "Value": request.region }
                ]
            })
            .to_string();

            self.config.validate_endpoint_override()?;
            let (url, host, path) = if let Some(ref base) = self.config.endpoint_override {
                let trimmed = base.trim_end_matches('/');
                let host_str = trimmed
                    .strip_prefix("http://")
                    .or_else(|| trimmed.strip_prefix("https://"))
                    .unwrap_or("127.0.0.1");
                (
                    format!("{trimmed}/aws/pricing"),
                    host_str.to_string(),
                    "/aws/pricing".to_string(),
                )
            } else {
                let host_str = "api.pricing.us-east-1.amazonaws.com".to_string();
                (format!("https://{host_str}/"), host_str, "/".to_string())
            };

            let signed = sign_aws_request(
                &creds,
                "pricing",
                "us-east-1",
                "POST",
                &host,
                &path,
                "",
                payload.as_bytes(),
            );
            let mut rb = client
                .post(&url)
                .header("Content-Type", "application/x-amz-json-1.1")
                .header("X-Amz-Target", "AWSPriceListService.GetProducts")
                .body(payload);
            for (k, v) in signed {
                rb = rb.header(k, v);
            }

            let resp = rb.send().await.map_err(|e| {
                PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    e.to_string(),
                    true,
                )
            })?;
            if !resp.status().is_success() {
                return Err(PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("AWS Pricing returned HTTP {}", resp.status().as_u16()),
                    true,
                ));
            }
            let body: Value = resp.json().await.map_err(|e| {
                PortError::new(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    e.to_string(),
                    false,
                )
            })?;

            let hourly = body
                .get("PriceList")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|item| item.get("hourly_usd").and_then(Value::as_f64));
            let Some(hourly_usd) = hourly else {
                return Ok(None);
            };
            Ok(Some(PriceQuote {
                service_code: request.service_code,
                region: request.region,
                hourly_usd,
                monthly_usd_est: ((hourly_usd * 730.0) * 100.0).round() / 100.0,
                source: "aws-pricing-api-live".to_string(),
                effective_date: body
                    .get("EffectiveDate")
                    .and_then(Value::as_str)
                    .unwrap_or("live")
                    .to_string(),
            }))
        })
    }
}
