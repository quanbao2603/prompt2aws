//! Automated Offline DoD tests for Phase 7 (`phase-7` §4.1 — zero AWS credentials required!).

use p2a_adapters::{MiniStackDiscoveryAdapter, MockCloudDiscoveryAdapter, MockCloudLogsAdapter};
use p2a_application::CloudDiscoveryService;
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    CloudTargetKind, DiscoveryRequest, LogQueryRequest, NeverCancelled, PortErrorCategory,
};
use p2a_schema::layout::NodeLayoutOverride;
use p2a_schema::ContainerKind;

#[tokio::test]
async fn phase7_offline_discovery_maps_4_levels_preserves_pins_enforces_ministack_capabilities_and_redacts_logs(
) {
    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svc = CloudDiscoveryService::new(&registry);

    // 1. Live-like AWS mock discovers 4-level hierarchy: AwsCloud -> Region -> VPC -> Public/Private Subnets -> Nodes.
    let aws_mock = MockCloudDiscoveryAdapter::sample_aws("us-east-1");
    let preview = svc
        .discover_preview(
            &aws_mock,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["vpc".into(), "ec2".into(), "rds".into(), "s3".into()],
                ..Default::default()
            },
            None,
            "discovered_prod",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(preview.requires_approval);
    assert!(!preview.validation.has_errors());
    assert!(preview.layout_preview.is_some());
    let page = &preview.proposed_document.pages[0];
    assert!(page
        .topology
        .containers
        .iter()
        .any(|c| c.kind == ContainerKind::AwsCloud));
    assert!(page
        .topology
        .containers
        .iter()
        .any(|c| c.kind == ContainerKind::Region));
    assert!(page
        .topology
        .containers
        .iter()
        .any(|c| c.kind == ContainerKind::Vpc));
    assert!(page
        .topology
        .containers
        .iter()
        .any(|c| c.kind == ContainerKind::PublicSubnet));
    assert!(page
        .topology
        .containers
        .iter()
        .any(|c| c.kind == ContainerKind::PrivateSubnet));
    assert!(page.topology.nodes.iter().any(|n| n.aws_ref.is_some()));

    // 2. Re-discover merge preserves user-pinned layout_overrides bit-for-bit and never auto-deletes!
    let mut existing = preview.proposed_document.clone();
    let pinned_id = existing.pages[0].topology.nodes[0].id.clone();
    let pin = NodeLayoutOverride {
        x: Some(512.0),
        y: Some(224.0),
        pinned: true,
        ..Default::default()
    };
    existing.pages[0]
        .layout_overrides
        .nodes
        .insert(pinned_id.clone(), pin.clone());

    let merged_preview = svc
        .discover_preview(
            &aws_mock,
            DiscoveryRequest::default(),
            Some(&existing),
            "discovered_prod",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        merged_preview.proposed_document.pages[0]
            .layout_overrides
            .nodes
            .get(&pinned_id),
        Some(&pin)
    );
    assert!(merged_preview.merge_summary.preserved_pinned_overrides >= 1);

    // 3. MiniStack capability matrix honestly rejects unsupported services (e.g. cloudfront / neptune).
    let mini_mock = MockCloudDiscoveryAdapter::sample_ministack("us-east-1");
    let unsupported_err = svc
        .discover_preview(
            &mini_mock,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["cloudfront".to_string()],
                ..Default::default()
            },
            None,
            "mini_fail",
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(unsupported_err
        .to_string()
        .contains("UnsupportedCapability"));

    // 4. MiniStack adapter blocks SSRF endpoints outside loopback.
    let ssrf_mini = MiniStackDiscoveryAdapter::new("http://169.254.169.254/latest/meta-data/");
    assert_eq!(
        ssrf_mini.validate_endpoint().err().map(|e| e.category),
        Some(PortErrorCategory::PolicyDenied)
    );
    let ok_mini = MiniStackDiscoveryAdapter::new("http://127.0.0.1:4566");
    assert!(ok_mini.validate_endpoint().is_ok());

    // 5. ReadCloudLogs redacts AKIA & JWT secrets before returning to caller.
    let logs_mock = MockCloudLogsAdapter::sample(CloudTargetKind::AwsLive, true);
    let logs = svc
        .read_logs(
            &logs_mock,
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: None,
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(logs.redactions_applied >= 2);
    for ev in &logs.events {
        assert!(!ev.message.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!ev.message.contains("eyJhbGciOi"));
    }
}

#[tokio::test]
async fn cloud_discovery_handles_throttling_access_denied_and_partial_failures() {
    use p2a_ports::{
        port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, DiscoveredGraph,
        PortError,
    };
    use p2a_schema::catalog::CapabilityMatrix;

    struct FaultyDiscoveryAdapter {
        mode: &'static str,
    }

    impl CloudDiscoveryPort for FaultyDiscoveryAdapter {
        fn provider_kind(&self) -> CloudTargetKind {
            CloudTargetKind::AwsLive
        }
        fn capabilities(&self) -> std::collections::BTreeMap<String, CapabilityMatrix> {
            p2a_adapters::aws_live_capabilities()
        }
        fn discover<'a>(
            &'a self,
            request: DiscoveryRequest,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
            let mode = self.mode;
            Box::pin(async move {
                match mode {
                    "throttle" => Err(PortError::new(
                        port_error_codes::RATE_LIMITED,
                        PortErrorCategory::RateLimited,
                        "ThrottlingException: Rate exceeded during DescribeInstances pagination",
                        true,
                    )),
                    "access_denied" => Err(PortError::policy_denied(
                        "AccessDenied: iam user lacks ec2:DescribeVpcs",
                    )),
                    _ => Ok(DiscoveredGraph {
                        scan_id: "scan-partial-1".to_string(),
                        target_kind: CloudTargetKind::AwsLive,
                        account_alias: Some("prod-123456789012".to_string()),
                        region: request.region,
                        scanned_at_epoch_secs: 1_700_000_000,
                        resources: Vec::new(),
                        relations: Vec::new(),
                        partial_failures: vec![
                            "partial failure: rds:DescribeDBInstances AccessDenied; continuing remaining services".to_string(),
                        ],
                        truncated_at_limit: false,
                    }),
                }
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svc = CloudDiscoveryService::new(&registry);

    // 1. Throttling MUST be classified as retryable!
    let throttle_err = svc
        .discover_preview(
            &FaultyDiscoveryAdapter { mode: "throttle" },
            DiscoveryRequest::default(),
            None,
            "throttled",
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(throttle_err.is_retryable());

    // 2. AccessDenied MUST be classified as non-retryable!
    let denied_err = svc
        .discover_preview(
            &FaultyDiscoveryAdapter {
                mode: "access_denied",
            },
            DiscoveryRequest::default(),
            None,
            "denied",
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(!denied_err.is_retryable());

    // 3. Partial failure surfaces failures transparently without losing provenance!
    let partial = svc
        .discover_preview(
            &FaultyDiscoveryAdapter { mode: "partial" },
            DiscoveryRequest::default(),
            None,
            "partial",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(partial.requires_approval);
    assert!(partial
        .partial_failures
        .iter()
        .any(|w| w.contains("partial failure")));
}
