//! Service-family dispatchers for interactive Mini-Console actions.

pub(super) mod compute_api;
pub(super) mod messaging_events;
pub(super) mod security_observability;
pub(super) mod storage_db;

use p2a_ports::ministack_sandbox::{
    SandboxConsoleRequest, SandboxConsoleResponse, SandboxServiceKind,
};
use p2a_ports::{CancellationCheck, PortError};
use serde_json::Value;

use super::MiniStackSandboxAdapter;

pub(super) fn ok_response(
    status: u16,
    latency_ms: u64,
    data: Value,
    message: &str,
    body: &str,
) -> SandboxConsoleResponse {
    let ok = (200..300).contains(&status);
    SandboxConsoleResponse {
        ok,
        status_code: status,
        latency_ms,
        data,
        message: if ok {
            message.to_string()
        } else {
            format!(
                "HTTP {status}: {}",
                body.trim().chars().take(180).collect::<String>()
            )
        },
    }
}

impl MiniStackSandboxAdapter {
    pub(super) async fn run_console(
        &self,
        req: &SandboxConsoleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxConsoleResponse, PortError> {
        let action = req.action.trim().to_ascii_lowercase();
        let response = match req.service_kind {
            SandboxServiceKind::S3 | SandboxServiceKind::Sqs | SandboxServiceKind::DynamoDb => {
                self.handle_storage_db_lambda(req, &action, cancel).await?
            }
            SandboxServiceKind::Lambda => {
                match self.handle_storage_db_lambda(req, &action, cancel).await? {
                    Some(resp) => Some(resp),
                    None => self.handle_api_gateway(req, &action, cancel).await?,
                }
            }
            SandboxServiceKind::Sns | SandboxServiceKind::EventBridge => {
                self.handle_messaging_events(req, &action, cancel).await?
            }
            SandboxServiceKind::ApiGateway => self.handle_api_gateway(req, &action, cancel).await?,
            SandboxServiceKind::CloudWatchLogs
            | SandboxServiceKind::Ssm
            | SandboxServiceKind::SecretsManager => {
                self.handle_observability_security(req, &action, cancel)
                    .await?
            }
            _ => None,
        };
        response.ok_or_else(|| {
            PortError::invalid_input(format!(
                "unsupported MiniStack console action '{}' for service '{}'",
                req.action,
                req.service_kind.as_str()
            ))
        })
    }
}
