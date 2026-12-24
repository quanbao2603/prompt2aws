//! Companion-resource posture correlation for Terraform `show -json` imports.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::json_posture::{
    copy_clean_str, first_block_obj, resolve_json_subnet_azs, str_list_field,
};
use super::posture::{
    apply_apigw_throttle_values, apply_sg_ingress_posture, evaluate_s3_pab_flags, insert_clean_str,
    normalize_apigw_auth_type, set_apigw_auth_preserving_strong,
};

/// Applies Terraform JSON companion resources onto target nodes and containers.
pub(crate) fn apply_tf_json_companions(
    companions: &[&Value],
    containers: &mut [Container],
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    for res in companions {
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or_default();
        let Some(vals) = res.get("values").and_then(Value::as_object) else {
            continue;
        };
        let deps = depends_on_addrs(res);
        match rtype {
            "aws_s3_bucket_public_access_block" => apply_s3_pab_json(vals, &deps, nodes),
            "aws_s3_bucket_server_side_encryption_configuration" => {
                apply_s3_sse_json(vals, &deps, nodes, redactor);
            }
            "aws_s3_bucket_lifecycle_configuration" => apply_s3_lifecycle_json(vals, &deps, nodes),
            "aws_s3_bucket_policy" => apply_s3_policy_json(vals, &deps, nodes),
            "aws_security_group_rule" | "aws_vpc_security_group_ingress_rule" => {
                apply_sg_rule_json(rtype, vals, &deps, containers);
            }
            "aws_apigatewayv2_authorizer" | "aws_api_gateway_authorizer" => {
                apply_apigw_auth_json(vals, &deps, nodes);
            }
            "aws_apigatewayv2_route" | "aws_api_gateway_method" => {
                apply_apigw_route_json(vals, &deps, nodes);
            }
            "aws_apigatewayv2_stage"
            | "aws_api_gateway_method_settings"
            | "aws_api_gateway_stage" => {
                apply_apigw_throttle_json(vals, &deps, nodes);
            }
            "aws_lambda_function_event_invoke_config" => {
                apply_lambda_invoke_json(vals, &deps, nodes, redactor);
            }
            "aws_lambda_event_source_mapping" => {
                apply_lambda_esm_json(vals, &deps, nodes, redactor);
            }
            "aws_eks_node_group" => apply_eks_nodegroup_json(vals, &deps, nodes),
            "aws_wafv2_web_acl_association" => apply_waf_assoc_json(vals, &deps, nodes, redactor),
            "aws_bedrock_model_invocation_logging_configuration" => {
                apply_bedrock_logging_json(vals, nodes, redactor);
            }
            _ => {}
        }
    }
    resolve_json_subnet_azs(containers, nodes);
}

fn depends_on_addrs(res: &Value) -> BTreeSet<String> {
    res.get("depends_on")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn matches_addr_or_field(
    meta: &BTreeMap<String, Value>,
    deps: &BTreeSet<String>,
    field_key: &str,
    expected: Option<&str>,
) -> bool {
    meta.get("terraform_address")
        .and_then(Value::as_str)
        .is_some_and(|a| deps.contains(a))
        || expected.is_some_and(|v| meta.get(field_key).and_then(Value::as_str) == Some(v))
}

fn find_s3_mut<'a>(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &'a mut [Node],
) -> Option<&'a mut Node> {
    let bucket = vals.get("bucket").and_then(Value::as_str);
    nodes.iter_mut().find(|n| {
        n.metadata.get("terraform_type").and_then(Value::as_str) == Some("aws_s3_bucket")
            && (matches_addr_or_field(&n.metadata, deps, "bucket", bucket)
                || matches_addr_or_field(&n.metadata, deps, "id", bucket))
    })
}

fn apply_s3_pab_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let pab = evaluate_s3_pab_flags(
        vals.get("block_public_acls").and_then(Value::as_bool),
        vals.get("block_public_policy").and_then(Value::as_bool),
        vals.get("ignore_public_acls").and_then(Value::as_bool),
        vals.get("restrict_public_buckets").and_then(Value::as_bool),
    );
    if let (Some(enabled), Some(s3)) = (pab, find_s3_mut(vals, deps, nodes)) {
        s3.metadata
            .insert("public_access_block".to_string(), json!(enabled));
    }
}

