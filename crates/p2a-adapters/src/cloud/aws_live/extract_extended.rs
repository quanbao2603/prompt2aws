//! Extraction helpers for extended AWS application-integration, API, and identity discovery
//! actions (API Gateway v2, Cognito, EventBridge, Step Functions, AppSync).

use std::collections::BTreeMap;

use p2a_ports::DiscoveredResource;
use serde_json::Value;

use super::discovery_extract::ExtractionAccumulator;

fn make_extended_resource(
    resource_id: String,
    arn: Option<String>,
    resource_kind: &str,
    catalog_entry_id: &str,
    name: String,
    region: &str,
) -> DiscoveredResource {
    DiscoveredResource {
        resource_id,
        arn,
        resource_kind: resource_kind.to_string(),
        catalog_entry_id: Some(catalog_entry_id.to_string()),
        name,
        region: region.to_string(),
        vpc_id: None,
        subnet_id: None,
        is_public_subnet: None,
        tags: BTreeMap::new(),
        attributes: BTreeMap::new(),
    }
}

pub(super) fn extract_apigateway_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = val
        .get("items")
        .or_else(|| val.get("Items"))
        .or_else(|| val.get("Apis"))
        .and_then(Value::as_array);
    for api in items.into_iter().flatten() {
        let id = api
            .get("apiId")
            .or_else(|| api.get("ApiId"))
            .or_else(|| api.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = api
            .get("name")
            .or_else(|| api.get("Name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        acc.push_resource(make_extended_resource(
            format!("apigw:{id}"),
            Some(format!("arn:aws:apigateway:{}::/apis/{id}", acc.region)),
            "apigateway",
            "service:networking-content-delivery:amazon-api-gateway",
            name,
            acc.region,
        ));
    }
}

pub(super) fn extract_cognito_user_pools(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for pool in val
        .get("UserPools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = pool
            .get("Id")
            .or_else(|| pool.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let name = pool
            .get("Name")
            .or_else(|| pool.get("name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        acc.push_resource(make_extended_resource(
            format!("cognito:{id}"),
            Some(format!("arn:aws:cognito-idp:{}::userpool/{id}", acc.region)),
            "cognito",
            "service:security-identity:amazon-cognito",
            name,
            acc.region,
        ));
    }
}

pub(super) fn extract_eventbridge_buses(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for bus in val
        .get("EventBuses")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = bus
            .get("Name")
            .or_else(|| bus.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arn = bus
            .get("Arn")
            .or_else(|| bus.get("arn"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let id = arn.clone().unwrap_or_else(|| format!("eb:{name}"));
        if name.is_empty() && arn.is_none() {
            continue;
        }
        let label = if name.is_empty() {
            id.rsplit('/').next().unwrap_or(&id).to_string()
        } else {
            name.to_string()
        };
        acc.push_resource(make_extended_resource(
            id,
            arn,
            "eventbridge",
            "service:application-integration:amazon-eventbridge",
            label,
            acc.region,
        ));
    }
}

pub(super) fn extract_stepfunctions_state_machines(
    acc: &mut ExtractionAccumulator<'_>,
    val: &Value,
) {
    let items = val
        .get("stateMachines")
        .or_else(|| val.get("StateMachines"))
        .and_then(Value::as_array);
    for sm in items.into_iter().flatten() {
        let arn = sm
            .get("stateMachineArn")
            .or_else(|| sm.get("StateMachineArn"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if arn.is_empty() {
            continue;
        }
        let name = sm
            .get("name")
            .or_else(|| sm.get("Name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| arn.rsplit(':').next().unwrap_or(arn))
            .to_string();
        acc.push_resource(make_extended_resource(
            arn.to_string(),
            Some(arn.to_string()),
            "stepfunctions",
            "service:application-integration:aws-step-functions",
            name,
            acc.region,
        ));
    }
}

pub(super) fn extract_appsync_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = val
        .get("graphqlApis")
        .or_else(|| val.get("GraphqlApis"))
        .and_then(Value::as_array);
    for api in items.into_iter().flatten() {
        let id = api
            .get("apiId")
            .or_else(|| api.get("ApiId"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arn = api
            .get("arn")
            .or_else(|| api.get("Arn"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let res_id = arn.clone().unwrap_or_else(|| format!("appsync:{id}"));
        let name = api
            .get("name")
            .or_else(|| api.get("Name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(if id.is_empty() { &res_id } else { id })
            .to_string();
        acc.push_resource(make_extended_resource(
            res_id,
            arn,
            "appsync",
            "service:application-integration:aws-appsync",
            name,
            acc.region,
        ));
    }
}
