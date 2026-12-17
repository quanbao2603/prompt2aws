use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::builder::ParsedTfResource;
use super::posture::{
    apply_apigw_throttle_values, evaluate_s3_pab_flags, normalize_apigw_auth_type,
};
use super::posture_companions::find_ref_addr_by_types;
use crate::descriptors::{addr_is_resource, by_tf_type, AwsResourceKey};
use crate::model_helpers::{is_placeholder_value, sanitize_stable_id};

pub(super) fn enrich_edge_genai_tf_metadata(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match by_tf_type(res.rtype.as_str()).map(|d| d.key) {
        Some(AwsResourceKey::Subnet) => {
            if let Some(az) = res.attrs.get("availability_zone") {
                let (safe_az, _) = redactor.redact_text(az.trim_matches('"'));
                if !safe_az.is_empty() && !is_placeholder_value(&safe_az) {
                    metadata.insert("availability_zone".to_string(), json!(safe_az));
                }
            }
        }
        Some(AwsResourceKey::CloudFrontDistribution) => {
            let waf_prefix = format!("{}.", AwsResourceKey::WafV2WebAcl.tf_type());
            let oac_prefix = format!("{}.", AwsResourceKey::CloudFrontOac.tf_type());
            let s3_prefix = format!("{}.", AwsResourceKey::S3Bucket.tf_type());
            if let Some(acl) = extract_hcl_nested_str(&res.body, "web_acl_id") {
                let (safe, _) = redactor.redact_text(&acl);
                if !safe.contains(&waf_prefix) && !is_placeholder_value(&safe) {
                    metadata.insert("waf_web_acl_id".to_string(), json!(safe));
                    metadata.insert("waf_enabled".to_string(), json!(true));
                }
            }
            if let Some(oac) = extract_hcl_nested_str(&res.body, "origin_access_control_id") {
                let (safe, _) = redactor.redact_text(&oac);
                if !safe.contains(&oac_prefix) && !is_placeholder_value(&safe) {
                    metadata.insert("origin_access_control".to_string(), json!(safe));
                    metadata.insert("oac_enabled".to_string(), json!(true));
                }
            }
            if let Some(dom) = extract_hcl_nested_str(&res.body, "domain_name") {
                if !dom.contains(&s3_prefix) && !is_placeholder_value(&dom) {
                    let (safe, _) = redactor.redact_text(&dom);
                    metadata.insert("origin_domain_name".to_string(), json!(safe));
                }
            }
        }
        Some(AwsResourceKey::EcsService | AwsResourceKey::EksCluster) => {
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
        Some(AwsResourceKey::EcsCluster) => {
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
        match by_tf_type(res.rtype.as_str()).map(|d| d.key) {
            Some(AwsResourceKey::S3BucketPublicAccessBlock) => {
                if let Some((_, s3_id)) =
                    find_ref_addr(&res.body, addr_to_id, AwsResourceKey::S3Bucket)
                {
                    let b_acls = extract_hcl_nested_bool(&res.body, "block_public_acls");
                    let b_pol = extract_hcl_nested_bool(&res.body, "block_public_policy");
                    let ign_acls = extract_hcl_nested_bool(&res.body, "ignore_public_acls");
                    let r_pub = extract_hcl_nested_bool(&res.body, "restrict_public_buckets");
                    if let Some(enabled) = evaluate_s3_pab_flags(b_acls, b_pol, ign_acls, r_pub) {
                        if let Some(n) = nodes.iter_mut().find(|n| n.id == s3_id) {
                            n.metadata
                                .insert("public_access_block".to_string(), json!(enabled));
                        }
                    }
                }
            }
            Some(AwsResourceKey::S3BucketPolicy) => {
                apply_s3_bucket_policy(res, addr_to_id, nodes, edges, edge_seen);
            }
            Some(AwsResourceKey::CloudFrontOac) => {
                apply_cloudfront_oac(res, parsed_resources, addr_to_id, nodes, redactor);
            }
            Some(AwsResourceKey::ApiGatewayAuthorizer) => {
                apply_apigw_authorizer(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            Some(AwsResourceKey::ApiGatewayStage) => {
                apply_apigw_stage(res, addr_to_id, nodes);
            }
            _ => {}
        }
    }

    let cf_tf = AwsResourceKey::CloudFrontDistribution.tf_type();
    for res in parsed_resources {
        if res.rtype == cf_tf {
            if let Some(cf_id) = addr_to_id.get(&res.addr) {
                if let Some((waf_addr, waf_id)) =
                    find_ref_addr(&res.body, addr_to_id, AwsResourceKey::WafV2WebAcl)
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
    let Some((_, s3_id)) = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::S3Bucket) else {
        return;
    };
    if let Some(s3_node) = nodes.iter_mut().find(|n| n.id == s3_id) {
        if res.body.contains("cloudfront.amazonaws.com") || res.body.contains("AWS:SourceArn") {
            s3_node
                .metadata
                .insert("oac_bucket_policy".to_string(), json!(true));
        }
    }
    if let Some((_, cf_id)) = find_ref_addr(
        &res.body,
        addr_to_id,
        AwsResourceKey::CloudFrontDistribution,
    ) {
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

    let cf_tf = AwsResourceKey::CloudFrontDistribution.tf_type();
    for cf_res in parsed_resources {
        if cf_res.rtype == cf_tf && cf_res.body.contains(&res.addr) {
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
    let Some((_, api_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &["aws_apigatewayv2_api", "aws_api_gateway_rest_api"],
    ) else {
        return;
    };
    let cog_peer = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::CognitoUserPool);
    let lam_peer = find_ref_addr(&res.body, addr_to_id, AwsResourceKey::LambdaFunction);
    let raw_type = res
        .attrs
        .get("authorizer_type")
        .or_else(|| res.attrs.get("type"))
        .and_then(|s| normalize_apigw_auth_type(s));
    let canon_type = if cog_peer.is_some() {
        Some("COGNITO")
    } else if raw_type == Some("LAMBDA") || lam_peer.is_some() {
        Some("LAMBDA")
    } else if let Some(rt) = raw_type {
        Some(rt)
    } else if res.body.contains("jwt_configuration") {
        Some("JWT")
    } else {
        None
    };
    let cog_prefix = format!("{}.", AwsResourceKey::CognitoUserPool.tf_type());
    let lam_prefix = format!("{}.", AwsResourceKey::LambdaFunction.tf_type());
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == api_id) {
        if let Some(ct) = canon_type {
            api_node
                .metadata
                .insert("authorizer_type".to_string(), json!(ct));
        }
        if let Some(iss) = extract_hcl_nested_str(&res.body, "issuer") {
            if !iss.contains(&cog_prefix) {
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
            if !uri.contains(&lam_prefix) {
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
    let Some((_, api_id)) = find_ref_addr_by_types(
        &res.body,
        addr_to_id,
        &["aws_apigatewayv2_api", "aws_api_gateway_rest_api"],
    ) else {
        return;
    };
    let rate = extract_hcl_nested_f64(&res.body, "throttling_rate_limit");
    let burst = extract_hcl_nested_u64(&res.body, "throttling_burst_limit");
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == api_id) {
        apply_apigw_throttle_values(&mut api_node.metadata, rate, burst);
    }
}

pub(super) fn find_ref_addr<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    key: AwsResourceKey,
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        if addr_is_resource(addr, key) && body.contains(addr.as_str()) {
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
            id: sanitize_stable_id("e_", &format!("{from}_{to}")),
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

pub(super) fn extract_hcl_nested_f64(body: &str, key: &str) -> Option<f64> {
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
