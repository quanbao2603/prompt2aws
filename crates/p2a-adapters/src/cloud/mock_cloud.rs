//! Deterministic offline Mock AWS/MiniStack discovery and logs adapters for CI & contract tests.

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudLogsPort, CloudTargetKind,
    DiscoveredGraph, DiscoveredRelation, DiscoveredResource, DiscoveryRequest, LogEvent,
    LogQueryRequest, LogQueryResponse, PortError, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES,
    MAX_LOG_EVENTS,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::Redactor;

use crate::cloud::capabilities::{
    aws_live_capabilities, ministack_capabilities, mock_capabilities,
};

/// Offline deterministic cloud discovery adapter simulating AWS Live or MiniStack graphs.
#[derive(Debug, Clone)]
pub struct MockCloudDiscoveryAdapter {
    target_kind: CloudTargetKind,
    graph: DiscoveredGraph,
}

impl MockCloudDiscoveryAdapter {
    /// Builds a realistic 4-level AWS graph (`VPC -> Public & Private Subnets -> ALB/ECS/RDS + S3/Lambda/CloudFront`).
    pub fn sample_aws(region: &str) -> Self {
        Self::new(
            CloudTargetKind::AwsLive,
            sample_graph(CloudTargetKind::AwsLive, region),
        )
    }

    /// Builds a MiniStack-scoped graph with narrowed `ministack_capabilities()`.
    pub fn sample_ministack(region: &str) -> Self {
        Self::new(
            CloudTargetKind::MiniStack,
            sample_graph(CloudTargetKind::MiniStack, region),
        )
    }

    pub fn new(target_kind: CloudTargetKind, graph: DiscoveredGraph) -> Self {
        Self { target_kind, graph }
    }
}

impl CloudDiscoveryPort for MockCloudDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        self.target_kind
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        match self.target_kind {
            CloudTargetKind::MiniStack => ministack_capabilities(),
            CloudTargetKind::AwsLive => aws_live_capabilities(),
            CloudTargetKind::Mock => mock_capabilities(),
        }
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
            let mut out = self.graph.clone();
            out.region = request.region;
            if !request.requested_services.is_empty() {
                out.resources.retain(|r| {
                    mock_resource_matches_requested(
                        self.target_kind,
                        r,
                        &request.requested_services,
                    )
                });
            }
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            if out.resources.len() > cap {
                out.resources.truncate(cap);
                out.truncated_at_limit = true;
            }
            let kept_ids: BTreeSet<String> = out
                .resources
                .iter()
                .map(|r| r.resource_id.clone())
                .collect();
            out.relations.retain(|rel| {
                kept_ids.contains(&rel.from_resource_id) && kept_ids.contains(&rel.to_resource_id)
            });
            Ok(out)
        })
    }
}

fn mock_resource_matches_requested(
    target_kind: CloudTargetKind,
    res: &DiscoveredResource,
    requested: &[String],
) -> bool {
    requested.iter().any(|raw| {
        let s = raw.trim();
        if s.is_empty() {
            return false;
        }
        if s.eq_ignore_ascii_case(&res.resource_kind) {
            return true;
        }
        if res
            .catalog_entry_id
            .as_deref()
            .is_some_and(|id| s.eq_ignore_ascii_case(id))
        {
            return true;
        }
        target_kind != CloudTargetKind::MiniStack
            && matches!(res.resource_kind.as_str(), "vpc" | "subnet")
            && s.eq_ignore_ascii_case("ec2")
    })
}

/// Offline mock cloud logs adapter returning bounded log lines (including test secrets for redaction tests).
#[derive(Debug, Clone)]
pub struct MockCloudLogsAdapter {
    target_kind: CloudTargetKind,
    enabled: bool,
    events: Vec<LogEvent>,
}

impl MockCloudLogsAdapter {
    pub fn with_events(target_kind: CloudTargetKind, enabled: bool, events: Vec<LogEvent>) -> Self {
        Self {
            target_kind,
            enabled,
            events,
        }
    }

    pub fn sample(target_kind: CloudTargetKind, enabled: bool) -> Self {
        Self::with_events(
            target_kind,
            enabled,
            vec![
                LogEvent {
                    timestamp_ms: 1_700_000_001_000,
                    stream_name: "ecs/api/001".to_string(),
                    message: "INFO startup complete using key AKIAIOSFODNN7EXAMPLE".to_string(),
                },
                LogEvent {
                    timestamp_ms: 1_700_000_002_000,
                    stream_name: "ecs/api/001".to_string(),
                    message: "WARN auth header Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U".to_string(),
                },
            ],
        )
    }
}

