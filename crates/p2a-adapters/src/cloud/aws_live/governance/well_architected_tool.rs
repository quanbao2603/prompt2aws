use p2a_ports::{
    CancellationCheck, LiveGovernanceScanRequest, LiveGovernanceSource, LiveGovernanceSourceReport,
    LiveGovernanceSourceStatus, PortError, WaImprovementItem, WaLensReviewSummary,
};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::super::client::{aws_percent_encode, AwsLiveConfig};
use super::super::wire::{call_rest_json_raw, RestJsonCall, WireContext};
use crate::shared::aws_sigv4::AwsCredentials;

const MAX_WORKLOADS: usize = 100;
const MAX_RESULTS_PER_PAGE: usize = 50;
const MAX_IMPROVEMENTS: usize = 100;
const MAX_PAGES: usize = 2;

fn array(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn next_token(value: &Value) -> Option<String> {
    string(value, "NextToken").filter(|token| !token.is_empty())
}

fn count_risk(value: &Value, risk: &str) -> usize {
    if let Some(count) = value
        .get("LensReview")
        .and_then(|review| review.get("RiskCounts"))
        .and_then(|counts| counts.get(risk))
        .and_then(Value::as_u64)
    {
        return count as usize;
    }
    let pillar_count = value
        .get("LensReview")
        .or(Some(value))
        .and_then(|review| review.get("PillarReviewSummaries"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pillar| {
            pillar
                .get("RiskCounts")
                .and_then(|counts| counts.get(risk))
                .and_then(Value::as_u64)
        })
        .map(|count| count as usize)
        .sum::<usize>();
    if pillar_count > 0 {
        return pillar_count;
    }
    value
        .get("PillarReviewSummaries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|pillar| {
            pillar
                .get("QuestionReviewSummaries")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter(|question| {
            question
                .get("Risk")
                .and_then(Value::as_str)
                .is_some_and(|value| value.eq_ignore_ascii_case(risk))
        })
        .count()
}

fn path_segment(value: &str) -> String {
    aws_percent_encode(value)
}

pub(super) async fn list_workloads(
    config: &AwsLiveConfig,
    creds: &AwsCredentials,
    request: &LiveGovernanceScanRequest,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<Value>, PortError> {
    let ctx = WireContext {
        config,
        creds,
        region: &request.region,
    };
    let mut workloads = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut payload = json!({ "MaxResults": MAX_RESULTS_PER_PAGE });
        if let Some(next) = token.as_deref() {
            payload["NextToken"] = json!(next);
        }
        let page = call_rest_json_raw(
            &ctx,
            RestJsonCall {
                service: "wellarchitected",
                sigv4_service: "wellarchitected",
                action: "ListWorkloads",
                method: Method::POST,
                path: "/workloadsSummaries",
                query: &BTreeMap::new(),
                payload: Some(payload.to_string()),
            },
            cancel,
        )
        .await?;
        workloads.extend(array(&page, "WorkloadSummaries"));
        token = next_token(&page);
        if token.is_none() || workloads.len() >= MAX_WORKLOADS {
            break;
        }
    }
    workloads.truncate(MAX_WORKLOADS);
    Ok(workloads)
}

async fn list_lens_reviews(
    ctx: &WireContext<'_>,
    workload_id: &str,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    call_rest_json_raw(
        ctx,
        RestJsonCall {
            service: "wellarchitected",
            sigv4_service: "wellarchitected",
            action: "ListLensReviews",
            method: Method::GET,
            path: &format!("/workloads/{}/lensReviews", path_segment(workload_id)),
            query: &BTreeMap::new(),
            payload: None,
        },
        cancel,
    )
    .await
}

async fn get_lens_review(
    ctx: &WireContext<'_>,
    workload_id: &str,
    lens_alias: &str,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    call_rest_json_raw(
        ctx,
        RestJsonCall {
            service: "wellarchitected",
            sigv4_service: "wellarchitected",
            action: "GetLensReview",
            method: Method::GET,
            path: &format!(
                "/workloads/{}/lensReviews/{}",
                path_segment(workload_id),
                path_segment(lens_alias)
            ),
            query: &BTreeMap::new(),
            payload: None,
        },
        cancel,
    )
    .await
}

async fn list_improvements(
    ctx: &WireContext<'_>,
    workload_id: &str,
    lens_alias: &str,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<Value>, PortError> {
    let mut improvements = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut query = BTreeMap::new();
        if let Some(next) = token.as_deref() {
            query.insert("NextToken", next.to_string());
        }
        let page = call_rest_json_raw(
            ctx,
            RestJsonCall {
                service: "wellarchitected",
                sigv4_service: "wellarchitected",
                action: "ListLensReviewImprovements",
                method: Method::GET,
                path: &format!(
                    "/workloads/{}/lensReviews/{}/improvements",
                    path_segment(workload_id),
                    path_segment(lens_alias)
                ),
                query: &query,
                payload: None,
            },
            cancel,
        )
        .await?;
        improvements.extend(array(&page, "ImprovementSummaries"));
        token = next_token(&page);
        if token.is_none() || improvements.len() >= MAX_IMPROVEMENTS {
            break;
        }
    }
    improvements.truncate(MAX_IMPROVEMENTS);
    Ok(improvements)
}

pub(super) async fn scan(
    config: &AwsLiveConfig,
    creds: &AwsCredentials,
    request: &LiveGovernanceScanRequest,
    cancel: &dyn CancellationCheck,
) -> Result<LiveGovernanceSourceReport, PortError> {
    let workloads = list_workloads(config, creds, request, cancel).await?;
    let Some(workload_id) = request.wa_workload_id.as_deref() else {
        return Ok(LiveGovernanceSourceReport {
            source: LiveGovernanceSource::WellArchitectedTool,
            status: LiveGovernanceSourceStatus::Connected,
            findings: Vec::new(),
            compliance_items: Vec::new(),
            wa_summary: None,
            error: Some(format!(
                "{} workload(s) available; choose a workload to load its lens review",
                workloads.len()
            )),
        });
    };

    let ctx = WireContext {
        config,
        creds,
        region: &request.region,
    };
    let lens_reviews = list_lens_reviews(&ctx, workload_id, cancel).await?;
    let lens_alias = request
        .wa_lens
        .clone()
        .or_else(|| {
            array(&lens_reviews, "LensReviewSummaries")
                .first()
                .and_then(|lens| string(lens, "LensAlias"))
        })
        .ok_or_else(|| PortError::not_configured("Well-Architected workload has no lens review"))?;
    let review = get_lens_review(&ctx, workload_id, &lens_alias, cancel).await?;
    let improvement_payloads = list_improvements(&ctx, workload_id, &lens_alias, cancel).await?;
    let improvements = improvement_payloads
        .iter()
        .map(|item| WaImprovementItem {
            question_id: string(item, "QuestionId").unwrap_or_default(),
            pillar_id: string(item, "PillarId").unwrap_or_default(),
            risk: string(item, "Risk").unwrap_or_else(|| "UNKNOWN".to_string()),
            question_title: string(item, "QuestionTitle"),
            improvement_plan_url: string(item, "ImprovementPlanUrl").or_else(|| {
                item.get("ImprovementPlans")
                    .and_then(Value::as_array)
                    .and_then(|plans| plans.first())
                    .and_then(|plan| string(plan, "ImprovementPlanUrl"))
            }),
        })
        .collect();
    let wa_summary = WaLensReviewSummary {
        workload_id: workload_id.to_string(),
        lens_alias,
        high_risk_count: count_risk(&review, "HIGH"),
        medium_risk_count: count_risk(&review, "MEDIUM"),
        none_risk_count: count_risk(&review, "NONE"),
        unanswered_count: count_risk(&review, "UNANSWERED"),
        improvements,
    };
    Ok(LiveGovernanceSourceReport {
        source: LiveGovernanceSource::WellArchitectedTool,
        status: LiveGovernanceSourceStatus::Connected,
        findings: Vec::new(),
        compliance_items: Vec::new(),
        wa_summary: Some(wa_summary),
        error: None,
    })
}
