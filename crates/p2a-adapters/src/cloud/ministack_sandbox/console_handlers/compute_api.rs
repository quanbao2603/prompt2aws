//! Interactive Mini-Console actions — API Gateway handlers.

use p2a_ports::ministack_sandbox::{
    SandboxConsoleRequest, SandboxConsoleResponse, SandboxServiceKind,
};
use p2a_ports::{CancellationCheck, PortError};
use serde_json::{json, Value};

use super::super::console_handlers::ok_response;
use super::super::wire_helpers::SignedCall;
use super::super::MiniStackSandboxAdapter;

impl MiniStackSandboxAdapter {
    pub(super) async fn handle_api_gateway(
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
            (SandboxServiceKind::ApiGateway, "get_resources") => {
                let api_id = payload
                    .get("api_id")
                    .and_then(Value::as_str)
                    .unwrap_or(name);
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "apigateway",
                            method: "GET",
                            path_and_query: &format!("/restapis/{api_id}/resources"),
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
                    "Fetched API resources",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::ApiGateway, "list_apis") => {
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "apigateway",
                            method: "GET",
                            path_and_query: "/restapis",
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
                    "Listed REST APIs",
                    &resp.body,
                )))
            }
            (SandboxServiceKind::ApiGateway, "test_invoke") => {
                let api_id = payload
                    .get("api_id")
                    .and_then(Value::as_str)
                    .unwrap_or(name);
                let stage = payload
                    .get("stage")
                    .and_then(Value::as_str)
                    .unwrap_or("dev");
                let raw_path = payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_start_matches('/');
                let method = payload
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("GET")
                    .to_ascii_uppercase();
                let method_str = match method.as_str() {
                    "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" => method.as_str(),
                    _ => "GET",
                };
                let path_and_query =
                    format!("/restapis/{api_id}/{stage}/_user_request_/{raw_path}");
                let req_body = payload
                    .get("body")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let ct = if method_str == "GET" || method_str == "HEAD" {
                    None
                } else {
                    Some("application/json")
                };
                let resp = self
                    .send_raw(
                        endpoint,
                        region,
                        SignedCall {
                            service: "apigateway",
                            method: method_str,
                            path_and_query: &path_and_query,
                            content_type: ct,
                            extra_headers: Vec::new(),
                            body: req_body.as_bytes(),
                        },
                        cancel,
                    )
                    .await?;
                Ok(Some(ok_response(
                    resp.status,
                    resp.latency_ms,
                    json!({
                        "api_id": api_id,
                        "stage": stage,
                        "method": method_str,
                        "path": raw_path,
                        "status_code": resp.status,
                        "response": resp.body,
                    }),
                    "Invoked API Gateway route",
                    &resp.body,
                )))
            }
            _ => Ok(None),
        }
    }
}
