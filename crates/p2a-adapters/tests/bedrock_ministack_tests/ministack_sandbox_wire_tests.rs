//! Wire, idempotency, interactive console, probe latency, and SSRF security tests
//! for the strictly loopback-confined [`MiniStackSandboxAdapter`].

use std::collections::BTreeMap;
use std::net::SocketAddr;

use p2a_adapters::MiniStackSandboxAdapter;
use p2a_ports::ministack_sandbox::{
    MiniStackSandboxPort, SandboxConsoleRequest, SandboxDeployRequest, SandboxDeployStatus,
    SandboxResourceSpec, SandboxServiceKind,
};
use p2a_ports::{NeverCancelled, PortErrorCategory};
use p2a_security::OutboundNetPolicy;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type TestResult = Result<(), Box<dyn std::error::Error>>;

type TestAddrResult = Result<SocketAddr, Box<dyn std::error::Error>>;

async fn spawn_mock_ministack() -> TestAddrResult {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_len: usize = 0;
                loop {
                    let n = match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head = String::from_utf8_lossy(&raw[..pos]).to_ascii_lowercase();
                            for line in head.lines() {
                                if let Some(v) = line.strip_prefix("content-length:") {
                                    content_len = v.trim().parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        if raw.len() >= he + content_len {
                            break;
                        }
                    }
                }
                let he = header_end.unwrap_or(raw.len());
                let head = String::from_utf8_lossy(&raw[..he]).to_string();
                let body = String::from_utf8_lossy(&raw[he..]).to_string();
                let first_line = head.lines().next().unwrap_or("");
                let parts: Vec<&str> = first_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("GET");
                let path = parts.get(1).copied().unwrap_or("/");

                let (status, content_type, resp_body) = mock_route(method, path, &head, &body);
                let status_text = match status {
                    200 => "200 OK",
                    201 => "201 Created",
                    204 => "204 No Content",
                    409 => "409 Conflict",
                    404 => "404 Not Found",
                    _ => "200 OK",
                };
                let response = format!(
                    "HTTP/1.1 {status_text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = sock.write_all(response.as_bytes()).await;
            });
        }
    });
    Ok(addr)
}

fn mock_route(method: &str, path: &str, head: &str, body: &str) -> (u16, &'static str, String) {
    let head_lower = head.to_ascii_lowercase();
    let all = format!("{head_lower}\n{body}");
    if method == "PUT" && path == "/p2a-doc-dup-s3" {
        return (
            409,
            "application/xml",
            "<Error><Code>BucketAlreadyOwnedByYou</Code></Error>".to_string(),
        );
    }
    if method == "PUT" && path.starts_with("/") {
        return (200, "application/xml", String::new());
    }
    if method == "DELETE" && path.starts_with("/") {
        return (204, "application/xml", String::new());
    }
    if method == "GET" && path.contains("list-type=2") {
        return (
            200,
            "application/xml",
            "<ListBucketResult><Contents><Key>hello.txt</Key><Size>42</Size></Contents></ListBucketResult>".to_string(),
        );
    }
    if method == "POST" && path == "/2015-03-31/functions" {
        return (
            201,
            "application/json",
            json!({ "FunctionArn": "arn:aws:lambda:us-east-1:000000000000:function:p2a-doc-lambda" }).to_string(),
        );
    }
    if method == "POST" && path.contains("/invocations") {
        return (
            200,
            "application/json",
            "{\"statusCode\":200,\"body\":\"ok\"}".to_string(),
        );
    }
    if method == "GET" && path.starts_with("/2015-03-31/functions/") {
        return (
            200,
            "application/json",
            json!({ "FunctionName": "p2a-doc-lambda" }).to_string(),
        );
    }
    if method == "DELETE" && path.starts_with("/2015-03-31/functions/") {
        return (204, "application/json", String::new());
    }
    if all.contains("dynamodb_20120810.createtable")
        || all.contains("dynamodb_20120810.deletetable")
    {
        return (200, "application/x-amz-json-1.0", "{}".to_string());
    }
    if all.contains("dynamodb_20120810.scan") {
        return (
            200,
            "application/x-amz-json-1.0",
            json!({ "Items": [{ "id": { "S": "item-1" } }], "Count": 1 }).to_string(),
        );
    }
    if body.contains("Action=CreateQueue") {
        return (
            200,
            "application/xml",
            "<CreateQueueResponse><CreateQueueResult><QueueUrl>http://127.0.0.1:4566/000000000000/p2a-doc-sqs</QueueUrl></CreateQueueResult></CreateQueueResponse>".to_string(),
        );
    }
    if body.contains("Action=SendMessage") {
        return (
            200,
            "application/xml",
            "<SendMessageResponse><SendMessageResult><MessageId>msg-123</MessageId></SendMessageResult></SendMessageResponse>".to_string(),
        );
    }
    if body.contains("Action=DeleteQueue") {
        return (200, "application/xml", "<DeleteQueueResponse/>".to_string());
    }
    if all.contains("logs_20140328.describeloggroups") {
        return (
            200,
            "application/x-amz-json-1.1",
            json!({ "logGroups": [{ "logGroupName": "/p2a/p2a-doc-logs" }] }).to_string(),
        );
    }
    (200, "application/json", "{}".to_string())
}

