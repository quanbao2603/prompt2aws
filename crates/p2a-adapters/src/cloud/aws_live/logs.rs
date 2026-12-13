//! Bounded read-only CloudWatch Logs adapter (`FilterLogEvents` + mandatory `Redactor`).

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudLogsPort, CloudTargetKind, LogEvent, LogQueryRequest,
    LogQueryResponse, PortError, MAX_LOG_BYTES, MAX_LOG_EVENTS,
};
use p2a_security::Redactor;
use serde_json::{json, Value};

use super::client::{build_aws_http_client, unwrap_pooled_client, AwsLiveConfig};
use super::transport::{execute_aws_json_post, AwsJsonPostSpec};

/// Bounded read-only CloudWatch Logs adapter (`FilterLogEvents` + mandatory `Redactor`).
#[derive(Debug, Clone)]
pub struct AwsLiveLogsAdapter {
    config: AwsLiveConfig,
    client: Result<reqwest::Client, String>,
}

impl AwsLiveLogsAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self {
            config,
            client: build_aws_http_client(),
        }
    }
}

impl CloudLogsPort for AwsLiveLogsAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_read_logs(&self) -> bool {
        true
    }

    fn query_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.config.validate_endpoint_override()?;
            let region = if request.region.trim().is_empty() {
                self.config.region.clone()
            } else {
                request.region.clone()
            };
            let default_host = format!("logs.{region}.amazonaws.com");
            let _ = self
                .config
                .resolve_target(&default_host, "/aws/logs", None)?;
            let creds = self.config.resolve_creds_async().await?;
            let client = unwrap_pooled_client(&self.client)?;
            let limit = request.max_events.clamp(1, MAX_LOG_EVENTS);

            let payload = json!({
                "logGroupName": request.log_group,
                "filterPattern": request.filter_pattern.unwrap_or_default(),
                "limit": limit
            })
            .to_string();
            let default_host = format!("logs.{region}.amazonaws.com");
            let body = execute_aws_json_post(
                &self.config,
                client,
                &creds,
                AwsJsonPostSpec {
                    service: "logs",
                    action: "FilterLogEvents",
                    region: &region,
                    default_host: &default_host,
                    override_path: "/aws/logs",
                    amz_target: "Logs_20140328.FilterLogEvents",
                    invalid_json_label: "CloudWatch Logs",
                    payload,
                },
                cancel,
            )
            .await?;

            let (events, truncated, redactions_applied) = collect_redacted_log_events(&body, limit);

            Ok(LogQueryResponse {
                target_kind: CloudTargetKind::AwsLive,
                region,
                log_group: request.log_group,
                events,
                truncated,
                redactions_applied,
            })
        })
    }
}

fn collect_redacted_log_events(body: &Value, limit: usize) -> (Vec<LogEvent>, bool, usize) {
    let redactor = Redactor::new();
    let mut events = Vec::new();
    let mut total_bytes = 0usize;
    let mut truncated = false;
    let mut redactions_applied = 0usize;

    for ev in body
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if events.len() >= limit {
            truncated = true;
            break;
        }
        let raw_msg = ev
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (clean, rep) = redactor.redact_text(raw_msg);
        redactions_applied += rep.redacted_count;
        if total_bytes + clean.len() > MAX_LOG_BYTES {
            truncated = true;
            break;
        }
        total_bytes += clean.len();
        events.push(LogEvent {
            timestamp_ms: ev.get("timestamp").and_then(Value::as_u64).unwrap_or(0),
            stream_name: ev
                .get("logStreamName")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_string(),
            message: clean,
        });
    }

    (events, truncated, redactions_applied)
}
