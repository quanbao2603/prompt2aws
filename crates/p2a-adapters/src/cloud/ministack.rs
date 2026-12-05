//! Local MiniStack / LocalStack adapter enforcing strict loopback SSRF allowlist,
//! disabled redirects, bounded response reads, per-service `partial_failures` isolation,
//! and truthful `ministack_capabilities()` (`AGENTS.md` §8 & §15, `P1-7`).

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveredResource, DiscoveryRequest, PortError, PortErrorCategory,
    MAX_DISCOVERED_RESOURCES,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::{OutboundNetPolicy, Redactor};
use serde_json::Value;

use crate::ai::http_transport::{read_bounded_response_bytes, validate_url_with_dns_async};
use crate::cloud::capabilities::ministack_capabilities;

const MINISTACK_HEALTH_MAX_BYTES: usize = 64 * 1024;
const MINISTACK_DISCOVERY_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
enum MiniStackAction {
    Ec2DescribeVpcs,
    Ec2DescribeSubnets,
    S3ListBuckets,
    DynamoDbListTables,
    SqsListQueues,
    LambdaListFunctions,
    EcsListClusters,
}

impl MiniStackAction {
    const ALL: &'static [Self] = &[
        Self::Ec2DescribeVpcs,
        Self::Ec2DescribeSubnets,
        Self::S3ListBuckets,
        Self::DynamoDbListTables,
        Self::SqsListQueues,
        Self::LambdaListFunctions,
        Self::EcsListClusters,
    ];

    const fn service(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs | Self::Ec2DescribeSubnets => "ec2",
            Self::S3ListBuckets => "s3",
            Self::DynamoDbListTables => "dynamodb",
            Self::SqsListQueues => "sqs",
            Self::LambdaListFunctions => "lambda",
            Self::EcsListClusters => "ecs",
        }
    }

    const fn action_name(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs => "DescribeVpcs",
            Self::Ec2DescribeSubnets => "DescribeSubnets",
            Self::S3ListBuckets => "ListBuckets",
            Self::DynamoDbListTables => "ListTables",
            Self::SqsListQueues => "ListQueues",
            Self::LambdaListFunctions => "ListFunctions",
            Self::EcsListClusters => "ListClusters",
        }
    }

    fn matches_requested(self, requested: &[String]) -> bool {
        if requested.is_empty() {
            return true;
        }
        requested.iter().any(|s| match self {
            Self::Ec2DescribeVpcs => s.eq_ignore_ascii_case("ec2") || s.eq_ignore_ascii_case("vpc"),
            Self::Ec2DescribeSubnets => {
                s.eq_ignore_ascii_case("ec2") || s.eq_ignore_ascii_case("subnet")
            }
            _ => s.eq_ignore_ascii_case(self.service()),
        })
    }
}

/// Loopback-confined MiniStack adapter (never allows non-loopback SSRF or redirects).
#[derive(Debug, Clone)]
pub struct MiniStackDiscoveryAdapter {
    endpoint: String,
    policy: OutboundNetPolicy,
    client: Result<reqwest::Client, String>,
}

fn mini_err(
    code: &'static str,
    cat: PortErrorCategory,
    msg: impl Into<String>,
    retryable: bool,
) -> PortError {
    PortError::new(code, cat, msg, retryable)
}