fn apply_s3_sse_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let Some(def) = first_block_obj(vals, "rule")
        .and_then(|r| first_block_obj(r, "apply_server_side_encryption_by_default"))
    else {
        return;
    };
    if let Some(s3) = find_s3_mut(vals, deps, nodes) {
        s3.metadata.insert("encrypted".to_string(), json!(true));
        copy_clean_str(
            def,
            "kms_master_key_id",
            "kms_key_id",
            &mut s3.metadata,
            redactor,
        );
    }
}

fn apply_s3_lifecycle_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let Some(rules) = vals.get("rule").and_then(Value::as_array) else {
        return;
    };
    let saw_en = rules.iter().any(|r| {
        r.get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("Enabled"))
    });
    let saw_dis = rules.iter().any(|r| {
        r.get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("Disabled"))
    });
    if let Some(s3) = find_s3_mut(vals, deps, nodes) {
        if saw_en {
            s3.metadata
                .insert("lifecycle_enabled".to_string(), json!(true));
        } else if saw_dis {
            s3.metadata
                .insert("lifecycle_enabled".to_string(), json!(false));
        }
    }
}

fn apply_s3_policy_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let pol = vals
        .get("policy")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if pol.contains("cloudfront.amazonaws.com") || pol.contains("AWS:SourceArn") {
        if let Some(s3) = find_s3_mut(vals, deps, nodes) {
            s3.metadata
                .insert("oac_bucket_policy".to_string(), json!(true));
        }
    }
}

fn apply_sg_rule_json(
    rtype: &str,
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    containers: &mut [Container],
) {
    if rtype == "aws_security_group_rule"
        && vals
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(|t| !t.eq_ignore_ascii_case("ingress"))
    {
        return;
    }
    let sg_id = vals.get("security_group_id").and_then(Value::as_str);
    let Some(sg) = containers
        .iter_mut()
        .find(|c| matches_addr_or_field(&c.metadata, deps, "id", sg_id))
    else {
        return;
    };
    let val_obj = Value::Object(vals.clone());
    let mut cidrs = str_list_field(&val_obj, "cidr_blocks");
    cidrs.extend(str_list_field(&val_obj, "ipv6_cidr_blocks"));
    for k in ["cidr_ipv4", "cidr_ipv6"] {
        if let Some(s) = vals
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cidrs.push(s.to_string());
        }
    }
    apply_sg_ingress_posture(
        &mut sg.metadata,
        &cidrs,
        vals.get("from_port").and_then(Value::as_u64),
        vals.get("to_port").and_then(Value::as_u64),
        vals.get("protocol")
            .or_else(|| vals.get("ip_protocol"))
            .and_then(Value::as_str),
    );
}

fn find_apigw_mut<'a>(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &'a mut [Node],
) -> Option<&'a mut Node> {
    let api_id = vals
        .get("api_id")
        .or_else(|| vals.get("rest_api_id"))
        .and_then(Value::as_str);
    nodes.iter_mut().find(|n| {
        matches!(
            n.metadata.get("terraform_type").and_then(Value::as_str),
            Some("aws_apigatewayv2_api" | "aws_api_gateway_rest_api")
        ) && matches_addr_or_field(&n.metadata, deps, "id", api_id)
    })
}

fn apply_apigw_auth_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let Some(canon) = vals
        .get("authorizer_type")
        .or_else(|| vals.get("type"))
        .and_then(Value::as_str)
        .and_then(normalize_apigw_auth_type)
    else {
        return;
    };
    if let Some(api) = find_apigw_mut(vals, deps, nodes) {
        api.metadata
            .insert("authorizer_type".to_string(), json!(canon));
    }
}

fn apply_apigw_route_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let Some(canon) = vals
        .get("authorization_type")
        .or_else(|| vals.get("authorization"))
        .and_then(Value::as_str)
        .and_then(normalize_apigw_auth_type)
    else {
        return;
    };
    if let Some(api) = find_apigw_mut(vals, deps, nodes) {
        set_apigw_auth_preserving_strong(&mut api.metadata, canon);
    }
}

fn apply_apigw_throttle_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let settings = first_block_obj(vals, "default_route_settings")
        .or_else(|| first_block_obj(vals, "settings"))
        .unwrap_or(vals);
    if let Some(api) = find_apigw_mut(vals, deps, nodes) {
        apply_apigw_throttle_values(
            &mut api.metadata,
            settings
                .get("throttling_rate_limit")
                .and_then(Value::as_f64),
            settings
                .get("throttling_burst_limit")
                .and_then(Value::as_u64),
        );
    }
}

