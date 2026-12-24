use p2a_ports::{
    CancellationCheck, LiveConfigComplianceItem, LiveGovernanceFinding, LiveGovernanceScanRequest,
    LiveGovernanceSource, LiveGovernanceSourceReport, LiveGovernanceSourceStatus, PortError,
};
use serde_json::{json, Value};

use super::super::client::AwsLiveConfig;
use super::super::wire::{call_json_rpc_raw, JsonRpcCall, WireContext};
use crate::shared::aws_sigv4::AwsCredentials;

const MAX_RULES: usize = 100;
const MAX_DETAILS_PER_RULE: usize = 100;

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn normalize_managed_rule_id(identifier: &str) -> String {
    let mut normalized = String::with_capacity(identifier.len());
    let mut prev_dash = false;
    for ch in identifier.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !normalized.is_empty() {
            normalized.push('-');
            prev_dash = true;
        }
    }
    while normalized.ends_with('-') {
        normalized.pop();
    }
    normalized
}

async fn describe_config_rules(
    ctx: &WireContext<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<(String, String)>, PortError> {
    let mut rules: Vec<(String, String)> = Vec::new();
    let mut next_token: Option<String> = None;
    for _ in 0..2 {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let payload = match next_token.as_deref() {
            Some(token) => json!({ "NextToken": token }),
            None => json!({}),
        };
        let value = call_action(ctx, "DescribeConfigRules", payload.to_string(), cancel).await?;
        for rule in array(&value, "ConfigRules") {
            let Some(name) = string(rule, "ConfigRuleName") else {
                continue;
            };
            let source = rule.get("Source");
            let owner = source.and_then(|s| string(s, "Owner")).unwrap_or_default();
            let identifier = source.and_then(|s| string(s, "SourceIdentifier"));
            let rule_id = if owner.eq_ignore_ascii_case("AWS") {
                identifier
                    .as_deref()
                    .map(normalize_managed_rule_id)
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            };
            rules.push((name, rule_id));
        }
        next_token = string(&value, "NextToken").filter(|t| !t.is_empty());
        if next_token.is_none() || rules.len() >= MAX_RULES {
            break;
        }
    }
    rules.sort_by(|a, b| a.0.cmp(&b.0));
    rules.dedup_by(|a, b| a.0 == b.0);
    rules.truncate(MAX_RULES);
    Ok(rules)
}

async fn call_action(
    ctx: &WireContext<'_>,
    action: &str,
    payload: String,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let target = format!("StarlingDoveService.{action}");
    call_json_rpc_raw(
        ctx,
        JsonRpcCall {
            service: "config",
            sigv4_service: "config",
            action,
            amz_target: &target,
            content_type: "application/x-amz-json-1.1",
            payload,
        },
        cancel,
    )
    .await
}

async fn aggregate_compliance_type(
    ctx: &WireContext<'_>,
    rule_name: &str,
    cancel: &dyn CancellationCheck,
) -> Result<Option<String>, PortError> {
    let payload = json!({ "ConfigRuleNames": [rule_name] }).to_string();
    let value = call_action(ctx, "DescribeComplianceByConfigRule", payload, cancel).await?;
    for item in array(&value, "ComplianceByConfigRules") {
        if let Some(compliance) = item.get("Compliance") {
            if let Some(compliance_type) = string(compliance, "ComplianceType") {
                return Ok(Some(compliance_type));
            }
        }
    }
    Ok(None)
}

struct RuleScanContext<'a> {
    ctx: &'a WireContext<'a>,
    cancel: &'a dyn CancellationCheck,
    region: &'a str,
    rule_name: String,
    rule_id: String,
    max_findings: usize,
}

