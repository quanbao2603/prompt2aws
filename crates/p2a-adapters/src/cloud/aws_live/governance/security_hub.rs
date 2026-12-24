use p2a_ports::{
    CancellationCheck, LiveGovernanceFinding, LiveGovernanceScanRequest, LiveGovernanceSource,
    LiveGovernanceSourceReport, LiveGovernanceSourceStatus, PortError,
};
use serde_json::{json, Value};

use super::super::client::AwsLiveConfig;
use reqwest::Method;
use std::collections::BTreeMap;

use super::super::wire::{call_rest_json_raw, RestJsonCall, WireContext};
use crate::shared::aws_sigv4::AwsCredentials;

const MAX_PAGES: usize = 5;
const MAX_PAGE_RESULTS: usize = 100;

fn values<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(super) async fn scan(
    config: &AwsLiveConfig,
    creds: &AwsCredentials,
    request: &LiveGovernanceScanRequest,
    cancel: &dyn CancellationCheck,
) -> Result<LiveGovernanceSourceReport, PortError> {
    let ctx = WireContext {
        config,
        creds,
        region: &request.region,
    };
    let _ = call_rest_json_raw(
        &ctx,
        RestJsonCall {
            service: "securityhub",
            sigv4_service: "securityhub",
            action: "GetEnabledStandards",
            method: Method::POST,
            path: "/standards/get",
            query: &BTreeMap::new(),
            payload: Some("{}".to_string()),
        },
        cancel,
    )
    .await?;

    let mut findings = Vec::new();
    let mut next_token = None;
    for _ in 0..MAX_PAGES {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let filters = json!({
            "RecordState": [{"Value": "ACTIVE", "Comparison": "EQUALS"}],
            "WorkflowStatus": [
                {"Value": "NEW", "Comparison": "EQUALS"},
                {"Value": "NOTIFIED", "Comparison": "EQUALS"}
            ]
        });
        let mut payload = json!({
            "Filters": filters,
            "MaxResults": MAX_PAGE_RESULTS.min(request.max_findings.max(1))
        });
        if let Some(token) = next_token.as_deref() {
            payload["NextToken"] = json!(token);
        }
        let payload = payload.to_string();
        let value = call_rest_json_raw(
            &ctx,
            RestJsonCall {
                service: "securityhub",
                sigv4_service: "securityhub",
                action: "GetFindings",
                method: Method::POST,
                path: "/findings",
                query: &BTreeMap::new(),
                payload: Some(payload),
            },
            cancel,
        )
        .await?;
        for item in values(&value, "Findings") {
            let resource = item
                .get("Resources")
                .and_then(Value::as_array)
                .and_then(|resources| resources.first());
            let severity = item
                .get("Severity")
                .and_then(|v| v.get("Label"))
                .and_then(Value::as_str)
                .unwrap_or("INFORMATIONAL")
                .to_string();
            let status = item
                .get("Compliance")
                .and_then(|v| v.get("Status"))
                .and_then(Value::as_str)
                .or_else(|| {
                    item.get("Workflow")
                        .and_then(|v| v.get("Status"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("NEW")
                .to_string();
            findings.push(LiveGovernanceFinding {
                source: LiveGovernanceSource::SecurityHub,
                finding_id: string(item, "Id")
                    .or_else(|| string(item, "ProductArn"))
                    .unwrap_or_else(|| "unknown".to_string()),
                control_id: item
                    .get("Compliance")
                    .and_then(|v| v.get("SecurityControlId"))
                    .and_then(Value::as_str)
                    .or_else(|| {
                        item.get("ProductFields")
                            .and_then(|v| v.get("ControlId"))
                            .and_then(Value::as_str)
                    })
                    .map(str::to_string),
                config_rule_id: None,
                title: string(item, "Title").unwrap_or_else(|| "Security Hub finding".to_string()),
                description: string(item, "Description").unwrap_or_default(),
                severity,
                status,
                resource_id: resource.and_then(|v| string(v, "Id")),
                resource_type: resource.and_then(|v| string(v, "Type")),
                remediation_url: item
                    .get("Remediation")
                    .and_then(|v| v.get("Recommendation"))
                    .and_then(|v| string(v, "Url")),
            });
            if findings.len() >= request.max_findings.max(1) {
                break;
            }
        }
        if findings.len() >= request.max_findings.max(1) {
            break;
        }
        next_token = value
            .get("NextToken")
            .and_then(Value::as_str)
            .map(str::to_string);
        if next_token.is_none() {
            break;
        }
    }

    Ok(LiveGovernanceSourceReport {
        source: LiveGovernanceSource::SecurityHub,
        status: LiveGovernanceSourceStatus::Connected,
        findings,
        compliance_items: Vec::new(),
        wa_summary: None,
        error: None,
    })
}