fn find_lambda_mut<'a>(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &'a mut [Node],
) -> Option<&'a mut Node> {
    let fn_name = vals.get("function_name").and_then(Value::as_str);
    nodes.iter_mut().find(|n| {
        n.metadata.get("terraform_type").and_then(Value::as_str) == Some("aws_lambda_function")
            && (matches_addr_or_field(&n.metadata, deps, "function_name", fn_name)
                || matches_addr_or_field(&n.metadata, deps, "arn", fn_name))
    })
}

fn apply_lambda_invoke_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let Some(raw_dest) = first_block_obj(vals, "destination_config")
        .and_then(|d| first_block_obj(d, "on_failure"))
        .and_then(|f| f.get("destination"))
        .and_then(Value::as_str)
    else {
        return;
    };
    if let Some(lam) = find_lambda_mut(vals, deps, nodes) {
        insert_clean_str(
            &mut lam.metadata,
            "on_failure_destination",
            raw_dest,
            redactor,
        );
    }
}

fn apply_lambda_esm_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let Some(lam) = find_lambda_mut(vals, deps, nodes) else {
        return;
    };
    lam.metadata
        .insert("invocation_type".to_string(), json!("event_source_mapping"));
    if let Some(dest) = first_block_obj(vals, "destination_config")
        .and_then(|d| first_block_obj(d, "on_failure"))
        .and_then(|f| f.get("destination_arn"))
        .and_then(Value::as_str)
    {
        insert_clean_str(&mut lam.metadata, "on_failure_destination", dest, redactor);
    }
}

fn apply_eks_nodegroup_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
) {
    let cluster = vals.get("cluster_name").and_then(Value::as_str);
    let Some(eks) = nodes.iter_mut().find(|n| {
        n.metadata.get("terraform_type").and_then(Value::as_str) == Some("aws_eks_cluster")
            && (n
                .metadata
                .get("terraform_address")
                .and_then(Value::as_str)
                .is_some_and(|a| deps.contains(a))
                || cluster.is_some_and(|c| {
                    n.metadata.get("id").and_then(Value::as_str) == Some(c) || n.label == c
                }))
    }) else {
        return;
    };
    if let Some(dc) = first_block_obj(vals, "scaling_config")
        .and_then(|s| s.get("desired_size"))
        .and_then(Value::as_u64)
    {
        eks.metadata.insert("desired_count".to_string(), json!(dc));
    }
    if !eks.metadata.contains_key("subnet_ids") {
        let subs = str_list_field(&Value::Object(vals.clone()), "subnet_ids");
        if !subs.is_empty() {
            eks.metadata.insert("subnet_ids".to_string(), json!(subs));
        }
    }
}

fn apply_waf_assoc_json(
    vals: &serde_json::Map<String, Value>,
    deps: &BTreeSet<String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let Some(acl) = vals.get("web_acl_arn").and_then(Value::as_str) else {
        return;
    };
    let res_arn = vals.get("resource_arn").and_then(Value::as_str);
    if let Some(target) = nodes.iter_mut().find(|n| {
        n.metadata
            .get("terraform_address")
            .and_then(Value::as_str)
            .is_some_and(|a| deps.contains(a))
            || res_arn.is_some_and(|a| n.metadata.get("arn").and_then(Value::as_str) == Some(a))
    }) {
        if insert_clean_str(&mut target.metadata, "waf_web_acl_id", acl, redactor) {
            target
                .metadata
                .insert("waf_enabled".to_string(), json!(true));
        }
    }
}

fn apply_bedrock_logging_json(
    vals: &serde_json::Map<String, Value>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let dest = first_block_obj(vals, "logging_config")
        .and_then(|c| {
            first_block_obj(c, "cloudwatch_config")
                .and_then(|cw| cw.get("log_group_name"))
                .or_else(|| first_block_obj(c, "s3_config").and_then(|s3| s3.get("bucket_name")))
        })
        .and_then(Value::as_str);
    for n in nodes.iter_mut().filter(|n| {
        n.catalog_ref
            .as_ref()
            .is_some_and(|c| c.slug == "amazon-bedrock")
    }) {
        n.metadata
            .insert("invocation_logging_enabled".to_string(), json!(true));
        if let Some(raw) = dest {
            insert_clean_str(&mut n.metadata, "logging_destination", raw, redactor);
        }
    }
}
