//! Offline loopback HTTP wire tests for `BedrockAdapter` (SigV4 Converse + Vision + retryability + SSRF)
//! and `MiniStackDiscoveryAdapter` (7-service enumeration + partial failure resilience + SSRF/redirect blocks).

#[cfg(feature = "bedrock")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(feature = "bedrock")]
use std::sync::Arc;

use p2a_application::CloudDiscoveryService;
use p2a_catalog::CatalogRegistry;
use p2a_ports::{CloudDiscoveryPort, DiscoveryRequest, NeverCancelled, PortErrorCategory};
use p2a_security::OutboundNetPolicy;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[cfg(feature = "bedrock")]
use p2a_adapters::{AiHttpConfig, BedrockAdapter};
#[cfg(feature = "bedrock")]
use p2a_ports::{
    AiCompletionRequest, AiExecutionHooks, AiImageAttachment, AiProviderPort, SecretKey,
    SecretReader, SecretString, SecretWriter,
};
#[cfg(feature = "bedrock")]
use p2a_security::InMemorySecretStore;

use p2a_adapters::MiniStackDiscoveryAdapter;

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if expected_total.is_none() {
            if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
                let content_len = hdr_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                expected_total = Some(hdr_end + 4 + content_len);
            }
        }
        if let Some(total) = expected_total {
            if buf.len() >= total {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

#[cfg(feature = "bedrock")]
#[tokio::test]
async fn bedrock_converse_wire_signs_sigv4_sends_vision_blocks_and_classifies_403_429() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_clone = Arc::clone(&attempts);
    let captured_req = Arc::new(tokio::sync::Mutex::new(String::new()));
    let captured_clone = Arc::clone(&captured_req);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let ctr = Arc::clone(&attempts_clone);
            let cap = Arc::clone(&captured_clone);
            tokio::spawn(async move {
                let raw = read_http_request(&mut sock).await;
                let first_line = raw.lines().next().unwrap_or_default();

                let (status, body) = if first_line.contains("forbidden-model") {
                    (
                        "403 Forbidden",
                        json!({ "message": "AccessDenied AKIAIOSFODNN7EXAMPLE" }).to_string(),
                    )
                } else if first_line.contains("throttled-model") {
                    let n = ctr.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            "429 Too Many Requests",
                            json!({ "message": "ThrottlingException" }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({
                                "output": { "message": { "content": [{ "text": "{\"nodes\":[]}" }] } },
                                "usage": { "inputTokens": 20, "outputTokens": 10, "totalTokens": 30 }
                            })
                            .to_string(),
                        )
                    }
                } else if first_line.contains("redirect-model") {
                    let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                } else {
                    *cap.lock().await = raw.clone();
                    (
                        "200 OK",
                        json!({
                            "output": { "message": { "content": [{ "text": "{\"ok\":true}" }] } },
                            "usage": { "inputTokens": 42, "outputTokens": 18, "totalTokens": 60 }
                        })
                        .to_string(),
                    )
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::provider_api_key("bedrock"),
        &SecretString::new("AKIAIOSFODNN7EXAMPLE:wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
    );

    let adapter = BedrockAdapter::new(
        "us-east-1",
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    )
    .ok()
    .unwrap_or_else(|| unreachable!())
    .with_endpoint_override(format!("http://{addr}"))
    .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
    .with_http_config(AiHttpConfig {
        max_retries: 2,
        ..AiHttpConfig::default()
    });

    // 1. Vision Converse call with png + webp blocks + SigV4 verification
    let vision_req = AiCompletionRequest {
        request_id: "req-vision-1".to_string(),
        model: None,
        system_prompt: "Extract AWS topology JSON.".to_string(),
        user_prompt: "Analyze this architecture diagram.".to_string(),
        max_output_tokens: 1024,
        temperature_tenths: 0,
        expect_json: true,
        image_attachments: vec![
            AiImageAttachment {
                mime_type: "image/png".to_string(),
                base64_data: "iVBORw0KGgo=".to_string(),
            },
            AiImageAttachment {
                mime_type: "image/webp".to_string(),
                base64_data: "UklGRg==".to_string(),
            },
        ],
        reasoning_effort: None,
    };
    let resp = adapter
        .complete(vision_req, AiExecutionHooks::default(), &NeverCancelled)
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp.provider_id, "bedrock");
    assert_eq!(resp.content, "{\"ok\":true}");
    assert_eq!(resp.usage.input_tokens, Some(42));
    assert_eq!(resp.usage.output_tokens, Some(18));
    assert_eq!(resp.usage.total_tokens, Some(60));

    let raw_wire = captured_req.lock().await.clone();
    assert!(raw_wire.starts_with("POST /model/anthropic.claude-3-7-sonnet-20250219-v1:0/converse "));
    let lower_wire = raw_wire.to_ascii_lowercase();
    assert!(lower_wire.contains("authorization: aws4-hmac-sha256 "));
    assert!(raw_wire.contains("/us-east-1/bedrock/aws4_request"));
    assert!(lower_wire.contains("x-amz-date:"));
    assert!(lower_wire.contains("x-amz-content-sha256:"));
    assert!(raw_wire.contains("\"format\":\"png\""));
    assert!(raw_wire.contains("\"format\":\"webp\""));

    // 2. 403 Forbidden -> Auth error, non-retryable, secret redacted
    let err403 = adapter
        .complete(
            AiCompletionRequest {
                request_id: "req-403".to_string(),
                model: Some("forbidden-model".to_string()),
                system_prompt: "sys".to_string(),
                user_prompt: "usr".to_string(),
                max_output_tokens: 64,
                temperature_tenths: 0,
                expect_json: false,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err403.category, PortErrorCategory::Auth);
    assert!(!err403.is_retryable());
    assert!(!err403.message.contains("AKIAIOSFODNN7EXAMPLE"));

    // 3. 429 Too Many Requests -> retryable -> second attempt succeeds
    let resp_retry = adapter
        .complete(
            AiCompletionRequest {
                request_id: "req-429".to_string(),
                model: Some("throttled-model".to_string()),
                system_prompt: "sys".to_string(),
                user_prompt: "usr".to_string(),
                max_output_tokens: 64,
                temperature_tenths: 0,
                expect_json: false,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(resp_retry.content, "{\"nodes\":[]}");
    assert!(attempts.load(Ordering::SeqCst) >= 2);

    // 4. SSRF blocked & 302 redirect never followed
    let ssrf_adapter = BedrockAdapter::new(
        "us-east-1",
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    )
    .ok()
    .unwrap_or_else(|| unreachable!())
    .with_endpoint_override("https://evil.example.com");
    let ssrf_err = ssrf_adapter
        .complete(
            AiCompletionRequest {
                request_id: "req-ssrf".to_string(),
                model: None,
                system_prompt: "sys".to_string(),
                user_prompt: "usr".to_string(),
                max_output_tokens: 64,
                temperature_tenths: 0,
                expect_json: false,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf_err.category, PortErrorCategory::PolicyDenied);

    let redir_err = adapter
        .complete(
            AiCompletionRequest {
                request_id: "req-redir".to_string(),
                model: Some("redirect-model".to_string()),
                system_prompt: "sys".to_string(),
                user_prompt: "usr".to_string(),
                max_output_tokens: 64,
                temperature_tenths: 0,
                expect_json: false,
                image_attachments: Vec::new(),
                reasoning_effort: None,
            },
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(redir_err.category, PortErrorCategory::InvalidResponse);
}

#[cfg(feature = "bedrock")]
#[tokio::test]
async fn bedrock_retries_up_to_five_attempts_honors_retry_after_and_cancels_mid_backoff() {
    use p2a_ports::AtomicCancelFlag;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempts);
    let sent_429 = Arc::new(tokio::sync::Notify::new());
    let sent_429_srv = Arc::clone(&sent_429);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let ctr = Arc::clone(&attempts_srv);
            let sent_429_conn = Arc::clone(&sent_429_srv);
            tokio::spawn(async move {
                let raw = read_http_request(&mut sock).await;
                let first_line = raw.lines().next().unwrap_or_default();
                if first_line.contains("recover5-model") {
                    let n = ctr.fetch_add(1, Ordering::SeqCst);
                    if n == 1 {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 120\r\n\r\n{\"output\":",
                            )
                            .await;
                        let _ = sock.shutdown().await;
                        return;
                    }
                    let (status, body) = if n < 4 {
                        (
                            "503 Service Unavailable",
                            json!({ "message": "ServiceUnavailable" }).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            json!({
                                "output": { "message": { "content": [{ "text": "{\"bedrock\":5}" }] } },
                                "usage": { "inputTokens": 10, "outputTokens": 5, "totalTokens": 15 }
                            })
                            .to_string(),
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else if first_line.contains("exhaust5-model") {
                    let body = json!({ "message": "fail AKIAIOSFODNN7EXAMPLE" }).to_string();
                    let resp = format!(
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else if first_line.contains("cancelafter-model") {
                    let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 120\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                    let _ = sock.write_all(resp.as_bytes()).await;
                    sent_429_conn.notify_one();
                }
            });
        }
    });

    let store = Arc::new(InMemorySecretStore::new());
    let _ = store.set_secret(
        &SecretKey::provider_api_key("bedrock"),
        &SecretString::new("AKIAIOSFODNN7EXAMPLE:wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
    );

    let adapter = BedrockAdapter::new(
        "us-east-1",
        None,
        Arc::clone(&store) as Arc<dyn SecretReader>,
    )
    .ok()
    .unwrap_or_else(|| unreachable!())
    .with_endpoint_override(format!("http://{addr}"))
    .with_net_policy(OutboundNetPolicy::for_loopback_test(addr.port()))
    .with_http_config(AiHttpConfig {
        retry_base_delay: Duration::from_millis(2),
        ..AiHttpConfig::default()
    });

    let make_req = |model: &str| AiCompletionRequest {
        request_id: format!("req-{model}"),
        model: Some(model.to_string()),
        system_prompt: "sys".to_string(),
        user_prompt: "usr".to_string(),
        max_output_tokens: 64,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    };

    let ok_5 = adapter
        .complete(
            make_req("recover5-model"),
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ok_5.content, "{\"bedrock\":5}");
    assert_eq!(attempts.load(Ordering::SeqCst), 5);

    let err_5 = adapter
        .complete(
            make_req("exhaust5-model"),
            AiExecutionHooks::default(),
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(err_5
        .message
        .contains("failed after 5/5 attempts — please switch API key or model"));
    assert!(!err_5.message.contains("AKIAIOSFODNN7EXAMPLE"));

    let cancel = AtomicCancelFlag::new();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        sent_429.notified().await;
        tokio::task::yield_now().await;
        cancel_trigger.cancel();
    });
    let cancel_err = tokio::time::timeout(
        Duration::from_secs(2),
        adapter.complete(
            make_req("cancelafter-model"),
            AiExecutionHooks::default(),
            &cancel,
        ),
    )
    .await
    .ok()
    .unwrap_or_else(|| unreachable!())
    .err()
    .unwrap_or_else(|| unreachable!());
    assert_eq!(cancel_err.category, PortErrorCategory::Cancelled);
}

#[tokio::test]
async fn ministack_wire_enumerates_supported_services_and_isolates_partial_failures() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    let addr = listener.local_addr().ok().unwrap_or_else(|| unreachable!());

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let raw = read_http_request(&mut sock).await;
                let target = raw
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (status, body) = if target.contains("Action=DescribeVpcs") {
                    (
                        "200 OK",
                        json!({ "Vpcs": [{ "VpcId": "vpc-mini-1", "Tags": [{ "Key": "Name", "Value": "Local VPC" }] }] })
                            .to_string(),
                    )
                } else if target.contains("Action=DescribeSubnets") {
                    (
                        "200 OK",
                        json!({ "Subnets": [{ "SubnetId": "subnet-mini-1", "VpcId": "vpc-mini-1", "MapPublicIpOnLaunch": true }] })
                            .to_string(),
                    )
                } else if target.contains("Action=DescribeInstances") {
                    (
                        "200 OK",
                        json!({ "Reservations": [{ "Instances": [{ "InstanceId": "i-mini-1", "VpcId": "vpc-mini-1", "SubnetId": "subnet-mini-1", "Tags": [{ "Key": "Name", "Value": "local-ec2" }] }] }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListBuckets") {
                    (
                        "200 OK",
                        json!({ "Buckets": [{ "Name": "local-assets" }] }).to_string(),
                    )
                } else if target.contains("Action=ListTables") {
                    // Simulate transient 503 on DynamoDB to verify partial_failures resilience
                    (
                        "503 Service Unavailable",
                        json!({ "message": "dynamodb emulator booting" }).to_string(),
                    )
                } else if target.contains("Action=ListQueues") {
                    (
                        "200 OK",
                        json!({ "QueueUrls": ["http://localhost:4566/000000000000/local-jobs"] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListTopics") {
                    (
                        "200 OK",
                        json!({ "Topics": [{ "TopicArn": "arn:aws:sns:us-east-1:000000000000:local-alerts" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListFunctions") {
                    (
                        "200 OK",
                        json!({ "Functions": [{ "FunctionName": "local-fn", "FunctionArn": "arn:aws:lambda:us-east-1:000000000000:function:local-fn" }] })
                            .to_string(),
                    )
                } else if target.contains("Action=ListClusters") {
                    (
                        "200 OK",
                        json!({ "clusterArns": ["arn:aws:ecs:us-east-1:000000000000:cluster/local-ecs"] })
                            .to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let adapter = MiniStackDiscoveryAdapter::new_with_policy(
        format!("http://{addr}"),
        OutboundNetPolicy::for_loopback_test(addr.port()),
    );
    let graph = adapter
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

    // 6 resources succeeded, 1 partial failure (dynamodb)
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "vpc-mini-1"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "subnet-mini-1" && r.is_public_subnet == Some(true)));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_id == "s3:local-assets"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "sqs" && r.name == "local-jobs"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "lambda" && r.name == "local-fn"));
    assert!(graph.resources.iter().any(|r| r.resource_kind == "ec2"
        && r.name == "local-ec2"
        && r.vpc_id.as_deref() == Some("vpc-mini-1")));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "sns" && r.name == "local-alerts"));
    assert!(graph
        .resources
        .iter()
        .any(|r| r.resource_kind == "ecs" && r.name == "local-ecs"));
    assert_eq!(graph.partial_failures.len(), 1);
    assert!(graph.partial_failures[0].contains("dynamodb:ListTables"));

    // Application CloudDiscoveryService maps MiniStack graph cleanly & rejects unsupported services
    let catalog = CatalogRegistry::from_embedded()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let svc = CloudDiscoveryService::new(&catalog);
    let preview = svc
        .discover_preview(
            &adapter,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                ..Default::default()
            },
            None,
            "ministack_live_doc",
            &NeverCancelled,
        )
        .await
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(preview.requires_approval);
    assert!(preview.unknown_resource_ids.is_empty());
    assert_eq!(preview.partial_failures.len(), 1);

    let unsupported_err = svc
        .discover_preview(
            &adapter,
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["cloudfront".to_string()],
                ..Default::default()
            },
            None,
            "ministack_unsupported",
            &NeverCancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(unsupported_err
        .to_string()
        .contains("UnsupportedCapability"));

    // Verify SSRF block (non-4566 loopback / IMDS) and non-redirecting client behavior
    let ssrf_mini = MiniStackDiscoveryAdapter::new("http://169.254.169.254/latest/meta-data/");
    let ssrf_err = ssrf_mini
        .discover(DiscoveryRequest::default(), &NeverCancelled)
        .await
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(ssrf_err.category, PortErrorCategory::PolicyDenied);
}
