use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::builder::ParsedTfResource;
use crate::hcl_emit::is_placeholder_value;

pub(super) fn is_edge_genai_companion_type(rtype: &str) -> bool {
    matches!(
        rtype,
        "aws_cloudfront_origin_access_control"
            | "aws_s3_bucket_public_access_block"
            | "aws_s3_bucket_policy"
            | "aws_apigatewayv2_authorizer"
            | "aws_apigatewayv2_stage"
            | "aws_eks_node_group"
            | "aws_bedrock_guardrail"
            | "aws_bedrock_model_invocation_logging_configuration"
    )
}

pub(super) fn enrich_edge_genai_tf_metadata(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match res.rtype.as_str() {
        "aws_subnet" => {
            if let Some(az) = res.attrs.get("availability_zone") {
                let (safe_az, _) = redactor.redact_text(az.trim_matches('"'));
                if !safe_az.is_empty() && !is_placeholder_value(&safe_az) {
                    metadata.insert("availability_zone".to_string(), json!(safe_az));
                }
            }
        }
        "aws_cloudfront_distribution" => {
            if let Some(acl) = extract_hcl_nested_str(&res.body, "web_acl_id") {
                let (safe, _) = redactor.redact_text(&acl);
                if !safe.contains("aws_wafv2_web_acl.") && !is_placeholder_value(&safe) {
                    metadata.insert("waf_web_acl_id".to_string(), json!(safe));
                    metadata.insert("waf_enabled".to_string(), json!(true));
                }
            }
            if let Some(oac) = extract_hcl_nested_str(&res.body, "origin_access_control_id") {
                let (safe, _) = redactor.redact_text(&oac);
                if !safe.contains("aws_cloudfront_origin_access_control.")
                    && !is_placeholder_value(&safe)
                {
                    metadata.insert("origin_access_control".to_string(), json!(safe));
                    metadata.insert("oac_enabled".to_string(), json!(true));
                }
            }
            if let Some(dom) = extract_hcl_nested_str(&res.body, "domain_name") {
                if !dom.contains("aws_s3_bucket.") && !is_placeholder_value(&dom) {
                    let (safe, _) = redactor.redact_text(&dom);
                    metadata.insert("origin_domain_name".to_string(), json!(safe));
                }
            }
        }
        "aws_ecs_service" | "aws_eks_cluster" => {
            if let Some(dc) = extract_hcl_nested_u64(&res.body, "desired_count") {
                metadata.insert("desired_count".to_string(), json!(dc));
            }
            let subs: Vec<_> = extract_hcl_list(&res.body, "subnet_ids")
                .into_iter()
                .chain(extract_hcl_list(&res.body, "subnets"))
                .collect();
            if !subs.is_empty() {
                metadata.insert("subnet_ids".to_string(), json!(subs));
            }
        }
        "aws_ecs_cluster" => {
            if let Some(dc) = extract_hcl_nested_u64(&res.body, "desired_count") {
                metadata.insert("desired_count".to_string(), json!(dc));
            }
        }
        _ => {}
    }
}

