//! Wave S0 acceptance tests for `p2a-adapters`:
//! - `MockCloudLogsAdapter` (`enabled`, `Redactor`, `filter_pattern`, `MAX_LOG_EVENTS`, `MAX_LOG_BYTES`)
//! - `MockCloudDiscoveryAdapter` & `sample_ministack` (no unsupported kinds, no dangling edges, service filter & clamping)
//! - Honest `aws_live_capabilities()` & `mock_capabilities()`
//! - `SandboxedIacCliValidator` honoring & clamping `request.timeout_secs`

use std::collections::BTreeSet;
use std::error::Error;
use std::time::Duration;

use p2a_adapters::cloud::{aws_live_capabilities, ministack_capabilities, mock_capabilities};
use p2a_adapters::{MockCloudDiscoveryAdapter, MockCloudLogsAdapter, SandboxedIacCliValidator};
use p2a_ports::{
    CloudDiscoveryPort, CloudLogsPort, CloudTargetKind, DiscoveryRequest, LogEvent,
    LogQueryRequest, NeverCancelled, PortErrorCategory, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES,
    MAX_LOG_EVENTS,
};

#[tokio::test]
async fn mock_logs_redacts_secrets_and_honors_enabled_and_limits() -> Result<(), Box<dyn Error>> {
    // 1. Disabled logs adapter returns NotSupported.
    let disabled = MockCloudLogsAdapter::sample(CloudTargetKind::Mock, false);
    assert!(!disabled.can_read_logs());
    let disabled_err = disabled
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: None,
                max_events: 10,
            },
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected NotSupported when mock logs disabled")?;
    assert_eq!(disabled_err.category, PortErrorCategory::NotSupported);

    // 2. Enabled sample adapter redacts AKIA & JWT directly without caller redaction.
    let enabled = MockCloudLogsAdapter::sample(CloudTargetKind::AwsLive, true);
    assert!(enabled.can_read_logs());
    let resp = enabled
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: None,
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(resp.events.len(), 2);
    assert!(
        resp.redactions_applied >= 2,
        "expected >= 2 redactions, got {}",
        resp.redactions_applied
    );
    for ev in &resp.events {
        assert!(!ev.message.contains("AKIA"));
        assert!(!ev.message.contains("eyJ"));
    }

    // 3. filter_pattern filters events cleanly after redaction.
    let filtered = enabled
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: Some("WARN".to_string()),
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(filtered.events.len(), 1);
    assert!(filtered.events[0].message.contains("WARN"));
    assert!(!filtered.events[0].message.contains("eyJ"));

    // 4. Clamps MAX_LOG_EVENTS even when caller asks for more.
    let many_events: Vec<LogEvent> = (0..(MAX_LOG_EVENTS + 25))
        .map(|idx| LogEvent {
            timestamp_ms: 1_700_000_000_000 + idx as u64,
            stream_name: "stream".to_string(),
            message: format!("event-{idx}"),
        })
        .collect();
    let many_adapter = MockCloudLogsAdapter::with_events(CloudTargetKind::Mock, true, many_events);
    let capped_events = many_adapter
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: None,
                max_events: MAX_LOG_EVENTS + 50,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(capped_events.events.len(), MAX_LOG_EVENTS);
    assert!(capped_events.truncated);

    // 5. Clamps MAX_LOG_BYTES strictly.
    let huge_chunk = "x".repeat(MAX_LOG_BYTES / 2 + 1024);
    let byte_events = vec![
        LogEvent {
            timestamp_ms: 1,
            stream_name: "s1".to_string(),
            message: huge_chunk.clone(),
        },
        LogEvent {
            timestamp_ms: 2,
            stream_name: "s2".to_string(),
            message: huge_chunk,
        },
    ];
    let byte_adapter = MockCloudLogsAdapter::with_events(CloudTargetKind::Mock, true, byte_events);
    let capped_bytes = byte_adapter
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/api".to_string(),
                filter_pattern: None,
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(capped_bytes.events.len(), 1);
    assert!(capped_bytes.truncated);
    let total_bytes: usize = capped_bytes.events.iter().map(|e| e.message.len()).sum();
    assert!(total_bytes <= MAX_LOG_BYTES);
    Ok(())
}

