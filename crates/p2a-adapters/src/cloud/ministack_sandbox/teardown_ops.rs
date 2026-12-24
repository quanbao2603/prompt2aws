//! Teardown calls for the 13 local MiniStack sandbox services.

use p2a_ports::ministack_sandbox::{SandboxResourceSpec, SandboxServiceKind};
use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use serde_json::json;

use super::wire_helpers::{form_encode, is_idempotent_conflict, ok_2xx, truncate_body, SignedCall};
use super::MiniStackSandboxAdapter;

impl MiniStackSandboxAdapter {
    pub(super) async fn teardown_call(
        &self,
        endpoint: &str,
        region: &str,
        spec: &SandboxResourceSpec,
        cancel: &dyn CancellationCheck,
    ) -> Result<String, PortError> {
        let name = spec.resource_name.as_str();
        let resp = match spec.service_kind {
            SandboxServiceKind::S3 => {
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "s3",
                        method: "DELETE",
                        path_and_query: &format!("/{name}"),
                        content_type: None,
                        extra_headers: Vec::new(),
                        body: &[],
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Lambda => {
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "lambda",
                        method: "DELETE",
                        path_and_query: &format!("/2015-03-31/functions/{name}"),
                        content_type: None,
                        extra_headers: Vec::new(),
                        body: &[],
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::DynamoDb => {
                let body = json!({ "TableName": name }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "dynamodb",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.0"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "DynamoDB_20120810.DeleteTable".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Sqs => {
                let q_url = format!("http://127.0.0.1:4566/000000000000/{name}");
                let body = form_encode(&[
                    ("Action", "DeleteQueue"),
                    ("Version", "2012-11-05"),
                    ("QueueUrl", &q_url),
                ]);
                self.send_raw(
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
                .await?
            }
            SandboxServiceKind::Sns => {
                let topic_arn = format!("arn:aws:sns:{region}:000000000000:{name}");
                let body = form_encode(&[("Action", "DeleteTopic"), ("TopicArn", &topic_arn)]);
                self.send_raw(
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
                .await?
            }
            SandboxServiceKind::EventBridge => {
                let body = json!({ "Name": name }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "events",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "AWSEvents.DeleteRule".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Kinesis => {
                let body = json!({ "StreamName": name }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "kinesis",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "Kinesis_20131202.DeleteStream".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::ApiGateway => {
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "apigateway",
                        method: "DELETE",
                        path_and_query: &format!("/restapis/{name}"),
                        content_type: None,
                        extra_headers: Vec::new(),
                        body: &[],
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Iam => {
                let body = form_encode(&[("Action", "DeleteRole"), ("RoleName", name)]);
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "iam",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-www-form-urlencoded"),
                        extra_headers: Vec::new(),
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Kms => {
                let body = json!({ "KeyId": name, "PendingWindowInDays": 7 }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "kms",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "TrentService.ScheduleKeyDeletion".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::SecretsManager => {
                let body =
                    json!({ "SecretId": name, "ForceDeleteWithoutRecovery": true }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "secretsmanager",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "secretsmanager.DeleteSecret".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Ssm => {
                let body = json!({ "Name": format!("/p2a/{name}") }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "ssm",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "AmazonSSM.DeleteParameter".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::CloudWatchLogs => {
                let body = json!({ "logGroupName": format!("/p2a/{name}") }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "logs",
                        method: "POST",
                        path_and_query: "/",
                        content_type: Some("application/x-amz-json-1.1"),
                        extra_headers: vec![(
                            "x-amz-target".to_string(),
                            "Logs_20140328.DeleteLogGroup".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
        };
        if ok_2xx(resp.status)
            || resp.status == 404
            || is_idempotent_conflict(resp.status, &resp.body)
        {
            Ok("Removed from local MiniStack".to_string())
        } else {
            Err(PortError::new(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("HTTP {}: {}", resp.status, truncate_body(&resp.body, 180)),
                resp.status >= 500,
            ))
        }
    }
}