pub(super) fn apply_edge_companion_wiring(
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    for res in parsed_resources {
        match res.rtype.as_str() {
            "aws_s3_bucket_public_access_block" => {
                if let Some((_, s3_id)) = find_ref_addr(&res.body, addr_to_id, "aws_s3_bucket.") {
                    let b_acls = extract_hcl_nested_bool(&res.body, "block_public_acls");
                    let b_pol = extract_hcl_nested_bool(&res.body, "block_public_policy");
                    let r_pub = extract_hcl_nested_bool(&res.body, "restrict_public_buckets");
                    let enabled =
                        b_acls == Some(true) && b_pol == Some(true) && r_pub.unwrap_or(true);
                    if let Some(n) = nodes.iter_mut().find(|n| n.id == s3_id) {
                        n.metadata
                            .insert("public_access_block".to_string(), json!(enabled));
                    }
                }
            }
            "aws_s3_bucket_policy" => {
                apply_s3_bucket_policy(res, addr_to_id, nodes, edges, edge_seen);
            }
            "aws_cloudfront_origin_access_control" => {
                apply_cloudfront_oac(res, parsed_resources, addr_to_id, nodes, redactor);
            }
            "aws_apigatewayv2_authorizer" => {
                apply_apigw_authorizer(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_apigatewayv2_stage" => {
                apply_apigw_stage(res, addr_to_id, nodes);
            }
            _ => {}
        }
    }

    for res in parsed_resources {
        if res.rtype == "aws_cloudfront_distribution" {
            if let Some(cf_id) = addr_to_id.get(&res.addr) {
                if let Some((waf_addr, waf_id)) =
                    find_ref_addr(&res.body, addr_to_id, "aws_wafv2_web_acl.")
                {
                    if let Some(cf_node) = nodes.iter_mut().find(|n| n.id == *cf_id) {
                        cf_node
                            .metadata
                            .insert("waf_enabled".to_string(), json!(true));
                        cf_node
                            .metadata
                            .insert("waf_web_acl_id".to_string(), json!(waf_addr));
                    }
                    push_edge_once(
                        edges,
                        edge_seen,
                        cf_id,
                        &waf_id,
                        None,
                        EdgeRelation::Traffic,
                    );
                }
            }
        }
    }
}

fn apply_s3_bucket_policy(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
) {
    let Some((_, s3_id)) = find_ref_addr(&res.body, addr_to_id, "aws_s3_bucket.") else {
        return;
    };
    if let Some(s3_node) = nodes.iter_mut().find(|n| n.id == s3_id) {
        if res.body.contains("cloudfront.amazonaws.com") || res.body.contains("AWS:SourceArn") {
            s3_node
                .metadata
                .insert("oac_bucket_policy".to_string(), json!(true));
        }
    }
    if let Some((_, cf_id)) = find_ref_addr(&res.body, addr_to_id, "aws_cloudfront_distribution.") {
        push_edge_once(
            edges,
            edge_seen,
            &cf_id,
            &s3_id,
            None,
            EdgeRelation::Traffic,
        );
    }
}

fn apply_cloudfront_oac(
    res: &ParsedTfResource,
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let oac_name = res
        .attrs
        .get("name")
        .map(|s| redactor.redact_text(s.trim_matches('"')).0)
        .filter(|s| !is_placeholder_value(s))
        .unwrap_or_else(|| res.rname.clone());

    for cf_res in parsed_resources {
        if cf_res.rtype == "aws_cloudfront_distribution" && cf_res.body.contains(&res.addr) {
            if let Some(cf_id) = addr_to_id.get(&cf_res.addr) {
                if let Some(cf_node) = nodes.iter_mut().find(|n| n.id == *cf_id) {
                    cf_node
                        .metadata
                        .insert("oac_enabled".to_string(), json!(true));
                    cf_node
                        .metadata
                        .insert("origin_access_control".to_string(), json!(oac_name.clone()));
                }
            }
        }
    }
}

fn apply_apigw_authorizer(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some((_, api_id)) = find_ref_addr(&res.body, addr_to_id, "aws_apigatewayv2_api.") else {
        return;
    };
    let cog_peer = find_ref_addr(&res.body, addr_to_id, "aws_cognito_user_pool.");
    let lam_peer = find_ref_addr(&res.body, addr_to_id, "aws_lambda_function.");
    let raw_type = res
        .attrs
        .get("authorizer_type")
        .map(|s| s.trim_matches('"').to_ascii_uppercase());
    let canon_type = if cog_peer.is_some() {
        "COGNITO".to_string()
    } else if raw_type.as_deref() == Some("REQUEST") || lam_peer.is_some() {
        "LAMBDA".to_string()
    } else {
        raw_type.unwrap_or_else(|| "JWT".to_string())
    };
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == api_id) {
        api_node
            .metadata
            .insert("authorizer_type".to_string(), json!(canon_type));
        if let Some(iss) = extract_hcl_nested_str(&res.body, "issuer") {
            if !iss.contains("aws_cognito_user_pool.") {
                let (safe, _) = redactor.redact_text(&iss);
                api_node
                    .metadata
                    .insert("jwt_issuer".to_string(), json!(safe));
            }
        }
        let aud = extract_hcl_list(&res.body, "audience");
        if !aud.is_empty() {
            api_node
                .metadata
                .insert("jwt_audience".to_string(), json!(aud));
        }
        if let Some(uri) = extract_hcl_nested_str(&res.body, "authorizer_uri") {
            if !uri.contains("aws_lambda_function.") {
                let (safe, _) = redactor.redact_text(&uri);
                api_node
                    .metadata
                    .insert("authorizer_uri".to_string(), json!(safe));
            }
        }
    }
    if let Some((_, cid)) = cog_peer {
        push_edge_once(
            edges,
            edge_seen,
            &api_id,
            &cid,
            Some("Cognito Authorizer"),
            EdgeRelation::Auth,
        );
    }
    if let Some((_, lid)) = lam_peer {
        push_edge_once(
            edges,
            edge_seen,
            &api_id,
            &lid,
            Some("Lambda Authorizer"),
            EdgeRelation::Auth,
        );
    }
}