#[tokio::test]
async fn sample_ministack_contains_no_dangling_edges_or_unsupported_kinds(
) -> Result<(), Box<dyn Error>> {
    let mini = MockCloudDiscoveryAdapter::sample_ministack("us-east-1");
    let mini_caps = ministack_capabilities();
    assert_eq!(mini.capabilities(), mini_caps);

    let full = mini
        .discover(DiscoveryRequest::default(), &NeverCancelled)
        .await?;
    let resource_ids: BTreeSet<&str> = full
        .resources
        .iter()
        .map(|r| r.resource_id.as_str())
        .collect();
    assert!(!resource_ids.is_empty());
    for res in &full.resources {
        assert!(
            mini_caps
                .get(&res.resource_kind)
                .is_some_and(|c| c.can_discover),
            "sample_ministack emitted unsupported resource_kind '{}'",
            res.resource_kind
        );
    }
    for rel in &full.relations {
        assert!(
            resource_ids.contains(rel.from_resource_id.as_str()),
            "dangling relation source '{}'",
            rel.from_resource_id
        );
        assert!(
            resource_ids.contains(rel.to_resource_id.as_str()),
            "dangling relation target '{}'",
            rel.to_resource_id
        );
    }

    // Service filtering works & prunes dangling relations cleanly.
    let s3_only = mini
        .discover(
            DiscoveryRequest {
                region: "us-west-2".to_string(),
                requested_services: vec!["s3".to_string()],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(s3_only.region, "us-west-2");
    assert_eq!(s3_only.resources.len(), 1);
    assert_eq!(s3_only.resources[0].resource_kind, "s3");
    assert!(s3_only.relations.is_empty());

    // max_resources clamps to MAX_DISCOVERED_RESOURCES and truncates smaller counts.
    let aws_sample = MockCloudDiscoveryAdapter::sample_aws("us-east-1");
    let clamped_small = aws_sample
        .discover(
            DiscoveryRequest {
                max_resources: 2,
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(clamped_small.resources.len(), 2);
    assert!(clamped_small.truncated_at_limit);

    let clamped_huge = aws_sample
        .discover(
            DiscoveryRequest {
                max_resources: MAX_DISCOVERED_RESOURCES + 500,
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await?;
    assert!(!clamped_huge.truncated_at_limit);
    Ok(())
}

#[test]
fn mock_and_aws_live_capabilities_are_honest() {
    let mock_caps = mock_capabilities();
    assert_eq!(
        mock_caps.keys().cloned().collect::<Vec<_>>(),
        vec!["ec2", "lambda", "rds", "s3", "subnet", "vpc"]
    );
    for mat in mock_caps.values() {
        assert!(mat.can_discover);
        assert!(!mat.can_price);
        assert!(!mat.can_deploy);
        assert!(!mat.can_destroy);
    }

    let aws_caps = aws_live_capabilities();
    for svc in ["aurora", "neptune", "fargate"] {
        assert!(aws_caps.get(svc).is_some_and(|c| c.can_discover));
    }
    let mini_caps = ministack_capabilities();
    for svc in ["ec2", "sns"] {
        assert!(mini_caps.get(svc).is_some_and(|c| c.can_discover));
    }
    for non_priced in ["vpc", "subnet", "igw"] {
        let mat = aws_caps.get(non_priced).unwrap_or_else(|| unreachable!());
        assert!(mat.can_discover);
        assert!(!mat.can_price);
    }
    assert!(aws_caps
        .get("nat_gateway")
        .is_some_and(|c| c.can_discover && c.can_price));
    assert!(aws_caps.get("waf").is_some_and(|c| c.can_discover));
    assert!(!aws_caps.contains_key("wafv2"));
}

#[test]
fn iac_sandbox_honors_and_clamps_request_timeout_secs() -> Result<(), Box<dyn Error>> {
    let fake_tf = std::env::temp_dir()
        .join("p2a_nonexistent_iac_cli_bin_dir")
        .join("terraform");
    let validator = SandboxedIacCliValidator::new(&fake_tf)?.with_timeout(Duration::from_secs(12));

    // Smaller request timeout is honored.
    assert_eq!(validator.effective_timeout(3), Duration::from_secs(3));
    // Larger request timeout is clamped to policy max timeout (12s).
    assert_eq!(validator.effective_timeout(120), Duration::from_secs(12));
    // Zero request timeout uses policy default (12s).
    assert_eq!(validator.effective_timeout(0), Duration::from_secs(12));
    Ok(())
}
