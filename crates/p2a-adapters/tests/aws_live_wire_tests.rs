//! Offline loopback HTTP wire tests for `AwsLiveDiscoveryAdapter`, `AwsLiveLogsAdapter`,
//! and `AwsOnlinePricingAdapter` (`T4.3` Automated CI DoD — zero real AWS credentials required).

#![cfg(feature = "aws-live")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use p2a_adapters::cloud::aws_live::{aws_percent_encode, classify_aws_http_status};
use p2a_adapters::{
    AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveLogsAdapter,
    AwsOnlinePricingAdapter,
};
use p2a_application::{compare_pricing_reports, estimate_architecture_cost_offline};
use p2a_ports::{
    CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, DiscoveryRequest, LogQueryRequest,
    NeverCancelled, PortErrorCategory, PriceQuoteRequest, SecretString,
};
use p2a_schema::parse_yaml;
use p2a_security::OutboundNetPolicy;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn test_creds() -> AwsCredentials {
    AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    }
}

async fn spawn_mock_aws_wire_server() -> (String, u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let s3_attempts = Arc::new(AtomicUsize::new(0));
    let s3_attempts_clone = Arc::clone(&s3_attempts);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let s3_counter = Arc::clone(&s3_attempts_clone);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or_default();
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");

                let (status, body) = if target.contains("Action=DescribeVpcs") {
                    (
                        "200 OK",
                        json!({ "Vpcs": [{ "VpcId": "vpc-111", "Tags": [{ "Key": "Name", "Value": "Prod VPC" }] }] })
                            .to_string(),
                    )
                } else if target.contains("Action=DescribeRouteTables") {
                    (
                        "200 OK",
                        json!({
                            "RouteTables": [{
                                "Routes": [{ "DestinationCidrBlock": "0.0.0.0/0", "GatewayId": "igw-999" }],
                                "Associations": [{ "SubnetId": "subnet-pub" }]
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=DescribeSubnets") {
                    // Two-page pagination test with special characters in NextToken (proves RFC-3986 encoding)!
                    if target.contains("NextToken=page%2B2%2Fa%3Db%26raw") {
                        (
                            "200 OK",
                            json!({
                                "Subnets": [{
                                    "SubnetId": "subnet-priv",
                                    "VpcId": "vpc-111",
                                    "MapPublicIpOnLaunch": false,
                                    "Tags": [{ "Key": "Name", "Value": "Private Subnet A" }]
                                }]
                            })
                            .to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({
                                "Subnets": [{
                                    "SubnetId": "subnet-pub",
                                    "VpcId": "vpc-111",
                                    "MapPublicIpOnLaunch": false,
                                    "Tags": [{ "Key": "Name", "Value": "Public Subnet A" }]
                                }],
                                "NextToken": "page+2/a=b&raw"
                            })
                            .to_string(),
                        )
                    }
                } else if target.contains("Action=DescribeInstances") {
                    (
                        "200 OK",
                        json!({
                            "Instances": [{
                                "InstanceId": "i-app01",
                                "VpcId": "vpc-111",
                                "SubnetId": "subnet-priv",
                                "Tags": [{ "Key": "Name", "Value": "App EC2" }]
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=DescribeLoadBalancers") {
                    (
                        "200 OK",
                        json!({
                            "LoadBalancers": [{
                                "LoadBalancerArn": "arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/web/1",
                                "LoadBalancerName": "web-alb",
                                "VpcId": "vpc-111",
                                "AvailabilityZones": [{ "SubnetId": "subnet-pub" }]
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=DescribeTargetHealth") {
                    (
                        "200 OK",
                        json!({
                            "TargetHealthDescriptions": [{
                                "LoadBalancerArn": "arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/web/1",
                                "Target": { "Id": "i-app01" }
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=DescribeDBInstances") {
                    // Simulate AccessDeniedException on RDS to verify partial failure isolation!
                    (
                        "403 Forbidden",
                        json!({ "message": "AccessDenied" }).to_string(),
                    )
                } else if target.contains("Action=ListBuckets") {
                    // First attempt returns 429 ThrottlingException; retry succeeds!
                    let attempt = s3_counter.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        (
                            "429 Too Many Requests",
                            json!({ "message": "ThrottlingException" }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({ "Buckets": [{ "Name": "prod-data-bucket" }] }).to_string(),
                        )
                    }
                } else if target.contains("Action=ListFunctions") {
                    (
                        "200 OK",
                        json!({
                            "Functions": [{
                                "FunctionName": "order-worker",
                                "FunctionArn": "arn:aws:lambda:us-east-1:123:function:order-worker"
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=ListEventSourceMappings") {
                    (
                        "200 OK",
                        json!({
                            "EventSourceMappings": [{
                                "EventSourceArn": "https://sqs.us-east-1.amazonaws.com/123/orders",
                                "FunctionArn": "arn:aws:lambda:us-east-1:123:function:order-worker"
                            }]
                        })
                        .to_string(),
                    )
                } else if target.contains("Action=ListQueues") {
                    (
                        "200 OK",
                        json!({ "QueueUrls": ["https://sqs.us-east-1.amazonaws.com/123/orders"] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListServices") {
                    (
                        "200 OK",
                        json!({ "serviceArns": ["arn:aws:ecs:us-east-1:123:service/prod/api-svc"] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListTopics") {
                    (
                        "200 OK",
                        json!({ "Topics": [{ "TopicArn": "arn:aws:sns:us-east-1:123:alerts" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListDistributions") {
                    (
                        "200 OK",
                        json!({ "DistributionList": { "Items": [{ "Id": "E123ABC", "DomainName": "d123.cloudfront.net" }] } })
                            .to_string(),
                    )
                } else if target.contains("Action=GetApis") {
                    (
                        "200 OK",
                        json!({ "Items": [{ "ApiId": "api-gw-1", "Name": "public-http-api" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListUserPools") {
                    (
                        "200 OK",
                        json!({ "UserPools": [{ "Id": "us-east-1_pool99", "Name": "customers-pool" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListEventBuses") {
                    (
                        "200 OK",
                        json!({ "EventBuses": [{ "Name": "orders-bus", "Arn": "arn:aws:events:us-east-1:123:event-bus/orders-bus" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListStateMachines") {
                    (
                        "200 OK",
                        json!({ "stateMachines": [{ "stateMachineArn": "arn:aws:states:us-east-1:123:stateMachine:checkout", "name": "checkout-sm" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListGraphqlApis") {
                    (
                        "200 OK",
                        json!({ "graphqlApis": [{ "apiId": "appsync-1", "name": "orders-graphql", "arn": "arn:aws:appsync:us-east-1:123:apis/appsync-1" }] })
                            .to_string(),
                    )
                } else if target.starts_with("/aws/logs") {
                    (
                        "200 OK",
                        json!({
                            "events": [
                                {
                                    "timestamp": 1700000001000u64,
                                    "logStreamName": "app/1",
                                    "message": "Request ok with leaked key AKIAIOSFODNN7EXAMPLE and Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc1234567890"
                                }
                            ]
                        })
                        .to_string(),
                    )
                } else if target.starts_with("/aws/pricing") {
                    (
                        "200 OK",
                        json!({
                            "EffectiveDate": "2026-12-03",
                            "PriceList": [{ "hourly_usd": 0.05 }]
                        })
                        .to_string(),
                    )
                } else {
                    ("200 OK", "{}".to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), addr.port(), s3_attempts)
}

#[tokio::test]
async fn aws_live_wire_pagination_subnet_classification_edges_partial_failures_retry_logs_and_pricing(
) {
    let (base_url, port, s3_attempts) = spawn_mock_aws_wire_server().await;
    let cfg = AwsLiveConfig::new("us-east-1", Some("sandbox-ro".to_string()))
        .with_endpoint_override(&base_url)
        .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
        .with_test_credentials(test_creds());

    // 1. Full discovery scan over mock HTTP wire server
    let discovery = AwsLiveDiscoveryAdapter::new(cfg.clone());
    let graph = discovery
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Verify 2-page subnet pagination + RouteTable Public vs Private classification
    let pub_sub = graph
        .resources
        .iter()
        .find(|r| r.resource_id == "subnet-pub")
        .unwrap_or_else(|| unreachable!());
    let priv_sub = graph
        .resources
        .iter()
        .find(|r| r.resource_id == "subnet-priv")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(pub_sub.is_public_subnet, Some(true));
    assert_eq!(priv_sub.is_public_subnet, Some(false));

    // Verify ELBv2 TargetHealth & Lambda EventSourceMapping edge inference
    assert!(graph
        .relations
        .iter()
        .any(|e| e.from_resource_id.contains("web/1") && e.to_resource_id == "i-app01"));
    assert!(graph.relations.iter().any(
        |e| e.from_resource_id.contains("orders") && e.to_resource_id.contains("order-worker")
    ));

    // Verify AccessDenied on RDS became partial_failure without aborting S3/Lambda/SQS
    assert!(graph
        .partial_failures
        .iter()
        .any(|msg| msg.contains("AccessDenied") && msg.contains("rds")));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "s3:prod-data-bucket"));
    // Verify 429 ThrottlingException on S3 triggered retry (>= 2 attempts)
    assert!(s3_attempts.load(Ordering::SeqCst) >= 2);

    // Verify previously-dropped actions (ECS, SNS, CloudFront) now produce explicit resources!
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "ecs" && r.name == "api-svc"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "sns" && r.name == "alerts"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "cloudfront" && r.resource_id == "cf:E123ABC"));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "apigateway"
            && r.resource_id == "apigw:api-gw-1"
            && r.catalog_entry_id.as_deref()
                == Some("service:networking-content-delivery:amazon-api-gateway")
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "cognito"
            && r.resource_id == "cognito:us-east-1_pool99"
            && r.catalog_entry_id.as_deref() == Some("service:security-identity:amazon-cognito")
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "eventbridge"
            && r.name == "orders-bus"
            && r.catalog_entry_id.as_deref()
                == Some("service:application-integration:amazon-eventbridge")
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "stepfunctions"
            && r.name == "checkout-sm"
            && r.catalog_entry_id.as_deref()
                == Some("service:application-integration:aws-step-functions")
    }));
    assert!(graph.resources.iter().any(|r| {
        r.resource_kind == "appsync"
            && r.name == "orders-graphql"
            && r.catalog_entry_id.as_deref() == Some("service:application-integration:aws-appsync")
    }));

    // Verify capabilities + filtered discovery for all 5 extended services via CloudDiscoveryService
    let caps = p2a_adapters::aws_live_capabilities();
    for svc_key in [
        "apigateway",
        "cognito",
        "eventbridge",
        "stepfunctions",
        "appsync",
    ] {
        assert!(
            caps.get(svc_key).is_some_and(|c| c.can_discover),
            "aws_live_capabilities must set can_discover=true for '{svc_key}'"
        );
    }
    let catalog = p2a_catalog::CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let app_svc = p2a_application::CloudDiscoveryService::new(&catalog);
    let ext_preview = app_svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec![
                    "apigateway".to_string(),
                    "cognito".to_string(),
                    "eventbridge".to_string(),
                    "stepfunctions".to_string(),
                    "appsync".to_string(),
                ],
                ..Default::default()
            },
            None,
            "aws_ext_doc",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(ext_preview.unknown_resource_ids.is_empty());
    assert_eq!(
        ext_preview.proposed_document.pages[0].topology.nodes.len(),
        5
    );

    // 2. Verify max_resources truncation ceiling
    let truncated = discovery
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                max_resources: 2,
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(truncated.truncated_at_limit);
    assert_eq!(truncated.resources.len(), 2);

    // 3. Verify AwsLiveLogsAdapter redacts leaked AWS keys & Bearer tokens
    let logs = AwsLiveLogsAdapter::new(cfg.clone());
    let log_res = logs
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/ecs/prod".to_string(),
                filter_pattern: None,
                max_events: 50,
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(log_res.events.len(), 1);
    assert!(log_res.redactions_applied >= 2);
    assert!(!log_res.events[0].message.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!log_res.events[0].message.contains("eyJhbGci"));

    // 4. Verify AwsOnlinePricingAdapter + compare_pricing_reports discrepancy report
    let pricing = AwsOnlinePricingAdapter::new(cfg);
    let quote = pricing
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonEC2".to_string(),
                instance_type_hint: Some("t3.medium".to_string()),
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!())
        .unwrap_or_else(|| unreachable!());
    assert!((quote.monthly_usd_est - 36.5).abs() < 0.01);

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let offline = estimate_architecture_cost_offline(&doc, Some("us-east-1"))
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut online_sim = offline.clone();
    online_sim.price_source = quote.source;
    online_sim.total_monthly_usd_est += quote.monthly_usd_est;
    let delta = compare_pricing_reports(&offline, &online_sim);
    assert!((delta.delta_monthly_usd_est - 36.5).abs() < 0.01);
}

#[tokio::test]
async fn aws_live_blocks_ssrf_redirects_and_rediscovery_preserves_user_pins() {
    // 1. SSRF endpoint override targeting AWS IMDS metadata IP or unallowlisted loopback MUST be blocked.
    for hostile in [
        "http://169.254.169.254/latest/meta-data/",
        "https://169.254.169.254/",
        "http://10.0.0.5:4566",
        "http://127.0.0.1:47831",
        "http://127.0.0.1.evil.com:4566",
        "http://user:pass@127.0.0.1:4566",
    ] {
        let cfg = AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(hostile)
            .with_test_credentials(test_creds());
        assert!(
            cfg.validate_endpoint_override().is_err(),
            "SSRF endpoint '{hostile}' must be rejected"
        );
    }

    // 2. HTTP 302 redirect from loopback endpoint MUST NOT be followed (`redirect::Policy::none()`).
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    let redir_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_test_credentials(test_creds());
    let redir_adapter = AwsLiveDiscoveryAdapter::new(redir_cfg);
    let redir_graph = redir_adapter
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(
        redir_graph.resources.is_empty(),
        "302 redirects must never be followed to discover resources"
    );

    // 3. Re-discovery merge preserves user-pinned layout_overrides cleanly.
    let (base_url, port, _) = spawn_mock_aws_wire_server().await;
    let cfg = AwsLiveConfig::new("us-east-1", Some("sandbox-ro".to_string()))
        .with_endpoint_override(&base_url)
        .with_net_policy(OutboundNetPolicy::for_loopback_test(port))
        .with_test_credentials(test_creds());
    let discovery = AwsLiveDiscoveryAdapter::new(cfg);
    let catalog = p2a_catalog::CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svc = p2a_application::CloudDiscoveryService::new(&catalog);

    let first = svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            None,
            "cli-user",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut existing = first.proposed_document;
    let pinned_node_id = existing.pages[0].topology.nodes[0].id.clone();
    existing.pages[0].layout_overrides.nodes.insert(
        pinned_node_id.clone(),
        p2a_schema::layout::NodeLayoutOverride {
            x: Some(512.0),
            y: Some(256.0),
            pinned: true,
            ..Default::default()
        },
    );

    let second = svc
        .discover_preview(
            &discovery,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            Some(&existing),
            "cli-user",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let preserved = second.proposed_document.pages[0]
        .layout_overrides
        .nodes
        .get(&pinned_node_id)
        .unwrap_or_else(|| unreachable!());
    assert!(preserved.pinned);
    assert_eq!(preserved.x, Some(512.0));
    assert_eq!(preserved.y, Some(256.0));
}

#[tokio::test]
async fn aws_live_enforces_streaming_byte_caps_url_encoding_and_http_error_classification() {
    // 1. RFC-3986 percent-encoding of NextToken cursors.
    assert_eq!(
        aws_percent_encode("tok+1/2=3&Action=Evil~._-"),
        "tok%2B1%2F2%3D3%26Action%3DEvil~._-"
    );

    // 2. HTTP status classification separates Auth (401/403 non-retryable), RateLimited (429 retryable),
    // Unavailable (5xx retryable), InvalidInput (other 4xx non-retryable), and redacts secrets.
    let e403 = classify_aws_http_status("logs", "FilterLogEvents", 403, b"AKIAIOSFODNN7EXAMPLE");
    assert_eq!(e403.category, PortErrorCategory::Auth);
    assert!(!e403.is_retryable());
    assert!(!e403.message.contains("AKIAIOSFODNN7EXAMPLE"));

    let e429 = classify_aws_http_status("pricing", "GetProducts", 429, b"slow down");
    assert_eq!(e429.category, PortErrorCategory::RateLimited);
    assert!(e429.is_retryable());

    let e503 = classify_aws_http_status("logs", "FilterLogEvents", 503, b"unavailable");
    assert_eq!(e503.category, PortErrorCategory::Network);
    assert!(e503.is_retryable());

    let e400 = classify_aws_http_status("pricing", "GetProducts", 400, b"bad filter");
    assert_eq!(e400.category, PortErrorCategory::InvalidResponse);
    assert!(!e400.is_retryable());

    // 3. Streaming byte cap aborts oversized responses on Discovery, Logs, AND Pricing without unbounded buffering.
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let huge = format!("{{\"payload\":\"{}\"}}", "x".repeat(4096));
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    huge.len(),
                    huge
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let capped_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
        .with_max_body_bytes(256)
        .with_test_credentials(test_creds());

    let disc_err = AwsLiveDiscoveryAdapter::new(capped_cfg.clone())
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["ec2".to_string()],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(disc_err.category, PortErrorCategory::SizeLimit);

    let logs_err = AwsLiveLogsAdapter::new(capped_cfg.clone())
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/test".to_string(),
                filter_pattern: None,
                max_events: 10,
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(logs_err.category, PortErrorCategory::SizeLimit);

    let price_err = AwsOnlinePricingAdapter::new(capped_cfg)
        .quote_service(
            PriceQuoteRequest {
                region: "us-east-1".to_string(),
                service_code: "AmazonEC2".to_string(),
                instance_type_hint: None,
            },
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(price_err.category, PortErrorCategory::SizeLimit);
}