impl MiniStackDiscoveryAdapter {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self::new_with_policy(endpoint, OutboundNetPolicy::for_local_ministack())
    }

    pub fn new_with_policy(endpoint: impl Into<String>, policy: OutboundNetPolicy) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string());
        Self {
            endpoint: endpoint.into(),
            policy,
            client,
        }
    }

    pub fn with_net_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.policy = policy;
        self
    }

    fn http_client(&self) -> Result<&reqwest::Client, PortError> {
        self.client.as_ref().map_err(|msg| {
            mini_err(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed constructing MiniStack HTTP client: {msg}"),
                false,
            )
        })
    }

    pub fn validate_endpoint(&self) -> Result<(), PortError> {
        self.policy
            .validate_url(&self.endpoint)
            .map(|_| ())
            .map_err(|err| {
                mini_err(
                    port_error_codes::POLICY_DENIED,
                    PortErrorCategory::PolicyDenied,
                    err.to_string(),
                    false,
                )
            })
    }

    /// Verifies that a local MiniStack daemon is reachable at `/_ministack/health`
    /// under strict loopback SSRF policy and bounded response size.
    pub async fn check_health(&self, cancel: &dyn CancellationCheck) -> Result<(), PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        self.validate_endpoint()?;
        let health_url = format!("{}/_ministack/health", self.endpoint.trim_end_matches('/'));
        validate_url_with_dns_async(&self.policy, &health_url).await?;

        let mut resp = self
            .http_client()?
            .get(&health_url)
            .send()
            .await
            .map_err(|e| {
                let (msg, _) = Redactor::new().redact_text(&e.to_string());
                mini_err(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!(
                        "MiniStack loopback unreachable at '{}': {msg}",
                        self.endpoint
                    ),
                    true,
                )
            })?;
        let status = resp.status().as_u16();
        let _ =
            read_bounded_response_bytes("ministack", &mut resp, MINISTACK_HEALTH_MAX_BYTES, cancel)
                .await?;
        if !(200..300).contains(&status) {
            return Err(mini_err(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("MiniStack health returned HTTP {status}"),
                status >= 500,
            ));
        }
        Ok(())
    }

    async fn query_action_json(
        &self,
        action: MiniStackAction,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, PortError> {
        let base = self.endpoint.trim().trim_end_matches('/');
        let url = format!("{base}/?Action={}", action.action_name());
        validate_url_with_dns_async(&self.policy, &url).await?;

        let mut resp = self
            .http_client()?
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| {
                let (msg, _) = Redactor::new().redact_text(&e.to_string());
                mini_err(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!(
                        "{}:{} transport error: {msg}",
                        action.service(),
                        action.action_name()
                    ),
                    true,
                )
            })?;

        let status = resp.status().as_u16();
        let bytes = read_bounded_response_bytes(
            "ministack",
            &mut resp,
            MINISTACK_DISCOVERY_MAX_BYTES,
            cancel,
        )
        .await?;
        if !(200..300).contains(&status) {
            let raw_snip: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
            let (safe_snip, _) = Redactor::new().redact_text(&raw_snip);
            return Err(mini_err(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!(
                    "{}:{} returned HTTP {status}: {safe_snip}",
                    action.service(),
                    action.action_name()
                ),
                status >= 500,
            )
            .with_status(status));
        }

        serde_json::from_slice(&bytes).map_err(|e| {
            mini_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!(
                    "{}:{} returned non-JSON response: {e}",
                    action.service(),
                    action.action_name()
                ),
                false,
            )
        })
    }
}

impl CloudDiscoveryPort for MiniStackDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::MiniStack
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        ministack_capabilities()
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
            self.validate_endpoint()?;
            validate_url_with_dns_async(&self.policy, &self.endpoint).await?;

            let region = if request.region.trim().is_empty() {
                "us-east-1".to_string()
            } else {
                request.region.clone()
            };
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let mut resources = Vec::new();
            let mut partial_failures = Vec::new();
            let mut truncated = false;

            for &action in MiniStackAction::ALL {
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                if !action.matches_requested(&request.requested_services) {
                    continue;
                }
                match self.query_action_json(action, cancel).await {
                    Ok(val) => {
                        extract_ministack_action(
                            action,
                            &val,
                            &region,
                            cap,
                            &mut resources,
                            &mut truncated,
                        );
                        if truncated {
                            break;
                        }
                    }
                    Err(err)
                        if matches!(
                            err.category,
                            PortErrorCategory::Cancelled
                                | PortErrorCategory::SizeLimit
                                | PortErrorCategory::PolicyDenied
                        ) =>
                    {
                        return Err(err);
                    }
                    Err(err) => {
                        partial_failures.push(err.message);
                    }
                }
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            Ok(DiscoveredGraph {
                scan_id: format!("scan_ministack_{region}_{now}"),
                target_kind: CloudTargetKind::MiniStack,
                region,
                account_alias: request
                    .account_alias
                    .or_else(|| Some("ministack-local".to_string())),
                scanned_at_epoch_secs: now,
                resources,
                relations: Vec::new(),
                partial_failures,
                truncated_at_limit: truncated,
            })
        })
    }
}

