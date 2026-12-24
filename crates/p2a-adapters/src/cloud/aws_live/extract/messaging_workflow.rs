//! Extraction helpers for AWS messaging, event, workflow, and GraphQL discovery actions
//! (SQS, SNS, EventBridge, Step Functions, AppSync).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::accumulator::{array_at, insert_str_attr, str_field, ExtractionAccumulator};

pub(super) fn extract_sqs_queues(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for q in array_at(
        val,
        &[
            &["QueueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "queueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "QueueUrls"],
            &["ListQueuesResponse", "ListQueuesResult", "QueueUrl"],
        ],
    )
    .into_iter()
    .flatten()
    {
        if let Some(url) = q.as_str().filter(|s| !s.is_empty()) {
            let name = url.rsplit('/').next().unwrap_or(url).to_string();
            acc.push_ext(
                url.to_string(),
                Some(url.to_string()),
                ("sqs", "sqs", "queue"),
                name,
                BTreeMap::new(),
            );
        }
    }
}

pub(super) fn extract_sns_topics(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for topic in array_at(
        val,
        &[
            &["Topics"],
            &["ListTopicsResponse", "ListTopicsResult", "topics"],
            &["ListTopicsResponse", "ListTopicsResult", "Topics", "member"],
            &["ListTopicsResponse", "ListTopicsResult", "Topics"],
        ],
    )
    .into_iter()
    .flatten()
    {
        let Some(arn) = str_field(topic, &["TopicArn", "topicArn"]) else {
            continue;
        };
        let name = arn.rsplit(':').next().unwrap_or(arn).to_string();
        acc.push_ext(
            arn.to_string(),
            Some(arn.to_string()),
            ("sns", "sns", "topic"),
            name,
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_eventbridge_buses(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for bus in array_at(val, &[&["EventBuses"]]).into_iter().flatten() {
        let name = str_field(bus, &["Name", "name"]).unwrap_or_default();
        let arn = str_field(bus, &["Arn", "arn"]).map(str::to_string);
        if name.is_empty() && arn.is_none() {
            continue;
        }
        let id = arn.clone().unwrap_or_else(|| format!("eb:{name}"));
        let label = if name.is_empty() {
            id.rsplit('/').next().unwrap_or(&id)
        } else {
            name
        }
        .to_string();
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "kms_key_id",
            str_field(bus, &["KmsKeyIdentifier", "kmsKeyIdentifier"]),
        );
        acc.push_ext(id, arn, ("eventbridge", "eventbridge", "bus"), label, attrs);
    }
}

pub(super) fn extract_stepfunctions_state_machines(
    acc: &mut ExtractionAccumulator<'_>,
    val: &Value,
) {
    for sm in array_at(val, &[&["stateMachines"], &["StateMachines"]])
        .into_iter()
        .flatten()
    {
        let Some(arn) = str_field(sm, &["stateMachineArn", "StateMachineArn"]) else {
            continue;
        };
        let name = str_field(sm, &["name", "Name"])
            .unwrap_or_else(|| arn.rsplit(':').next().unwrap_or(arn))
            .to_string();
        acc.push_ext(
            arn.to_string(),
            Some(arn.to_string()),
            ("stepfunctions", "sfn", "state_machine"),
            name,
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_appsync_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for api in array_at(val, &[&["graphqlApis"], &["GraphqlApis"]])
        .into_iter()
        .flatten()
    {
        let id = str_field(api, &["apiId", "ApiId"]).unwrap_or_default();
        let arn = str_field(api, &["arn", "Arn"]).map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let res_id = arn.clone().unwrap_or_else(|| format!("appsync:{id}"));
        let name = str_field(api, &["name", "Name"])
            .unwrap_or(if id.is_empty() { &res_id } else { id })
            .to_string();
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "authorizer_type",
            str_field(api, &["authenticationType", "AuthenticationType"]),
        );
        if let Some(acl) = str_field(api, &["wafWebAclArn", "WafWebAclArn"]) {
            attrs.insert("waf_web_acl_id".to_string(), json!(acl));
            attrs.insert("waf_enabled".to_string(), json!(true));
        }
        acc.push_ext(
            res_id,
            arn,
            ("appsync", "appsync", "graphql_api"),
            name,
            attrs,
        );
    }
}
