//! Interactive Mini-Console actions — CloudWatch Logs, SSM, and Secrets Manager handlers.

use p2a_ports::ministack_sandbox::{
    SandboxConsoleRequest, SandboxConsoleResponse, SandboxServiceKind,
};
use p2a_ports::{CancellationCheck, PortError};
use serde_json::{json, Value};

use super::super::console_handlers::ok_response;
use super::super::wire_helpers::SignedCall;
use super::super::MiniStackSandboxAdapter;

impl MiniStackSandboxAdapter {
    pub(super) async fn handle_observability_security(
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
            (SandboxServiceKind::CloudWatchLogs, "list_groups") => {
                let body = json!({ "logGroupNamePrefix": "/p2a/" }).to_string();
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
                                "Logs_20140328.DescribeLogGroups".into(),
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
                    "Listed log groups",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::CloudWatchLogs, "get_events") => {
                let group_name = payload
                    .get("log_group")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("/p2a/{name}"));
                let body = json!({ "logGroupName": group_name, "limit": 50 }).to_string();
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
                    "Fetched log events",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::CloudWatchLogs, "list_streams") => {
                let group_name = payload
                    .get("log_group")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("/p2a/{name}"));
                let body = json!({
                    "logGroupName": group_name,
                    "orderBy": "LastEventTime",
                    "descending": true,
                    "limit": 20
                })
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
                                "Logs_20140328.DescribeLogStreams".into(),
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
                    "Listed log streams",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::Ssm, "get_parameter") => {
                let param_name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("/p2a/{name}"));
                let body = json!({ "Name": param_name, "WithDecryption": true }).to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "ssm",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "AmazonSSM.GetParameter".into(),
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
                    "Fetched SSM parameter",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::Ssm, "put_parameter") => {
                let param_name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("/p2a/{name}"));
                let value = payload.get("value").and_then(Value::as_str).unwrap_or("");
                let body = json!({
                    "Name": param_name,
                    "Value": value,
                    "Type": "String",
                    "Overwrite": true
                })
                .to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "ssm",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "AmazonSSM.PutParameter".into(),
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
                    "Saved SSM parameter",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::SecretsManager, "get_secret_value") => {
                let body = json!({ "SecretId": name }).to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "secretsmanager",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "secretsmanager.GetSecretValue".into(),
                            )],
                            body: body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                let mut data: Value = serde_json::from_str(&resp.body)
                    .unwrap_or_else(|_| json!({ "raw": resp.body }));
                if let Some(obj) = data.as_object_mut() {
                    let has_val = obj.contains_key("SecretString");
                    obj.remove("SecretString");
                    obj.insert("secret_present".into(), Value::Bool(has_val));
                }
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    data,
                    "Fetched secret metadata (redacted)",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::SecretsManager, "put_secret_value") => {
                let value = payload.get("value").and_then(Value::as_str).unwrap_or("{}");
                let body = json!({ "SecretId": name, "SecretString": value }).to_string();
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "secretsmanager",
                            method: "POST",
                            path_and_query: "/",
                            content_type: Some("application/x-amz-json-1.1"),
                            extra_headers: vec![(
                                "x-amz-target".into(),
                                "secretsmanager.PutSecretValue".into(),
                            )],
                            body: body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                let mut data: Value = serde_json::from_str(&resp.body)
                    .unwrap_or_else(|_| json!({ "raw": resp.body }));
                if let Some(obj) = data.as_object_mut() {
                    obj.remove("SecretString");
                    obj.insert(
                        "updated".into(),
                        Value::Bool((200..300).contains(&resp.status)),
                    );
                }
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    data,
                    "Updated secret value (redacted)",
                    &resp.body,
                )))
            }
            _ => Ok(None),
        }
    }
}