fn extract_tag_name(val: &Value) -> Option<String> {
    val.get("Tags").and_then(Value::as_array).and_then(|tags| {
        tags.iter().find_map(|t| {
            (t.get("Key").and_then(Value::as_str) == Some("Name"))
                .then(|| t.get("Value").and_then(Value::as_str).map(str::to_string))
                .flatten()
        })
    })
}

fn extract_ministack_action(
    action: MiniStackAction,
    val: &Value,
    region: &str,
    cap: usize,
    out: &mut Vec<DiscoveredResource>,
    truncated: &mut bool,
) {
    let items = |k: &str| val.get(k).and_then(Value::as_array).into_iter().flatten();
    let mut emit = |id: String,
                    arn: Option<String>,
                    kind: &str,
                    cat: Option<&str>,
                    name: String,
                    vpc: Option<String>,
                    sub: Option<String>,
                    pub_sub: Option<bool>| {
        if out.len() >= cap {
            *truncated = true;
            return;
        }
        out.push(DiscoveredResource {
            resource_id: id,
            arn,
            resource_kind: kind.to_string(),
            catalog_entry_id: cat.map(str::to_string),
            name,
            region: region.to_string(),
            vpc_id: vpc,
            subnet_id: sub,
            is_public_subnet: pub_sub,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    };

    match action {
        MiniStackAction::Ec2DescribeVpcs => {
            for v in items("Vpcs") {
                let id = v.get("VpcId").and_then(Value::as_str).unwrap_or_default();
                if !id.is_empty() {
                    emit(
                        id.to_string(),
                        None,
                        "vpc",
                        None,
                        extract_tag_name(v).unwrap_or_else(|| id.to_string()),
                        Some(id.to_string()),
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::Ec2DescribeSubnets => {
            for s in items("Subnets") {
                let id = s
                    .get("SubnetId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !id.is_empty() {
                    emit(
                        id.to_string(),
                        None,
                        "subnet",
                        None,
                        extract_tag_name(s).unwrap_or_else(|| id.to_string()),
                        s.get("VpcId").and_then(Value::as_str).map(str::to_string),
                        Some(id.to_string()),
                        s.get("MapPublicIpOnLaunch").and_then(Value::as_bool),
                    );
                }
            }
        }
        MiniStackAction::S3ListBuckets => {
            for b in items("Buckets") {
                let name = b.get("Name").and_then(Value::as_str).unwrap_or_default();
                if !name.is_empty() {
                    emit(
                        format!("s3:{name}"),
                        Some(format!("arn:aws:s3:::{name}")),
                        "s3",
                        Some("service:storage:amazon-simple-storage-service"),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::DynamoDbListTables => {
            for t in items("TableNames") {
                if let Some(name) = t.as_str().filter(|s| !s.is_empty()) {
                    emit(
                        format!("ddb:{name}"),
                        None,
                        "dynamodb",
                        Some("service:databases:amazon-dynamodb"),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::SqsListQueues => {
            for q in items("QueueUrls") {
                if let Some(url) = q.as_str().filter(|s| !s.is_empty()) {
                    let name = url.rsplit('/').next().unwrap_or(url).to_string();
                    emit(
                        url.to_string(),
                        Some(url.to_string()),
                        "sqs",
                        Some("service:application-integration:amazon-simple-queue-service"),
                        name,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::LambdaListFunctions => {
            for f in items("Functions") {
                let name = f
                    .get("FunctionName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !name.is_empty() {
                    let arn = f
                        .get("FunctionArn")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let id = arn.clone().unwrap_or_else(|| name.to_string());
                    emit(
                        id,
                        arn,
                        "lambda",
                        Some("service:compute:aws-lambda"),
                        name.to_string(),
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        MiniStackAction::EcsListClusters => {
            for c in val
                .get("clusterArns")
                .or_else(|| val.get("ClusterArns"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(arn) = c.as_str().filter(|s| !s.is_empty()) {
                    let name = arn.rsplit('/').next().unwrap_or(arn).to_string();
                    emit(
                        arn.to_string(),
                        Some(arn.to_string()),
                        "ecs",
                        Some("service:containers:amazon-elastic-container-service"),
                        name,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
    }
}
