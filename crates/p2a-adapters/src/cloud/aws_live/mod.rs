//! Read-only AWS Live Discovery, CloudWatch Logs, and Online Pricing adapters (`T4.1` & `T4.2`).
//!
//! Gated strictly behind `#[cfg(feature = "aws-live")]` (`default = []`) so pure core crates
//! and default local builds never pull cloud HTTP/SDK code.
//!
//! Safety & resilience invariants (`AGENTS.md` §8, §12, §15, `P1-6`, `P1-7`, `P2-2`):
//! - Strictly Read-Only API calls (`Describe*`, `List*`, `FilterLogEvents`, `GetProducts`).
//! - Pooled `reqwest::Client` stored per adapter (redirects disabled, bounded timeouts).
//! - DNS-aware SSRF enforcement via `OutboundNetPolicy` from `p2a-security`.
//! - Streaming response byte cap (`MAX_HTTP_BODY_BYTES`) on Discovery, Logs, and Pricing.
//! - RFC-3986 / SigV4 percent-encoding of `NextToken` pagination cursors.
//! - Open/Closed [`AwsResourceDiscoverer`] dispatch with zero silently dropped actions.
//! - Consistent HTTP status classification + mandatory `Redactor` on all transport/body errors.
//! - Blocking credential file I/O offloaded via `tokio::task::spawn_blocking`.

mod actions;
mod client;
mod cursors;
mod discovery;
mod discovery_extract;
mod extract_extended;
mod extract_network;
mod extract_services;
mod family_extended;
mod family_network;
mod family_services;
mod governance;
mod logs;
mod pricing;
mod transport;
mod wire;
mod xml;