fn test_spec(
    node_id: &str,
    label: &str,
    service_kind: SandboxServiceKind,
    resource_name: &str,
) -> SandboxResourceSpec {
    SandboxResourceSpec {
        node_id: node_id.to_string(),
        label: label.to_string(),
        service_kind,
        resource_name: resource_name.to_string(),
        config: BTreeMap::new(),
    }
}

#[tokio::test]
async fn deploy_idempotency_teardown_console_probe_and_ssrf_enforcement() -> TestResult {
    let addr = spawn_mock_ministack().await?;
    let endpoint = format!("http://127.0.0.1:{}/", addr.port());
    let policy =
        OutboundNetPolicy::for_local_ministack().with_allowed_loopback_ports(vec![addr.port()]);
    let adapter = MiniStackSandboxAdapter::with_explicit_policy(policy);

    // 1. Deploy: new S3, duplicate S3 (409 idempotent -> AlreadyExists), SQS, DynamoDB, Lambda.
    let resources = vec![
        test_spec("s3_new", "S3 New", SandboxServiceKind::S3, "p2a-doc-s3"),
        test_spec("s3_dup", "S3 Dup", SandboxServiceKind::S3, "p2a-doc-dup-s3"),
        test_spec("sqs_1", "SQS Queue", SandboxServiceKind::Sqs, "p2a-doc-sqs"),
        test_spec(
            "ddb_1",
            "Dynamo Table",
            SandboxServiceKind::DynamoDb,
            "p2a-doc-ddbtable",
        ),
        test_spec(
            "lambda_1",
            "Lambda Fn",
            SandboxServiceKind::Lambda,
            "p2a-doc-lambda",
        ),
    ];
    let deploy_req = SandboxDeployRequest {
        endpoint: endpoint.clone(),
        region: "us-east-1".to_string(),
        resources,
    };
    let deploy_outcomes = adapter
        .deploy_resources(&deploy_req, &NeverCancelled)
        .await?;
    assert_eq!(deploy_outcomes.len(), 5);
    assert_eq!(deploy_outcomes[0].status, SandboxDeployStatus::Deployed);
    assert_eq!(
        deploy_outcomes[1].status,
        SandboxDeployStatus::AlreadyExists
    );
    assert_eq!(deploy_outcomes[2].status, SandboxDeployStatus::Deployed);
    assert_eq!(deploy_outcomes[3].status, SandboxDeployStatus::Deployed);
    assert_eq!(deploy_outcomes[4].status, SandboxDeployStatus::Deployed);

    // 2. Teardown all resources cleanly.
    let teardown_outcomes = adapter
        .teardown_resources(&deploy_req, &NeverCancelled)
        .await?;
    assert_eq!(teardown_outcomes.len(), 5);
    assert!(teardown_outcomes
        .iter()
        .all(|o| o.status == SandboxDeployStatus::Deleted));

    // 3. Interactive mini-console operations: S3 list/put, SQS send, DynamoDB scan, Lambda invoke, CW Logs list_groups.
    let s3_list = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::S3,
                resource_name: "p2a-doc-s3".to_string(),
                action: "list_objects".to_string(),
                payload: json!({}),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(s3_list.ok);
    assert_eq!(s3_list.data["objects"][0]["key"], "hello.txt");

    let s3_put = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::S3,
                resource_name: "p2a-doc-s3".to_string(),
                action: "put_object".to_string(),
                payload: json!({ "key": "test.txt", "content": "hello" }),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(s3_put.ok);

    let sqs_send = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::Sqs,
                resource_name: "p2a-doc-sqs".to_string(),
                action: "send_message".to_string(),
                payload: json!({ "message": "hi" }),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(sqs_send.ok);
    assert_eq!(sqs_send.data["messageId"], "msg-123");

    let ddb_scan = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::DynamoDb,
                resource_name: "p2a-doc-ddbtable".to_string(),
                action: "scan".to_string(),
                payload: json!({}),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(ddb_scan.ok);
    assert_eq!(ddb_scan.data["Count"], 1);

    let lambda_invoke = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::Lambda,
                resource_name: "p2a-doc-lambda".to_string(),
                action: "invoke".to_string(),
                payload: json!({ "event": { "ping": true } }),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(lambda_invoke.ok);
    assert!(lambda_invoke.data["response"]
        .as_str()
        .is_some_and(|s| s.contains("200")));

    let cw_groups = adapter
        .execute_console(
            &SandboxConsoleRequest {
                endpoint: endpoint.clone(),
                region: "us-east-1".to_string(),
                service_kind: SandboxServiceKind::CloudWatchLogs,
                resource_name: "p2a-doc-logs".to_string(),
                action: "list_groups".to_string(),
                payload: json!({}),
            },
            &NeverCancelled,
        )
        .await?;
    assert!(cw_groups.ok);
    assert_eq!(
        cw_groups.data["logGroups"][0]["logGroupName"],
        "/p2a/p2a-doc-logs"
    );

    // 4. Live probe latency.
    let probes = adapter
        .probe_resources(&deploy_req, &NeverCancelled)
        .await?;
    assert_eq!(probes.len(), 5);
    assert!(probes.iter().all(|p| p.reachable));
    assert!(probes
        .iter()
        .all(|p| p.latency_ms >= 0.0 && p.status_code == Some(200)));

    // 5. Default loopback-only SSRF guard rejects metadata IP and real AWS host.
    let default_adapter = MiniStackSandboxAdapter::new();
    for blocked in ["http://169.254.169.254", "https://s3.amazonaws.com"] {
        let req = SandboxDeployRequest {
            endpoint: blocked.to_string(),
            region: "us-east-1".to_string(),
            resources: vec![test_spec("s3", "S3", SandboxServiceKind::S3, "p2a-x")],
        };
        let out = default_adapter
            .deploy_resources(&req, &NeverCancelled)
            .await?;
        assert!(
            matches!(out[0].status, SandboxDeployStatus::Failed),
            "blocked endpoint {blocked} should fail policy check"
        );

        let console_err = default_adapter
            .execute_console(
                &SandboxConsoleRequest {
                    endpoint: blocked.to_string(),
                    region: "us-east-1".to_string(),
                    service_kind: SandboxServiceKind::S3,
                    resource_name: "p2a-x".to_string(),
                    action: "list_objects".to_string(),
                    payload: json!({}),
                },
                &NeverCancelled,
            )
            .await;
        assert!(console_err.is_err());
        let Err(err) = console_err else {
            return Err("expected PolicyDenied error".into());
        };
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }

    Ok(())
}