fn apply_apigw_stage(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some((_, api_id)) = find_ref_addr(&res.body, addr_to_id, "aws_apigatewayv2_api.") else {
        return;
    };
    let rate = extract_hcl_nested_f64(&res.body, "throttling_rate_limit");
    let burst = extract_hcl_nested_u64(&res.body, "throttling_burst_limit");
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == api_id) {
        if let Some(r) = rate.filter(|v| *v > 0.0) {
            api_node
                .metadata
                .insert("throttling_rate_limit".to_string(), json!(r));
            api_node
                .metadata
                .insert("throttling_enabled".to_string(), json!(true));
        }
        if let Some(b) = burst.filter(|v| *v > 0) {
            api_node
                .metadata
                .insert("throttling_burst_limit".to_string(), json!(b));
            api_node
                .metadata
                .insert("throttling_enabled".to_string(), json!(true));
        }
    }
}

pub(super) fn find_ref_addr<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    prefix: &str,
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        if addr.starts_with(prefix) && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}

pub(super) fn push_edge_once(
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    from: &str,
    to: &str,
    label: Option<&str>,
    relation: EdgeRelation,
) {
    if from != to && edge_seen.insert((from.to_string(), to.to_string())) {
        edges.push(Edge {
            id: super::sanitize_stable_id("e_", &format!("{from}_{to}")),
            from: from.to_string(),
            to: to.to_string(),
            label: label.map(str::to_string),
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(relation),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        });
    }
}

pub(super) fn extract_hcl_nested_str(body: &str, key: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rhs) = rest.strip_prefix('=') else {
            continue;
        };
        let cleaned = rhs.trim().trim_end_matches(',').trim_matches('"').trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn extract_hcl_nested_bool(body: &str, key: &str) -> Option<bool> {
    match extract_hcl_nested_str(body, key)?.as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(super) fn extract_hcl_nested_u64(body: &str, key: &str) -> Option<u64> {
    extract_hcl_nested_str(body, key)?.parse::<u64>().ok()
}

fn extract_hcl_nested_f64(body: &str, key: &str) -> Option<f64> {
    extract_hcl_nested_str(body, key)?.parse::<f64>().ok()
}

pub(super) fn extract_hcl_list(body: &str, key: &str) -> Vec<String> {
    let mut collecting = false;
    let mut buf = String::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if !collecting {
            let Some(rest) = trimmed.strip_prefix(key) else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(rhs) = rest.strip_prefix('=') else {
                continue;
            };
            if let Some(idx) = rhs.find('[') {
                collecting = true;
                buf.push_str(&rhs[idx + 1..]);
                if buf.contains(']') {
                    break;
                }
            }
        } else {
            buf.push(' ');
            buf.push_str(trimmed);
            if trimmed.contains(']') {
                break;
            }
        }
    }
    let slice = buf.split(']').next().unwrap_or("");
    slice
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