pub use client::{
    aws_percent_encode, classify_aws_http_status, AwsLiveConfig, MAX_HTTP_BODY_BYTES,
};
pub use discovery::{AwsLiveDiscoveryAdapter, DISCOVERY_IAM_ACTIONS};
pub use governance::AwsLiveGovernanceAdapter;
pub use logs::AwsLiveLogsAdapter;
pub use pricing::{
    build_get_products_payload, parse_get_products_candidate, parse_get_products_hourly_usd,
    AwsOnlinePricingAdapter, ParsedQuoteCandidate, ServicePricingQuerySpec, ALL_SPECS,
    MAX_GET_PRODUCTS_PAGES, MAX_GET_PRODUCTS_RESULTS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::aws_sigv4::AwsCredentials;
    use p2a_ports::{
        CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, DiscoveryRequest, LogQueryRequest,
        NeverCancelled, PortErrorCategory, PriceQuoteRequest, SecretString,
    };
    use p2a_security::OutboundNetPolicy;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_creds() -> AwsCredentials {
        AwsCredentials {
            access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            session_token: None,
        }
    }

    #[test]
    fn discovery_iam_actions_cover_all_discovery_action_variants_without_duplicates() {
        let mut expected = std::collections::BTreeSet::new();
        for discoverer in actions::AwsDiscovererRegistry::default_registry().all() {
            for &iam in discoverer.iam_actions() {
                assert!(expected.insert(iam));
            }
        }
        expected.insert("logs:FilterLogEvents");
        expected.insert("pricing:GetProducts");
        let actual: std::collections::BTreeSet<&str> =
            DISCOVERY_IAM_ACTIONS.iter().copied().collect();
        assert_eq!(actual.len(), DISCOVERY_IAM_ACTIONS.len());
        assert_eq!(actual, expected);
    }

    #[test]
    fn xml_parser_preserves_single_element_lists_and_rejects_xxe_and_deep_nesting() {
        let xxe = b"<?xml version=\"1.0\"?><!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><DescribeVpcsResponse/>";
        assert!(xml::parse_aws_xml(xxe).is_err());

        let deep = format!("{}<leaf/>{}", "<a>".repeat(35), "</a>".repeat(35));
        assert!(xml::parse_aws_xml(deep.as_bytes()).is_err());

        let one_item = br#"<DescribeVpcsResponse><vpcSet><item><vpcId>vpc-1</vpcId><tagSet><item><key>Name</key><value>A &amp; B</value></item></tagSet></item></vpcSet></DescribeVpcsResponse>"#;
        let parsed = xml::parse_aws_xml(one_item)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let vpcs = parsed["DescribeVpcsResponse"]["vpcSet"]["item"]
            .as_array()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(vpcs.len(), 1);
        assert_eq!(vpcs[0]["tagSet"]["item"][0]["value"], "A & B");
    }

    #[test]
    fn aws_live_percent_encoding_ssrf_and_status_classification_unit_checks() {
        assert_eq!(
            aws_percent_encode("tok+1/2=3&Action=Evil~._-"),
            "tok%2B1%2F2%3D3%26Action%3DEvil~._-"
        );

        let e401 = classify_aws_http_status("ec2", "DescribeVpcs", 401, b"AKIAIOSFODNN7EXAMPLE");
        assert_eq!(e401.category, PortErrorCategory::Auth);
        assert!(!e401.is_retryable());
        assert!(!e401.message.contains("AKIAIOSFODNN7EXAMPLE"));

        let e429 = classify_aws_http_status(
            "s3",
            "ListBuckets",
            429,
            b"throttled x-amz-security-token: FwoSecretToken AWS_SESSION_TOKEN=SecretTok",
        );
        assert_eq!(e429.category, PortErrorCategory::RateLimited);
        assert!(e429.is_retryable());
        assert!(!e429.message.contains("FwoSecretToken"));
        assert!(!e429.message.contains("SecretTok"));

        let e400_throttle = classify_aws_http_status(
            "ec2",
            "DescribeInstances",
            400,
            b"<Error><Code>RequestLimitExceeded</Code></Error>",
        );
        assert_eq!(e400_throttle.category, PortErrorCategory::RateLimited);
        assert!(e400_throttle.is_retryable());

        let e503 = classify_aws_http_status("logs", "FilterLogEvents", 503, b"unavailable");
        assert_eq!(e503.category, PortErrorCategory::Network);
        assert!(e503.is_retryable());

        let e400 = classify_aws_http_status("pricing", "GetProducts", 400, b"bad filter");
        assert_eq!(e400.category, PortErrorCategory::InvalidResponse);
        assert!(!e400.is_retryable());

        for bad in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:47831",
            "http://10.0.0.1:4566",
            "https://evil.example.com/",
        ] {
            let cfg = AwsLiveConfig::new("us-east-1", None).with_endpoint_override(bad);
            assert!(cfg.validate_endpoint_override().is_err());
        }
    }

    #[tokio::test]
    async fn aws_live_streaming_cap_and_url_encoded_next_token_wire_unit_check() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or_default();
                    let target = first.split_whitespace().nth(1).unwrap_or("/");
                    let (ctype, body) = if target.contains("Action=DescribeSubnets") {
                        assert!(target.contains("Version=2016-11-15"));
                        if target.contains("NextToken=p%2B2%2Fa%3Db&Version=2016-11-15") {
                            (
                                "text/xml",
                                "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-2</subnetId><vpcId>vpc-1</vpcId></item></subnetSet></DescribeSubnetsResponse>".to_string(),
                            )
                        } else {
                            (
                                "text/xml",
                                "<DescribeSubnetsResponse><subnetSet><item><subnetId>subnet-1</subnetId><vpcId>vpc-1</vpcId></item></subnetSet><nextToken>p+2/a=b</nextToken></DescribeSubnetsResponse>".to_string(),
                            )
                        }
                    } else if target.starts_with("/aws/logs") || target.starts_with("/aws/pricing")
                    {
                        (
                            "application/json",
                            format!(r#"{{"huge":"{}"}}"#, "x".repeat(2048)),
                        )
                    } else {
                        ("text/xml", "<DescribeEmptyResponse/>".to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let cfg = AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(format!("http://{addr}"))
            .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
            .with_max_body_bytes(256)
            .with_test_credentials(sample_creds());

        let disc = AwsLiveDiscoveryAdapter::new(cfg.clone())
            .discover(
                DiscoveryRequest {
                    region: "us-east-1".to_string(),
                    requested_services: vec!["ec2".to_string()],
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(disc.resources.iter().any(|r| r.resource_id == "subnet-1"));
        assert!(disc.resources.iter().any(|r| r.resource_id == "subnet-2"));

        let logs_err = AwsLiveLogsAdapter::new(cfg.clone())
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

        let price_err = AwsOnlinePricingAdapter::new(cfg)
            .quote_service(
                PriceQuoteRequest {
                    region: "us-east-1".to_string(),
                    service_code: "AmazonEC2".to_string(),
                    instance_type_hint: None,
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await
            .err()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(price_err.category, PortErrorCategory::SizeLimit);
    }
}
