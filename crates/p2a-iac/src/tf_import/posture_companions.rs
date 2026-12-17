//! Terraform HCL companion-resource posture wiring (S3 SSE/Lifecycle, SG rules, API GW v1/v2,
//! Lambda invoke/ESM/DLQ, WAFv2 associations, ALB listeners).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Edge, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::json;

use super::builder::ParsedTfResource;
use super::edge::{
    extract_hcl_list, extract_hcl_nested_f64, extract_hcl_nested_str, extract_hcl_nested_u64,
    find_ref_addr, push_edge_once,
};
use super::posture::{
    apply_apigw_throttle_values, apply_sg_ingress_posture, extract_named_hcl_blocks,
    insert_clean_str, normalize_apigw_auth_type, parse_explicit_bool,
    set_apigw_auth_preserving_strong,
};
use crate::descriptors::AwsResourceKey;
use crate::model_helpers::is_placeholder_value;

/// Returns `true` for Terraform companion posture resources folded into target nodes/containers.
pub(super) fn is_tf_posture_companion(rtype: &str) -> bool {
    matches!(
        rtype,
        "aws_s3_bucket_server_side_encryption_configuration"
            | "aws_s3_bucket_lifecycle_configuration"
            | "aws_api_gateway_method"
            | "aws_api_gateway_method_settings"
            | "aws_apigatewayv2_route"
            | "aws_lambda_function_event_invoke_config"
            | "aws_lambda_event_source_mapping"
            | "aws_wafv2_web_acl_association"
            | "aws_lb_listener"
            | "aws_alb_listener"
    )
}

/// Finds the first resource address in `addr_to_id` matching any of `tf_types` referenced in `body`.
pub(super) fn find_ref_addr_by_types<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    tf_types: &[&str],
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        let matches_ty = tf_types.iter().any(|ty| {
            addr.strip_prefix(ty)
                .is_some_and(|rest| rest.starts_with('.'))
        });
        if matches_ty && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}