async fn scan_rule(
    scan_ctx: &RuleScanContext<'_>,
    findings: &mut Vec<LiveGovernanceFinding>,
    compliance_items: &mut Vec<LiveConfigComplianceItem>,
) -> Result<bool, PortError> {
    let aggregate_type =
        aggregate_compliance_type(scan_ctx.ctx, &scan_ctx.rule_name, scan_ctx.cancel).await?;
    let mut next_token: Option<String> = None;
    let mut detail_count = 0usize;
    for _ in 0..2 {
        if scan_ctx.cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let mut payload = json!({
            "ConfigRuleName": scan_ctx.rule_name,
            "Limit": MAX_DETAILS_PER_RULE
        });
        if let Some(token) = next_token.as_deref() {
            payload["NextToken"] = json!(token);
        }
        let details = call_action(
            scan_ctx.ctx,
            "GetComplianceDetailsByConfigRule",
            payload.to_string(),
            scan_ctx.cancel,
        )
        .await?;
        for evaluation in array(&details, "EvaluationResults") {
            if detail_count >= MAX_DETAILS_PER_RULE {
                break;
            }
            detail_count += 1;
            let qualifier = evaluation
                .get("EvaluationResultIdentifier")
                .and_then(|identifier| identifier.get("EvaluationResultQualifier"));
            let resource_id = qualifier.and_then(|value| string(value, "ResourceId"));
            let resource_type = qualifier.and_then(|value| string(value, "ResourceType"));
            let compliance_type = string(evaluation, "ComplianceType")
                .or_else(|| aggregate_type.clone())
                .unwrap_or_else(|| "NOT_APPLICABLE".to_string());
            compliance_items.push(LiveConfigComplianceItem {
                config_rule_id: scan_ctx.rule_id.clone(),
                resource_id: resource_id.clone(),
                resource_type: resource_type.clone(),
                compliance_type: compliance_type.clone(),
                region: Some(scan_ctx.region.to_string()),
            });
            if compliance_type.eq_ignore_ascii_case("NON_COMPLIANT") {
                if let Some(resource_id) = resource_id.as_deref() {
                    let resource_type = resource_type.as_deref().unwrap_or("AWS::Unknown");
                    findings.push(LiveGovernanceFinding {
                        source: LiveGovernanceSource::AwsConfig,
                        finding_id: format!("config:{}:{resource_id}", scan_ctx.rule_id),
                        control_id: None,
                        config_rule_id: Some(scan_ctx.rule_id.clone()),
                        title: format!(
                            "AWS Config rule '{}' is non-compliant",
                            scan_ctx.rule_name
                        ),
                        description: format!(
                            "{resource_type} {resource_id} is reported NON_COMPLIANT by AWS Config (rule {}).",
                            scan_ctx.rule_name
                        ),
                        severity: "HIGH".to_string(),
                        status: "NON_COMPLIANT".to_string(),
                        resource_id: Some(resource_id.to_string()),
                        resource_type: Some(resource_type.to_string()),
                        remediation_url: None,
                    });
                }
            }
        }
        if findings.len() >= scan_ctx.max_findings || detail_count >= MAX_DETAILS_PER_RULE {
            break;
        }
        next_token = string(&details, "NextToken").filter(|t| !t.is_empty());
        if next_token.is_none() {
            break;
        }
    }
    if detail_count == 0 {
        if let Some(compliance_type) = aggregate_type {
            compliance_items.push(LiveConfigComplianceItem {
                config_rule_id: scan_ctx.rule_id.clone(),
                resource_id: None,
                resource_type: None,
                compliance_type,
                region: Some(scan_ctx.region.to_string()),
            });
        }
    }
    Ok(findings.len() >= scan_ctx.max_findings)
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
    let rules = describe_config_rules(&ctx, cancel).await?;
    let max_findings = request.max_findings.max(1);
    let mut findings = Vec::new();
    let mut compliance_items = Vec::new();
    for (rule_name, rule_id) in rules {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let scan_ctx = RuleScanContext {
            ctx: &ctx,
            cancel,
            region: &request.region,
            rule_name,
            rule_id,
            max_findings,
        };
        if scan_rule(&scan_ctx, &mut findings, &mut compliance_items).await? {
            break;
        }
    }
    Ok(LiveGovernanceSourceReport {
        source: LiveGovernanceSource::AwsConfig,
        status: LiveGovernanceSourceStatus::Connected,
        findings,
        compliance_items,
        wa_summary: None,
        error: None,
    })
}
