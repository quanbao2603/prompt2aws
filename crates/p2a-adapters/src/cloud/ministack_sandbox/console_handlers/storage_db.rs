//! Interactive Mini-Console actions — core S3, SQS, DynamoDB, and Lambda handlers.

use p2a_ports::ministack_sandbox::{SandboxConsoleRequest, SandboxConsoleResponse};
use p2a_ports::{CancellationCheck, PortError};
use serde_json::{json, Value};

use super::super::console_handlers::ok_response;
use super::super::wire_helpers::{
    extract_xml_tag, form_encode, normalize_ddb_item, parse_s3_keys, parse_xml_messages, SignedCall,
};
use super::super::MiniStackSandboxAdapter;

impl MiniStackSandboxAdapter {
    pub(super) async fn handle_storage_db_lambda(
        &self,
        req: &SandboxConsoleRequest,
        action: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<Option<SandboxConsoleResponse>, PortError> {
        let endpoint = req.endpoint.as_str();
        let region = req.region.as_str();
        let name = req.resource_name.as_str();
        let payload = &req.payload;

        match (req.service_kind, action) {
            (p2a_ports::ministack_sandbox::SandboxServiceKind::S3, "list_objects") => {
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "s3",
                            method: "GET",
                            path_and_query: &format!("/{name}?list-type=2"),
                            content_type: None,
                            extra_headers: Vec::new(),
                            body: &[],
                        },
                        cancel,
                    )
                    .await?;
                let items = parse_s3_keys(&resp.body);
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "bucket": name, "objects": items, "raw": resp.body.chars().take(400).collect::<String>() }),
                    "Listed objects",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::S3, "put_object") => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("sample.txt");
                let content = payload
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("hello");
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "s3",
                            method: "PUT",
                            path_and_query: &format!("/{name}/{key}"),
                            content_type: Some("text/plain; charset=utf-8"),
                            extra_headers: Vec::new(),
                            body: content.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "bucket": name, "key": key, "bytes": content.len() }),
                    "Uploaded object",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::S3, "get_object") => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("sample.txt");
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "s3",
                            method: "GET",
                            path_and_query: &format!("/{name}/{key}"),
                            content_type: None,
                            extra_headers: Vec::new(),
                            body: &[],
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "bucket": name, "key": key, "content": resp.body }),
                    "Fetched object",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::S3, "delete_object") => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("sample.txt");
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "s3",
                            method: "DELETE",
                            path_and_query: &format!("/{name}/{key}"),
                            content_type: None,
                            extra_headers: Vec::new(),
                            body: &[],
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "bucket": name, "key": key, "deleted": (200..300).contains(&resp.status) }),
                    "Deleted object",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::Sqs, "get_attributes")
            | (p2a_ports::ministack_sandbox::SandboxServiceKind::Sqs, "send_message")
            | (p2a_ports::ministack_sandbox::SandboxServiceKind::Sqs, "receive_messages")
            | (p2a_ports::ministack_sandbox::SandboxServiceKind::Sqs, "delete_message") => {
                let queue_url = format!("{}/000000000000/{name}", endpoint.trim_end_matches('/'));
                match action {
                    "get_attributes" => {
                        let body = form_encode(&[
                            ("Action", "GetQueueAttributes"),
                            ("Version", "2012-11-05"),
                            ("QueueUrl", &queue_url),
                            ("AttributeName.1", "All"),
                        ]);
                        let resp = self
                            .send_raw(
                                endpoint,
                                region,
                                SignedCall {
                                    service: "sqs",
                                    method: "POST",
                                    path_and_query: "/",
                                    content_type: Some("application/x-www-form-urlencoded"),
                                    extra_headers: Vec::new(),
                                    body: body.as_bytes(),
                                },
                                cancel,
                            )
                            .await?;
                        Ok(Some(ok_response(
                            resp.status,
                            resp.latency_ms,
                            json!({ "queue": name, "raw": resp.body.chars().take(1000).collect::<String>() }),
                            "Fetched queue attributes",
                            &resp.body,
                        )))
                    }
                    "send_message" => {
                        let message = payload
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("{\"event\":\"sandbox-test\"}");
                        let body = form_encode(&[
                            ("Action", "SendMessage"),
                            ("Version", "2012-11-05"),
                            ("QueueUrl", &queue_url),
                            ("MessageBody", message),
                        ]);
                        let resp = self
                            .send_raw(
                                endpoint,
                                region,
                                SignedCall {
                                    service: "sqs",
                                    method: "POST",
                                    path_and_query: "/",
                                    content_type: Some("application/x-www-form-urlencoded"),
                                    extra_headers: Vec::new(),
                                    body: body.as_bytes(),
                                },
                                cancel,
                            )
                            .await?;
                        Ok(Some(ok_response(
                            resp.status,
                            resp.latency_ms,
                            json!({
                                "queue": name,
                                "messageId": extract_xml_tag(&resp.body, "MessageId"),
                                "md5": extract_xml_tag(&resp.body, "MD5OfMessageBody"),
                            }),
                            "Message sent",
                            &resp.body,
                        )))
                    }
                    "receive_messages" => {
                        let body = form_encode(&[
                            ("Action", "ReceiveMessage"),
                            ("Version", "2012-11-05"),
                            ("QueueUrl", &queue_url),
                            ("MaxNumberOfMessages", "10"),
                        ]);
                        let resp = self
                            .send_raw(
                                endpoint,
                                region,
                                SignedCall {
                                    service: "sqs",
                                    method: "POST",
                                    path_and_query: "/",
                                    content_type: Some("application/x-www-form-urlencoded"),
                                    extra_headers: Vec::new(),
                                    body: body.as_bytes(),
                                },
                                cancel,
                            )
                            .await?;
                        let messages = parse_xml_messages(&resp.body);
                        Ok(Some(ok_response(
                            resp.status,
                            resp.latency_ms,
                            json!({ "queue": name, "messages": messages }),
                            "Received messages",
                            &resp.body,
                        )))
                    }
                    _ => {
                        let receipt = payload
                            .get("receipt_handle")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let body = form_encode(&[
                            ("Action", "DeleteMessage"),
                            ("Version", "2012-11-05"),
                            ("QueueUrl", &queue_url),
                            ("ReceiptHandle", receipt),
                        ]);
                        let resp = self
                            .send_raw(
                                endpoint,
                                region,
                                SignedCall {
                                    service: "sqs",
                                    method: "POST",
                                    path_and_query: "/",
                                    content_type: Some("application/x-www-form-urlencoded"),
                                    extra_headers: Vec::new(),
                                    body: body.as_bytes(),
                                },
                                cancel,
                            )
                            .await?;
                        Ok(Some(ok_response(
                            resp.status,
                            resp.latency_ms,
                            json!({ "queue": name, "deleted": (200..300).contains(&resp.status) }),
                            "Deleted message",
                            &resp.body,
                        )))
                    }
                }
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::DynamoDb, "describe_table")
            | (p2a_ports::ministack_sandbox::SandboxServiceKind::DynamoDb, "scan")
            | (p2a_ports::ministack_sandbox::SandboxServiceKind::DynamoDb, "put_item") => {
                let (target, body_json) = match action {
                    "describe_table" => (
                        "DynamoDB_20120810.DescribeTable",
                        json!({ "TableName": name }).to_string(),
                    ),
                    "scan" => (
                        "DynamoDB_20120810.Scan",
                        json!({ "TableName": name, "Limit": 50 }).to_string(),
                    ),
                    _ => {
                        let raw_item = payload
                            .get("item")
                            .cloned()
                            .unwrap_or_else(|| payload.clone());
                        let item = normalize_ddb_item(&raw_item);
                        (
                            "DynamoDB_20120810.PutItem",
                            json!({ "TableName": name, "Item": item }).to_string(),
                        )
                    }
                };
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "dynamodb",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.0"),
                            extra_headers: vec![("x-amz-target".into(), target.into())],
                            body: body_json.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                let data: Value = serde_json::from_str(&resp.body)
                    .unwrap_or_else(|_| json!({ "raw": resp.body }));
                if action == "describe_table" {
                    Ok(Some(ok_response(
                        resp.status,
                        resp.latency_ms,
                        data,
                        "Described table",
                        &resp.body,
                    )))
                } else if action == "scan" {
                    let items = data.get("Items").cloned().unwrap_or_else(|| json!([]));
                    Ok(Some(ok_response(
                        resp.status,
                        resp.latency_ms,
                        json!({
                            "table": name,
                            "Items": items,
                            "Count": items.as_array().map(|a| a.len()).unwrap_or(0)
                        }),
                        "Scanned table",
                        &resp.body,
                    )))
                } else {
                    let raw_item = payload
                        .get("item")
                        .cloned()
                        .unwrap_or_else(|| payload.clone());
                    let item = normalize_ddb_item(&raw_item);
                    Ok(Some(ok_response(
                        resp.status,
                        resp.latency_ms,
                        json!({ "table": name, "item": item }),
                        "Wrote item",
                        &resp.body,
                    )))
                }
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::Lambda, "get_function") => {
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "lambda",
                            method: "GET",
                            path_and_query: &format!("/2015-03-31/functions/{name}"),
                            content_type: None,
                            extra_headers: Vec::new(),
                            body: &[],
                        },
                        cancel,
                    )
                    .await?;
                let data: Value = serde_json::from_str(&resp.body)
                    .unwrap_or_else(|_| json!({ "raw": resp.body }));
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    data,
                    "Fetched function details",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::Lambda, "invoke") => {
                let event = payload
                    .get("event")
                    .cloned()
                    .unwrap_or_else(|| json!({ "source": "p2a-console" }));
                let body = event.to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "lambda",
                            method: "POST",
                            path_and_query: &format!("/2015-03-31/functions/{name}/invocations"),
                            content_type: Some("application/json"),
                            extra_headers: Vec::new(),
                            body: body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "function": name, "response": resp.body }),
                    "Invoked function",
                    &resp.body,
                )))
            }
            (p2a_ports::ministack_sandbox::SandboxServiceKind::Lambda, "get_logs") => {
                let body = json!({ "logGroupName": format!("/aws/lambda/{name}"), "limit": 50 })
                    .to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "logs",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "Logs_20140328.FilterLogEvents".into(),
                            )],
                            body: body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                let data: Value = serde_json::from_str(&resp.body)
                    .unwrap_or_else(|_| json!({ "raw": resp.body }));
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    data,
                    "Fetched function logs",
                    &resp.body,
                )))
            }
            _ => Ok(None),
        }
    }
}
