use p2a_ports::{
    CancellationCheck, LiveConfigComplianceItem, LiveGovernanceFinding, LiveGovernanceScanRequest,
    LiveGovernanceSource, LiveGovernanceSourceReport, LiveGovernanceSourceStatus, PortError,
};
use serde_json::Value;

use super::super::client::AwsLiveConfig;
use super::super::wire::{call_query_xml_raw, WireContext};
use crate::shared::aws_sigv4::AwsCredentials;

const MAX_RULES: usize = 100;
const MAX_DETAILS_PER_RULE: usize = 100;

fn collect_key<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                if let Some(items) = found.as_array() {
                    out.extend(items.iter());
                } else {
                    out.push(found);
                }
            }
            for child in map.values() {
                collect_key(child, key, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_key(child, key, out);
            }
        }
        _ => {}
    }
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    let mut values = Vec::new();
    collect_key(value, key, &mut values);
    values
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn first_string(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| strings(value, key).into_iter().next())
}

fn collect_objects<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                match found {
                    Value::Array(items) => out.extend(items.iter()),
                    Value::Object(_) => out.push(found),
                    _ => {}
                }
            }
            for child in map.values() {
                collect_objects(child, key, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_objects(child, key, out);
            }
        }
        _ => {}
    }
}

async fn query(
    ctx: &WireContext<'_>,
    action: &str,
    params: &[(&str, String)],
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let mut query = std::collections::BTreeMap::from([
        ("Action", action.to_string()),
        ("Version", "2014-11-06".to_string()),
    ]);
    for (key, value) in params {
        query.insert(*key, value.clone());
    }
    call_query_xml_raw(ctx, "config", action, &query, cancel).await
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
    let mut rules_value = query(&ctx, "DescribeConfigRules", &[], cancel).await?;
    let mut rule_names = strings(&rules_value, "ConfigRuleName");
    let mut rule_token = first_string(&rules_value, &["NextToken"]);
    for _ in 0..2 {
        let Some(token) = rule_token.take() else {
            break;
        };
        rules_value = query(&ctx, "DescribeConfigRules", &[("NextToken", token)], cancel).await?;
        rule_names.extend(strings(&rules_value, "ConfigRuleName"));
        rule_token = first_string(&rules_value, &["NextToken"]);
    }
    rule_names.sort();
    rule_names.dedup();
    rule_names.truncate(MAX_RULES);

    let mut findings = Vec::new();
    let mut compliance_items = Vec::new();
    for rule_name in rule_names {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let aggregate = query(
            &ctx,
            "DescribeComplianceByConfigRule",
            &[("ConfigRuleNames.member.1", rule_name.clone())],
            cancel,
        )
        .await?;
        let aggregate_type = first_string(&aggregate, &["ComplianceType"]);
        let mut next_token: Option<String> = None;
        let mut detail_count = 0;
        for _ in 0..2 {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let mut params = vec![
                ("ConfigRuleName", rule_name.clone()),
                ("Limit", MAX_DETAILS_PER_RULE.to_string()),
            ];
            if let Some(token) = next_token.as_deref() {
                params.push(("NextToken", token.to_string()));
            }
            let details = query(&ctx, "GetComplianceDetailsByConfigRule", &params, cancel).await?;
            let mut evaluations = Vec::new();
            collect_objects(&details, "member", &mut evaluations);
            for evaluation in evaluations {
                if detail_count >= MAX_DETAILS_PER_RULE {
                    break;
                }
                detail_count += 1;
                let qualifier = evaluation
                    .get("EvaluationResultIdentifier")
                    .and_then(|identifier| identifier.get("EvaluationResultQualifier"));
                let resource_id = qualifier.and_then(|value| first_string(value, &["ResourceId"]));
                let resource_type =
                    qualifier.and_then(|value| first_string(value, &["ResourceType"]));
                let compliance_type = first_string(evaluation, &["ComplianceType"])
                    .or_else(|| aggregate_type.clone())
                    .unwrap_or_else(|| "NOT_APPLICABLE".to_string());
                let item = LiveConfigComplianceItem {
                    config_rule_id: rule_name.clone(),
                    resource_id: resource_id.clone(),
                    resource_type: resource_type.clone(),
                    compliance_type: compliance_type.clone(),
                    region: Some(request.region.clone()),
                };
                if compliance_type.eq_ignore_ascii_case("NON_COMPLIANT") {
                    if let Some(resource_id) = resource_id.as_deref() {
                        let resource_type = resource_type.as_deref().unwrap_or("AWS::Unknown");
                        findings.push(LiveGovernanceFinding {
                            source: LiveGovernanceSource::AwsConfig,
                            finding_id: format!("config:{rule_name}:{resource_id}"),
                            control_id: None,
                            config_rule_id: Some(rule_name.clone()),
                            title: format!("AWS Config rule '{rule_name}' is non-compliant"),
                            description: format!(
                                "{resource_type} {resource_id} is reported NON_COMPLIANT by AWS Config."
                            ),
                            severity: "HIGH".to_string(),
                            status: "NON_COMPLIANT".to_string(),
                            resource_id: Some(resource_id.to_string()),
                            resource_type: Some(resource_type.to_string()),
                            remediation_url: None,
                        });
                    }
                }
                compliance_items.push(item);
                if findings.len() >= request.max_findings.max(1) {
                    break;
                }
            }
            if findings.len() >= request.max_findings.max(1) || detail_count >= MAX_DETAILS_PER_RULE
            {
                break;
            }
            next_token = first_string(&details, &["NextToken"]);
            if next_token.is_none() {
                break;
            }
        }
        if detail_count == 0 {
            if let Some(compliance_type) = aggregate_type {
                compliance_items.push(LiveConfigComplianceItem {
                    config_rule_id: rule_name.clone(),
                    resource_id: None,
                    resource_type: None,
                    compliance_type,
                    region: Some(request.region.clone()),
                });
            }
        }
        if findings.len() >= request.max_findings.max(1) {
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
