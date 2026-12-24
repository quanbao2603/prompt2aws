//! Interactive Mini-Console actions — SNS and EventBridge handlers.

use p2a_ports::ministack_sandbox::{
    SandboxConsoleRequest, SandboxConsoleResponse, SandboxServiceKind,
};
use p2a_ports::{CancellationCheck, PortError};
use serde_json::{json, Value};

use super::super::console_handlers::ok_response;
use super::super::wire_helpers::{extract_xml_tag, form_encode, SignedCall};
use super::super::MiniStackSandboxAdapter;

impl MiniStackSandboxAdapter {
    pub(super) async fn handle_messaging_events(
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
            (SandboxServiceKind::Sns, "publish") => {
                let message = payload
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("{\"source\":\"p2a-console\"}");
                let subject = payload
                    .get("subject")
                    .and_then(Value::as_str)
                    .unwrap_or("prompt2aws sandbox");
                let topic_body = form_encode(&[("Action", "CreateTopic"), ("Name", name)]);
                let topic_resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "sns",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-www-form-urlencoded"),
                            extra_headers: Vec::new(),
                            body: topic_body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                let topic_arn = extract_xml_tag(&topic_resp.body, "TopicArn")
                    .unwrap_or_else(|| format!("arn:aws:sns:{region}:000000000000:{name}"));
                let pub_body = form_encode(&[
                    ("Action", "Publish"),
                    ("TopicArn", &topic_arn),
                    ("Subject", subject),
                    ("Message", message),
                ]);
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "sns",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-www-form-urlencoded"),
                            extra_headers: Vec::new(),
                            body: pub_body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({ "topicArn": topic_arn, "messageId": extract_xml_tag(&resp.body, "MessageId") }),
                    "Published message",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::Sns, "subscribe") => {
                let protocol = payload
                    .get("protocol")
                    .and_then(Value::as_str)
                    .unwrap_or("sqs");
                let endpoint_addr = payload
                    .get("endpoint")
                    .and_then(Value::as_str)
                    .unwrap_or("arn:aws:sqs:us-east-1:000000000000:p2a-sandbox");
                let topic_arn = format!("arn:aws:sns:{region}:000000000000:{name}");
                let body = form_encode(&[
                    ("Action", "Subscribe"),
                    ("TopicArn", &topic_arn),
                    ("Protocol", protocol),
                    ("Endpoint", endpoint_addr),
                ]);
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "sns",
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
                    json!({ "subscriptionArn": extract_xml_tag(&resp.body, "SubscriptionArn"), "protocol": protocol, "endpoint": endpoint_addr }),
                    "Subscribed",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::Sns, "list_subscriptions") => {
                let topic_arn = format!("arn:aws:sns:{region}:000000000000:{name}");
                let body = form_encode(&[
                    ("Action", "ListSubscriptionsByTopic"),
                    ("TopicArn", &topic_arn),
                ]);
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "sns",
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
                        "topicArn": topic_arn,
                        "subscriptionArn": extract_xml_tag(&resp.body, "SubscriptionArn"),
                        "protocol": extract_xml_tag(&resp.body, "Protocol"),
                        "endpoint": extract_xml_tag(&resp.body, "Endpoint"),
                    }),
                    "Listed subscriptions",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::EventBridge, "put_events") => {
                let source = payload
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or("p2a.sandbox");
                let detail_type = payload
                    .get("detail_type")
                    .and_then(Value::as_str)
                    .unwrap_or("SandboxTestEvent");
                let detail_str = payload
                    .get("detail")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "{\"ok\":true}".to_string());
                let body = json!({
                    "Entries": [{
                        "Source": source,
                        "DetailType": detail_type,
                        "Detail": detail_str,
                        "EventBusName": "default"
                    }]
                })
                .to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "events",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "AWSEvents.PutEvents".into(),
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
                    "Emitted event",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::EventBridge, "list_rules") => {
                let body = "{}".to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "events",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "AWSEvents.ListRules".into(),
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
                    "Listed EventBridge rules",
                    &resp.body,
                )))
            }
            _ => Ok(None),
        }
    }
}