impl CloudLogsPort for MockCloudLogsAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        self.target_kind
    }

    fn can_read_logs(&self) -> bool {
        self.enabled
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
            if !self.enabled {
                return Err(PortError::not_supported("mock logs disabled"));
            }
            let limit = request.max_events.clamp(1, MAX_LOG_EVENTS);
            let filter = request
                .filter_pattern
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let redactor = Redactor::new();
            let mut events = Vec::new();
            let mut total_bytes = 0usize;
            let mut truncated = false;
            let mut redactions_applied = 0usize;

            for ev in &self.events {
                let (clean, rep) = redactor.redact_text(&ev.message);
                if let Some(pat) = filter {
                    if !clean.contains(pat) && !ev.stream_name.contains(pat) {
                        continue;
                    }
                }
                if events.len() >= limit {
                    truncated = true;
                    break;
                }
                if total_bytes.saturating_add(clean.len()) > MAX_LOG_BYTES {
                    truncated = true;
                    break;
                }
                total_bytes += clean.len();
                redactions_applied += rep.redacted_count;
                events.push(LogEvent {
                    timestamp_ms: ev.timestamp_ms,
                    stream_name: ev.stream_name.clone(),
                    message: clean,
                });
            }

            Ok(LogQueryResponse {
                target_kind: self.target_kind,
                region: request.region,
                log_group: request.log_group,
                events,
                truncated,
                redactions_applied,
            })
        })
    }
}

fn sample_network_resources(region: &str) -> Vec<DiscoveredResource> {
    vec![
        DiscoveredResource {
            resource_id: "vpc-01".to_string(),
            arn: Some(format!("arn:aws:ec2:{region}:123456789012:vpc/vpc-01")),
            resource_kind: "vpc".to_string(),
            catalog_entry_id: None,
            name: "Prod VPC".to_string(),
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
        DiscoveredResource {
            resource_id: "subnet-pub-a".to_string(),
            arn: Some(format!(
                "arn:aws:ec2:{region}:123456789012:subnet/subnet-pub-a"
            )),
            resource_kind: "subnet".to_string(),
            catalog_entry_id: None,
            name: "Public Subnet A".to_string(),
            region: region.to_string(),
            vpc_id: Some("vpc-01".to_string()),
            subnet_id: None,
            is_public_subnet: Some(true),
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
        DiscoveredResource {
            resource_id: "subnet-priv-a".to_string(),
            arn: Some(format!(
                "arn:aws:ec2:{region}:123456789012:subnet/subnet-priv-a"
            )),
            resource_kind: "subnet".to_string(),
            catalog_entry_id: None,
            name: "Private Subnet A".to_string(),
            region: region.to_string(),
            vpc_id: Some("vpc-01".to_string()),
            subnet_id: None,
            is_public_subnet: Some(false),
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
    ]
}

fn sample_workload_resources(target: CloudTargetKind, region: &str) -> Vec<DiscoveredResource> {
    let mut resources = vec![
        DiscoveredResource {
            resource_id: "s3-assets".to_string(),
            arn: Some("arn:aws:s3:::prod-assets-bucket".to_string()),
            resource_kind: "s3".to_string(),
            catalog_entry_id: None,
            name: "Assets Bucket".to_string(),
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        }
        .with_cloud_resource_kind("s3", "bucket"),
        DiscoveredResource {
            resource_id: "lambda-ingest".to_string(),
            arn: Some(format!(
                "arn:aws:lambda:{region}:123456789012:function:ingest"
            )),
            resource_kind: "lambda".to_string(),
            catalog_entry_id: None,
            name: "Ingest Lambda".to_string(),
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        }
        .with_cloud_resource_kind("lambda", "function"),
    ];

    if target != CloudTargetKind::MiniStack {
        resources.insert(
            0,
            DiscoveredResource {
                resource_id: "ec2-app-1".to_string(),
                arn: Some(format!(
                    "arn:aws:ec2:{region}:123456789012:instance/i-01234567"
                )),
                resource_kind: "ec2".to_string(),
                catalog_entry_id: None,
                name: "App Server".to_string(),
                region: region.to_string(),
                vpc_id: Some("vpc-01".to_string()),
                subnet_id: Some("subnet-priv-a".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("ec2", "instance"),
        );
        resources.push(
            DiscoveredResource {
                resource_id: "rds-primary".to_string(),
                arn: Some(format!("arn:aws:rds:{region}:123456789012:db:primary")),
                resource_kind: "rds".to_string(),
                catalog_entry_id: None,
                name: "Primary RDS".to_string(),
                region: region.to_string(),
                vpc_id: Some("vpc-01".to_string()),
                subnet_id: Some("subnet-priv-a".to_string()),
                is_public_subnet: None,
                tags: BTreeMap::new(),
                attributes: BTreeMap::new(),
            }
            .with_cloud_resource_kind("rds", "db_instance"),
        );
    }
    resources
}

fn sample_graph(target: CloudTargetKind, region: &str) -> DiscoveredGraph {
    let mut resources = sample_network_resources(region);
    resources.extend(sample_workload_resources(target, region));

    let mut relations = vec![DiscoveredRelation {
        from_resource_id: "lambda-ingest".to_string(),
        to_resource_id: "s3-assets".to_string(),
        label: Some("PutObject".to_string()),
        protocol: Some("HTTPS".to_string()),
    }];
    if target != CloudTargetKind::MiniStack {
        relations.push(DiscoveredRelation {
            from_resource_id: "ec2-app-1".to_string(),
            to_resource_id: "rds-primary".to_string(),
            label: Some("SQL".to_string()),
            protocol: Some("TCP/5432".to_string()),
        });
    }

    DiscoveredGraph {
        scan_id: format!("scan_{}_{region}", target.as_str()),
        target_kind: target,
        region: region.to_string(),
        account_alias: Some("demo-account".to_string()),
        scanned_at_epoch_secs: 1_700_000_000,
        resources,
        relations,
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    }
}
