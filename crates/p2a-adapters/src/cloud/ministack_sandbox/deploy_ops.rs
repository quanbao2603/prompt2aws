//! Deploy calls for the 13 local MiniStack sandbox services.

use p2a_ports::ministack_sandbox::{SandboxDeployStatus, SandboxResourceSpec, SandboxServiceKind};
use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use serde_json::json;

use super::wire_helpers::{
    build_minimal_lambda_zip_b64, form_encode, is_idempotent_conflict, ok_2xx, truncate_body,
    SignedCall,
};
use super::MiniStackSandboxAdapter;

fn http_err(resp: &super::HttpResp) -> PortError {
    PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        format!("HTTP {}: {}", resp.status, truncate_body(&resp.body, 180)),
        resp.status >= 500,
    )
}

impl MiniStackSandboxAdapter {
    pub(super) async fn deploy_call(
        &self,
        endpoint: &str,
        region: &str,
        spec: &SandboxResourceSpec,
        cancel: &dyn CancellationCheck,
    ) -> Result<(SandboxDeployStatus, Option<String>, String), PortError> {
        let name = spec.resource_name.as_str();
        let resp = match spec.service_kind {
            SandboxServiceKind::S3 => {
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "s3",
                        method: "PUT",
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
                let body = json!({
                    "FunctionName": name,
                    "Runtime": "python3.12",
                    "Role": "arn:aws:iam::000000000000:role/p2a-sandbox",
                    "Handler": "index.handler",
                    "Code": { "ZipFile": build_minimal_lambda_zip_b64() }
                })
                .to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "lambda",
                        method: "POST",
                        path_and_query: "/2015-03-31/functions",
                        content_type: Some("application/json"),
                        extra_headers: Vec::new(),
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::DynamoDb => {
                let body = json!({
                    "TableName": name,
                    "AttributeDefinitions": [{ "AttributeName": "id", "AttributeType": "S" }],
                    "KeySchema": [{ "AttributeName": "id", "KeyType": "HASH" }],
                    "BillingMode": "PAY_PER_REQUEST"
                })
                .to_string();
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
                            "DynamoDB_20120810.CreateTable".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Sqs => {
                let body = form_encode(&[
                    ("Action", "CreateQueue"),
                    ("Version", "2012-11-05"),
                    ("QueueName", name),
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
                let body = form_encode(&[("Action", "CreateTopic"), ("Name", name)]);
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
                let body = json!({
                    "Name": name,
                    "EventPattern": "{\"source\":[\"p2a.sandbox\"]}",
                    "State": "ENABLED"
                })
                .to_string();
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
                            "AWSEvents.PutRule".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Kinesis => {
                let body = json!({ "StreamName": name, "ShardCount": 1 }).to_string();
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
                            "Kinesis_20131202.CreateStream".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::ApiGateway => {
                let body = json!({ "name": name }).to_string();
                self.send_raw(
                    endpoint,
                    region,
                    SignedCall {
                        service: "apigateway",
                        method: "POST",
                        path_and_query: "/restapis",
                        content_type: Some("application/json"),
                        extra_headers: Vec::new(),
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Iam => {
                let policy = r#"{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"lambda.amazonaws.com"},"Action":"sts:AssumeRole"}]}"#;
                let body = form_encode(&[
                    ("Action", "CreateRole"),
                    ("RoleName", name),
                    ("AssumeRolePolicyDocument", policy),
                ]);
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
                let body = json!({ "Description": name }).to_string();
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
                            "TrentService.CreateKey".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::SecretsManager => {
                let body = json!({
                    "Name": name,
                    "SecretString": "{\"sandbox\":true}"
                })
                .to_string();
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
                            "secretsmanager.CreateSecret".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
            SandboxServiceKind::Ssm => {
                let body = json!({
                    "Name": format!("/p2a/{name}"),
                    "Value": "sandbox",
                    "Type": "String",
                    "Overwrite": true
                })
                .to_string();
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
                            "AmazonSSM.PutParameter".to_string(),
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
                            "Logs_20140328.CreateLogGroup".to_string(),
                        )],
                        body: body.as_bytes(),
                    },
                    cancel,
                )
                .await?
            }
        };
        if ok_2xx(resp.status) {
            Ok((
                SandboxDeployStatus::Deployed,
                Some(name.to_string()),
                "Deployed locally".to_string(),
            ))
        } else if is_idempotent_conflict(resp.status, &resp.body) {
            Ok((
                SandboxDeployStatus::AlreadyExists,
                Some(name.to_string()),
                "Resource already exists (idempotent)".to_string(),
            ))
        } else {
            Err(http_err(&resp))
        }
    }
}
