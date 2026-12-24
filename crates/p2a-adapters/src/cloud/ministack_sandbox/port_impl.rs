//! `MiniStackSandboxPort` trait implementation and read-only probe request builder.

use p2a_ports::ministack_sandbox::{
    MiniStackSandboxPort, SandboxConsoleRequest, SandboxConsoleResponse, SandboxDeployRequest,
    SandboxDeployStatus, SandboxProbeOutcome, SandboxResourceOutcome, SandboxResourceSpec,
    SandboxServiceKind,
};
use p2a_ports::{BoxFuture, CancellationCheck, PortError};
use serde_json::json;

use super::wire_helpers::{form_encode, ok_2xx, truncate_body};
use super::{HttpResp, MiniStackSandboxAdapter};

impl MiniStackSandboxPort for MiniStackSandboxAdapter {
    fn deploy_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>> {
        Box::pin(self.deploy_batch(req, cancel))
    }

    fn teardown_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxResourceOutcome>, PortError>> {
        Box::pin(self.teardown_batch(req, cancel))
    }

    fn execute_console<'a>(
        &'a self,
        req: &'a SandboxConsoleRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<SandboxConsoleResponse, PortError>> {
        Box::pin(self.run_console(req, cancel))
    }

    fn probe_resources<'a>(
        &'a self,
        req: &'a SandboxDeployRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<SandboxProbeOutcome>, PortError>> {
        Box::pin(self.probe_batch(req, cancel))
    }
}

pub(super) fn format_probe_outcome(
    spec: &SandboxResourceSpec,
    result: Result<HttpResp, PortError>,
) -> SandboxProbeOutcome {
    match result {
        Ok(resp) => {
            let reachable = ok_2xx(resp.status);
            SandboxProbeOutcome {
                node_id: spec.node_id.clone(),
                service_kind: spec.service_kind,
                resource_name: spec.resource_name.clone(),
                reachable,
                latency_ms: resp.latency_ms as f64,
                status_code: Some(resp.status),
                error: if reachable {
                    None
                } else {
                    Some(format!(
                        "HTTP {}: {}",
                        resp.status,
                        truncate_body(&resp.body, 120)
                    ))
                },
            }
        }
        Err(err) => SandboxProbeOutcome {
            node_id: spec.node_id.clone(),
            service_kind: spec.service_kind,
            resource_name: spec.resource_name.clone(),
            reachable: false,
            latency_ms: 0.0,
            status_code: None,
            error: Some(err.message),
        },
    }
}

pub(super) fn failed_outcome(
    spec: &SandboxResourceSpec,
    status: SandboxDeployStatus,
    message: String,
    duration_ms: u64,
) -> SandboxResourceOutcome {
    SandboxResourceOutcome {
        node_id: spec.node_id.clone(),
        label: spec.label.clone(),
        service_kind: Some(spec.service_kind),
        resource_name: spec.resource_name.clone(),
        status,
        endpoint_ref: None,
        message,
        duration_ms,
    }
}

pub(super) struct OwnedSignedCall {
    pub(super) service: String,
    pub(super) method: String,
    pub(super) path_and_query: String,
    pub(super) body: String,
    pub(super) content_type: Option<String>,
    pub(super) extra_headers: Vec<(String, String)>,
}

pub(super) fn probe_request_owned(spec: &SandboxResourceSpec) -> OwnedSignedCall {
    let name = spec.resource_name.as_str();
    let (service, method, path_and_query, body, content_type, extra_headers) =
        match spec.service_kind {
            SandboxServiceKind::S3 => (
                "s3".into(),
                "HEAD".into(),
                format!("/{name}"),
                String::new(),
                None,
                Vec::new(),
            ),
            SandboxServiceKind::Lambda => (
                "lambda".into(),
                "GET".into(),
                format!("/2015-03-31/functions/{name}"),
                String::new(),
                None,
                Vec::new(),
            ),
            SandboxServiceKind::DynamoDb => (
                "dynamodb".into(),
                "POST".into(),
                "/".into(),
                json!({ "TableName": name }).to_string(),
                Some("application/x-amz-json-1.0".into()),
                vec![(
                    "x-amz-target".into(),
                    "DynamoDB_20120810.DescribeTable".into(),
                )],
            ),
            SandboxServiceKind::Sqs => (
                "sqs".into(),
                "POST".into(),
                "/".into(),
                form_encode(&[
                    ("Action", "GetQueueUrl"),
                    ("Version", "2012-11-05"),
                    ("QueueName", name),
                ]),
                Some("application/x-www-form-urlencoded".into()),
                Vec::new(),
            ),
            SandboxServiceKind::Sns => (
                "sns".into(),
                "POST".into(),
                "/".into(),
                form_encode(&[("Action", "ListTopics")]),
                Some("application/x-www-form-urlencoded".into()),
                Vec::new(),
            ),
            SandboxServiceKind::EventBridge => (
                "events".into(),
                "POST".into(),
                "/".into(),
                json!({ "Name": name }).to_string(),
                Some("application/x-amz-json-1.1".into()),
                vec![("x-amz-target".into(), "AWSEvents.DescribeRule".into())],
            ),
            SandboxServiceKind::Kinesis => (
                "kinesis".into(),
                "POST".into(),
                "/".into(),
                json!({ "StreamName": name }).to_string(),
                Some("application/x-amz-json-1.1".into()),
                vec![(
                    "x-amz-target".into(),
                    "Kinesis_20131202.DescribeStreamSummary".into(),
                )],
            ),
            SandboxServiceKind::ApiGateway => (
                "apigateway".into(),
                "GET".into(),
                "/restapis".into(),
                String::new(),
                None,
                Vec::new(),
            ),
            SandboxServiceKind::Iam => (
                "iam".into(),
                "POST".into(),
                "/".into(),
                form_encode(&[("Action", "GetRole"), ("RoleName", name)]),
                Some("application/x-www-form-urlencoded".into()),
                Vec::new(),
            ),
            SandboxServiceKind::Kms => (
                "kms".into(),
                "POST".into(),
                "/".into(),
                "{}".into(),
                Some("application/x-amz-json-1.1".into()),
                vec![("x-amz-target".into(), "TrentService.ListKeys".into())],
            ),
            SandboxServiceKind::SecretsManager => (
                "secretsmanager".into(),
                "POST".into(),
                "/".into(),
                json!({ "SecretId": name }).to_string(),
                Some("application/x-amz-json-1.1".into()),
                vec![(
                    "x-amz-target".into(),
                    "secretsmanager.DescribeSecret".into(),
                )],
            ),
            SandboxServiceKind::Ssm => (
                "ssm".into(),
                "POST".into(),
                "/".into(),
                json!({ "Name": format!("/p2a/{name}") }).to_string(),
                Some("application/x-amz-json-1.1".into()),
                vec![("x-amz-target".into(), "AmazonSSM.GetParameter".into())],
            ),
            SandboxServiceKind::CloudWatchLogs => (
                "logs".into(),
                "POST".into(),
                "/".into(),
                json!({ "logGroupNamePrefix": format!("/p2a/{name}") }).to_string(),
                Some("application/x-amz-json-1.1".into()),
                vec![(
                    "x-amz-target".into(),
                    "Logs_20140328.DescribeLogGroups".into(),
                )],
            ),
        };
    OwnedSignedCall {
        service,
        method,
        path_and_query,
        body,
        content_type,
        extra_headers,
    }
}
