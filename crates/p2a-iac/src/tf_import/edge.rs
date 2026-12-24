use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::posture::{
    apply_apigw_throttle_values, evaluate_s3_pab_flags, normalize_apigw_auth_type,
};
use super::state::{
    extract_hcl_list, extract_hcl_nested_bool, extract_hcl_nested_f64, extract_hcl_nested_str,
    extract_hcl_nested_u64, find_ref_addr, find_ref_addr_by_types, push_edge_once,
    ParsedTfResource,
};
use crate::descriptors::{by_tf_type, descriptor, AwsResourceKey};

use crate::model_helpers::is_placeholder_value;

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
            let waf_prefix = format!("{}.", descriptor(AwsResourceKey::WafV2WebAcl).tf_type);
            let oac_prefix = format!("{}.", descriptor(AwsResourceKey::CloudFrontOac).tf_type);
            let s3_prefix = format!("{}.", descriptor(AwsResourceKey::S3Bucket).tf_type);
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

    let cf_tf = descriptor(AwsResourceKey::CloudFrontDistribution).tf_type;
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

    let cf_tf = descriptor(AwsResourceKey::CloudFrontDistribution).tf_type;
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
    let cog_prefix = format!("{}.", descriptor(AwsResourceKey::CognitoUserPool).tf_type);
    let lam_prefix = format!("{}.", descriptor(AwsResourceKey::LambdaFunction).tf_type);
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