/// Applies posture metadata from companion resources onto target containers and nodes.
pub(super) fn apply_posture_companion_wiring(
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    containers: &mut [Container],
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    for res in parsed_resources {
        match res.rtype.as_str() {
            "aws_s3_bucket_server_side_encryption_configuration" => {
                apply_s3_sse(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_s3_bucket_lifecycle_configuration" => apply_s3_lifecycle(res, addr_to_id, nodes),
            "aws_security_group_rule" | "aws_vpc_security_group_ingress_rule" => {
                apply_sg_rule(res, addr_to_id, containers);
            }
            "aws_api_gateway_method" | "aws_apigatewayv2_route" => {
                apply_apigw_route(res, addr_to_id, nodes);
            }
            "aws_api_gateway_method_settings" => {
                apply_apigw_method_settings(res, addr_to_id, nodes)
            }
            "aws_lambda_function_event_invoke_config" => {
                apply_lambda_invoke(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_lambda_event_source_mapping" => {
                apply_lambda_esm(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_lambda_function" => wire_lambda_dlq_edge(res, addr_to_id, edges, edge_seen),
            "aws_wafv2_web_acl_association" => {
                apply_waf_assoc(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_lb_listener" | "aws_alb_listener" => apply_lb_listener(res, addr_to_id, nodes),
            _ => {}
        }
    }
}

fn apply_s3_sse(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some((_, s3_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::S3Bucket) else {
        return;
    };
    if extract_hcl_nested_str(&res.body, "sse_algorithm").is_none()
        && !res.body.contains("apply_server_side_encryption_by_default")
    {
        return;
    }
    if let Some(s3) = nodes.iter_mut().find(|n| n.id == s3_id) {
        s3.metadata.insert("encrypted".to_string(), json!(true));
        if let Some(kms) = extract_hcl_nested_str(&res.body, "kms_master_key_id") {
            insert_clean_str(&mut s3.metadata, "kms_key_id", &kms, redactor);
        }
    }
    if let Some((_, kms_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::KmsKey) {
        push_edge_once(
            edges,
            edge_seen,
            &s3_id,
            &kms_id,
            Some("KMS encryption key"),
            EdgeRelation::Auth,
        );
    }
}

fn apply_s3_lifecycle(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some((_, s3_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::S3Bucket) else {
        return;
    };
    let (mut saw_en, mut saw_dis) = (false, false);
    for rule in extract_named_hcl_blocks(&res.body, "rule") {
        if let Some(status) = extract_hcl_nested_str(rule, "status") {
            if status.eq_ignore_ascii_case("Enabled") {
                saw_en = true;
            } else if status.eq_ignore_ascii_case("Disabled") {
                saw_dis = true;
            }
        } else if let Some(b) =
            extract_hcl_nested_str(rule, "enabled").and_then(|s| parse_explicit_bool(&s))
        {
            if b {
                saw_en = true;
            } else {
                saw_dis = true;
            }
        }
    }
    if let Some(s3) = nodes.iter_mut().find(|n| n.id == s3_id) {
        if saw_en {
            s3.metadata
                .insert("lifecycle_enabled".to_string(), json!(true));
        } else if saw_dis {
            s3.metadata
                .insert("lifecycle_enabled".to_string(), json!(false));
        }
    }
}

fn apply_sg_rule(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    containers: &mut [Container],
) {
    if res.rtype == "aws_security_group_rule"
        && !res
            .attrs
            .get("type")
            .is_some_and(|t| t.trim_matches('"').eq_ignore_ascii_case("ingress"))
    {
        return;
    }
    let Some((_, sg_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::SecurityGroup)
    else {
        return;
    };
    let mut cidrs = extract_hcl_list(&res.body, "cidr_blocks");
    cidrs.extend(extract_hcl_list(&res.body, "ipv6_cidr_blocks"));
    for key in ["cidr_ipv4", "cidr_ipv6"] {
        if let Some(c) = extract_hcl_nested_str(&res.body, key)
            .filter(|s| !s.is_empty() && !is_placeholder_value(s))
        {
            cidrs.push(c);
        }
    }
    let fp = extract_hcl_nested_u64(&res.body, "from_port");
    let tp = extract_hcl_nested_u64(&res.body, "to_port");
    let proto = extract_hcl_nested_str(&res.body, "protocol")
        .or_else(|| extract_hcl_nested_str(&res.body, "ip_protocol"));
    if let Some(sg) = containers.iter_mut().find(|c| c.id == sg_id) {
        apply_sg_ingress_posture(&mut sg.metadata, &cidrs, fp, tp, proto.as_deref());
    }
}

fn apply_apigw_route(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some((_, api_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &["aws_apigatewayv2_api", "aws_api_gateway_rest_api"],
    ) else {
        return;
    };
    let Some(canon) = res
        .attrs
        .get("authorization_type")
        .or_else(|| res.attrs.get("authorization"))
        .and_then(|s| normalize_apigw_auth_type(s))
    else {
        return;
    };
    if let Some(api) = nodes.iter_mut().find(|n| n.id == api_id) {
        set_apigw_auth_preserving_strong(&mut api.metadata, canon);
    }
}

fn apply_apigw_method_settings(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some((_, api_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &["aws_api_gateway_rest_api", "aws_apigatewayv2_api"],
    ) else {
        return;
    };
    if let Some(api) = nodes.iter_mut().find(|n| n.id == api_id) {
        apply_apigw_throttle_values(
            &mut api.metadata,
            extract_hcl_nested_f64(&res.body, "throttling_rate_limit"),
            extract_hcl_nested_u64(&res.body, "throttling_burst_limit"),
        );
    }
}

fn apply_lambda_invoke(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some((_, fn_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::LambdaFunction)
    else {
        return;
    };
    for fail_blk in extract_named_hcl_blocks(&res.body, "on_failure") {
        if let Some(dest) = extract_hcl_nested_str(fail_blk, "destination") {
            if let Some(fn_node) = nodes.iter_mut().find(|n| n.id == fn_id) {
                insert_clean_str(
                    &mut fn_node.metadata,
                    "on_failure_destination",
                    &dest,
                    redactor,
                );
            }
            if let Some((_, dst_id)) =
                find_ref_addr_by_types(fail_blk, addr_to_id, &["aws_sqs_queue", "aws_sns_topic"])
            {
                push_edge_once(
                    edges,
                    edge_seen,
                    &fn_id,
                    &dst_id,
                    Some("On-Failure Destination"),
                    EdgeRelation::EventTrigger,
                );
            }
        }
    }
}

fn apply_lambda_esm(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some((_, fn_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::LambdaFunction)
    else {
        return;
    };
    if let Some(fn_node) = nodes.iter_mut().find(|n| n.id == fn_id) {
        fn_node
            .metadata
            .insert("invocation_type".to_string(), json!("event_source_mapping"));
        for fail_blk in extract_named_hcl_blocks(&res.body, "on_failure") {
            if let Some(dest) = extract_hcl_nested_str(fail_blk, "destination_arn") {
                insert_clean_str(
                    &mut fn_node.metadata,
                    "on_failure_destination",
                    &dest,
                    redactor,
                );
            }
        }
    }
    if let Some((_, src_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &["aws_sqs_queue", "aws_dynamodb_table", "aws_kinesis_stream"],
    ) {
        push_edge_once(
            edges,
            edge_seen,
            &src_id,
            &fn_id,
            Some("Event Source Mapping"),
            EdgeRelation::EventTrigger,
        );
    }
}

fn wire_lambda_dlq_edge(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
) {
    let Some(fn_id) = addr_to_id.get(&res.addr) else {
        return;
    };
    for dlc in extract_named_hcl_blocks(&res.body, "dead_letter_config") {
        if let Some((_, dlq_id)) =
            find_ref_addr_by_types(dlc, addr_to_id, &["aws_sqs_queue", "aws_sns_topic"])
        {
            push_edge_once(
                edges,
                edge_seen,
                fn_id,
                &dlq_id,
                Some("DLQ"),
                EdgeRelation::EventTrigger,
            );
        }
    }
}

fn apply_waf_assoc(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some((_, target_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &[
            "aws_lb",
            "aws_alb",
            "aws_apigatewayv2_api",
            "aws_api_gateway_rest_api",
        ],
    ) else {
        return;
    };
    let waf_ref = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::WafV2WebAcl);
    let acl_val = waf_ref
        .as_ref()
        .map(|(addr, _)| (*addr).to_string())
        .or_else(|| {
            res.attrs
                .get("web_acl_arn")
                .map(|s| redactor.redact_text(s.trim_matches('"')).0)
                .filter(|s| !s.is_empty() && !is_placeholder_value(s))
        });
    if let Some(acl) = acl_val {
        if let Some(node) = nodes.iter_mut().find(|n| n.id == target_id) {
            node.metadata
                .insert("waf_web_acl_id".to_string(), json!(acl));
            node.metadata.insert("waf_enabled".to_string(), json!(true));
        }
    }
    if let Some((_, waf_id)) = waf_ref {
        push_edge_once(
            edges,
            edge_seen,
            &target_id,
            &waf_id,
            Some("WAF"),
            EdgeRelation::Traffic,
        );
    }
}

fn apply_lb_listener(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some((_, lb_id)) = find_ref_addr_by_types(&res.body, addr_to_id, &["aws_lb", "aws_alb"])
    else {
        return;
    };
    let Some(proto) = res.attrs.get("protocol").map(|s| s.trim_matches('"')) else {
        return;
    };
    let https_only = if proto.eq_ignore_ascii_case("HTTPS") || proto.eq_ignore_ascii_case("TLS") {
        Some(true)
    } else if proto.eq_ignore_ascii_case("HTTP") {
        Some(res.body.contains("redirect") && res.body.contains("HTTPS"))
    } else {
        None
    };
    if let Some(val) = https_only {
        if let Some(lb) = nodes.iter_mut().find(|n| n.id == lb_id) {
            if val || lb.metadata.get("https_only") != Some(&json!(true)) {
                lb.metadata.insert("https_only".to_string(), json!(val));
            }
        }
    }
}
