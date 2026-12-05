//! Deterministic offline Mock AWS/MiniStack discovery and logs adapters for CI & contract tests.

use std::collections::BTreeMap;

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudLogsPort, CloudTargetKind,
    DiscoveredGraph, DiscoveredRelation, DiscoveredResource, DiscoveryRequest, LogEvent,
    LogQueryRequest, LogQueryResponse, PortError,
};
use p2a_schema::catalog::CapabilityMatrix;

use crate::cloud::capabilities::{aws_live_capabilities, ministack_capabilities};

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
            CloudTargetKind::AwsLive | CloudTargetKind::Mock => aws_live_capabilities(),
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
            if out.resources.len() > request.max_resources {
                out.resources.truncate(request.max_resources);
                out.truncated_at_limit = true;
            }
            Ok(out)
        })
    }
}

/// Offline mock cloud logs adapter returning bounded log lines (including test secrets for redaction tests).
#[derive(Debug, Clone)]
pub struct MockCloudLogsAdapter {
    target_kind: CloudTargetKind,
    enabled: bool,
    events: Vec<LogEvent>,
}

impl MockCloudLogsAdapter {
    pub fn sample(target_kind: CloudTargetKind, enabled: bool) -> Self {
        Self {
            target_kind,
            enabled,
            events: vec![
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
        }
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
            let mut events = self.events.clone();
            let truncated = events.len() > request.max_events;
            events.truncate(request.max_events);
            Ok(LogQueryResponse {
                target_kind: self.target_kind,
                region: request.region,
                log_group: request.log_group,
                events,
                truncated,
                redactions_applied: 0,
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
            resource_id: "ec2-app-1".to_string(),
            arn: Some(format!(
                "arn:aws:ec2:{region}:123456789012:instance/i-01234567"
            )),
            resource_kind: "ec2".to_string(),
            catalog_entry_id: Some("service:compute:amazon-ec2".to_string()),
            name: "App Server".to_string(),
            region: region.to_string(),
            vpc_id: Some("vpc-01".to_string()),
            subnet_id: Some("subnet-priv-a".to_string()),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
        DiscoveredResource {
            resource_id: "s3-assets".to_string(),
            arn: Some("arn:aws:s3:::prod-assets-bucket".to_string()),
            resource_kind: "s3".to_string(),
            catalog_entry_id: Some("service:storage:amazon-simple-storage-service".to_string()),
            name: "Assets Bucket".to_string(),
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
        DiscoveredResource {
            resource_id: "lambda-ingest".to_string(),
            arn: Some(format!(
                "arn:aws:lambda:{region}:123456789012:function:ingest"
            )),
            resource_kind: "lambda".to_string(),
            catalog_entry_id: Some("service:compute:aws-lambda".to_string()),
            name: "Ingest Lambda".to_string(),
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        },
    ];

    if target != CloudTargetKind::MiniStack {
        resources.push(DiscoveredResource {
            resource_id: "rds-primary".to_string(),
            arn: Some(format!("arn:aws:rds:{region}:123456789012:db:primary")),
            resource_kind: "rds".to_string(),
            catalog_entry_id: Some("service:databases:amazon-rds".to_string()),
            name: "Primary RDS".to_string(),
            region: region.to_string(),
            vpc_id: Some("vpc-01".to_string()),
            subnet_id: Some("subnet-priv-a".to_string()),
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        });
    }
    resources
}

fn sample_graph(target: CloudTargetKind, region: &str) -> DiscoveredGraph {
    let mut resources = sample_network_resources(region);
    resources.extend(sample_workload_resources(target, region));

    DiscoveredGraph {
        scan_id: format!("scan_{}_{region}", target.as_str()),
        target_kind: target,
        region: region.to_string(),
        account_alias: Some("demo-account".to_string()),
        scanned_at_epoch_secs: 1_700_000_000,
        resources,
        relations: vec![
            DiscoveredRelation {
                from_resource_id: "lambda-ingest".to_string(),
                to_resource_id: "s3-assets".to_string(),
                label: Some("PutObject".to_string()),
                protocol: Some("HTTPS".to_string()),
            },
            DiscoveredRelation {
                from_resource_id: "ec2-app-1".to_string(),
                to_resource_id: "rds-primary".to_string(),
                label: Some("SQL".to_string()),
                protocol: Some("TCP/5432".to_string()),
            },
        ],
        partial_failures: Vec::new(),
        truncated_at_limit: false,
    }
}
