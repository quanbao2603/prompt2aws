use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use crate::descriptors::{by_cfn_type, descriptor, AwsResourceKey};
use crate::model_helpers::{is_placeholder_value, sanitize_stable_id};
use crate::tf_import::posture::{apply_apigw_throttle_values, normalize_apigw_auth_type};

pub(super) fn enrich_cfn_edge_genai_metadata(
    rtype: &str,
    props: &Value,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match by_cfn_type(rtype).map(|d| d.key) {
        Some(AwsResourceKey::Subnet) => {
            if let Some(az) = props.get("AvailabilityZone").and_then(Value::as_str) {
                let (safe, _) = redactor.redact_text(az);
                if !safe.is_empty() && !is_placeholder_value(&safe) {
                    metadata.insert("availability_zone".to_string(), json!(safe));
                }
            }
        }
        Some(AwsResourceKey::BedrockGuardrail) => {
            if let Some(name) = props.get("Name").and_then(Value::as_str) {
                let (safe, _) = redactor.redact_text(name);
                if !is_placeholder_value(&safe) {
                    metadata.insert("guardrail_id".to_string(), json!(safe.clone()));
                    metadata.insert("bedrock_guardrail_id".to_string(), json!(safe));
                    metadata.insert("guardrails_enabled".to_string(), json!(true));
                }
            }
            for (k, target) in [
                ("BlockedInputMessaging", "blocked_input_messaging"),
                ("BlockedOutputsMessaging", "blocked_outputs_messaging"),
                ("ContentPolicyConfig", "content_policy_config"),
                ("TopicPolicyConfig", "topic_policy_config"),
            ] {
                if let Some(v) = props.get(k) {
                    let mut cloned = v.clone();
                    redactor.redact_json_value(&mut cloned);
                    metadata.insert(target.to_string(), cloned);
                }
            }
        }
        Some(AwsResourceKey::CloudFrontDistribution) => {
            if let Some(cfg) = props.get("DistributionConfig") {
                if let Some(acl) = cfg.get("WebACLId").and_then(Value::as_str) {
                    let (safe, _) = redactor.redact_text(acl);
                    if !is_placeholder_value(&safe) {
                        metadata.insert("waf_web_acl_id".to_string(), json!(safe));
                        metadata.insert("waf_enabled".to_string(), json!(true));
                    }
                }
                if let Some(origin) = cfg
                    .get("Origins")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                {
                    if let Some(oac) = origin.get("OriginAccessControlId").and_then(Value::as_str) {
                        let (safe, _) = redactor.redact_text(oac);
                        if !is_placeholder_value(&safe) {
                            metadata.insert("origin_access_control".to_string(), json!(safe));
                            metadata.insert("oac_enabled".to_string(), json!(true));
                        }
                    }
                    if let Some(dom) = origin.get("DomainName").and_then(Value::as_str) {
                        let (safe, _) = redactor.redact_text(dom);
                        if !is_placeholder_value(&safe) {
                            metadata.insert("origin_domain_name".to_string(), json!(safe));
                        }
                    }
                }
            }
        }
        Some(AwsResourceKey::EcsService) => {
            if let Some(dc) = props.get("DesiredCount").and_then(Value::as_u64) {
                metadata.insert("desired_count".to_string(), json!(dc));
            }
        }
        _ => {}
    }
}

pub(super) fn wire_cfn_edge_relationships(
    resources_map: &Map<String, Value>,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    for (lid, entry) in resources_map {
        let rtype = entry.get("Type").and_then(Value::as_str).unwrap_or("");
        let props = entry.get("Properties").unwrap_or(&Value::Null);
        match by_cfn_type(rtype).map(|d| d.key) {
            Some(AwsResourceKey::CloudFrontOac) => {
                wire_cfn_oac(resources_map, logical_to_id, lid, props, nodes, redactor);
            }
            Some(AwsResourceKey::S3BucketPolicy) => {
                wire_cfn_bucket_policy(props, logical_to_id, nodes);
            }
            Some(AwsResourceKey::CloudFrontDistribution) => {
                wire_cfn_cloudfront_refs(lid, props, logical_to_id, nodes, edges, edge_seen);
            }
            Some(AwsResourceKey::ApiGatewayAuthorizer) => {
                wire_cfn_apigw_auth(props, logical_to_id, nodes, edges, edge_seen, redactor);
            }
            Some(AwsResourceKey::ApiGatewayStage) => {
                wire_cfn_apigw_stage(props, logical_to_id, nodes);
            }
            _ => {}
        }
    }
}

fn wire_cfn_oac(
    resources_map: &Map<String, Value>,
    logical_to_id: &BTreeMap<String, String>,
    oac_lid: &str,
    props: &Value,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let oac_name = props
        .get("OriginAccessControlConfig")
        .and_then(|c| c.get("Name"))
        .and_then(Value::as_str)
        .map(|s| redactor.redact_text(s).0)
        .filter(|s| !is_placeholder_value(s))
        .unwrap_or_else(|| oac_lid.to_string());

    let cf_cfn = descriptor(AwsResourceKey::CloudFrontDistribution)
        .cfn_type
        .unwrap_or_default();
    for (cf_lid, cf_entry) in resources_map {
        if cf_entry.get("Type").and_then(Value::as_str) != Some(cf_cfn) {
            continue;
        }
        let origins = cf_entry
            .get("Properties")
            .and_then(|p| p.get("DistributionConfig"))
            .and_then(|d| d.get("Origins"))
            .and_then(Value::as_array);
        let references_oac = origins.is_some_and(|arr| {
            arr.iter().any(|o| {
                o.get("OriginAccessControlId").and_then(extract_ref_or_att) == Some(oac_lid)
            })
        });
        if references_oac {
            if let Some(cf_id) = logical_to_id.get(cf_lid) {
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

fn wire_cfn_bucket_policy(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some(s3_lid) = props.get("Bucket").and_then(extract_ref_or_att) else {
        return;
    };
    let Some(s3_id) = logical_to_id.get(s3_lid) else {
        return;
    };
    let doc_text = props
        .get("PolicyDocument")
        .map(|v| v.to_string())
        .unwrap_or_default();
    if let Some(s3_node) = nodes.iter_mut().find(|n| n.id == *s3_id) {
        if doc_text.contains("cloudfront.amazonaws.com") || doc_text.contains("AWS:SourceArn") {
            s3_node
                .metadata
                .insert("oac_bucket_policy".to_string(), json!(true));
        }
    }
}

fn wire_cfn_cloudfront_refs(
    cf_lid: &str,
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
) {
    let Some(cf_id) = logical_to_id.get(cf_lid).cloned() else {
        return;
    };
    let Some(cfg) = props.get("DistributionConfig") else {
        return;
    };
    if let Some(waf_lid) = cfg.get("WebACLId").and_then(extract_ref_or_att) {
        if let Some(waf_id) = logical_to_id.get(waf_lid).cloned() {
            if let Some(cf_node) = nodes.iter_mut().find(|n| n.id == cf_id) {
                cf_node
                    .metadata
                    .insert("waf_enabled".to_string(), json!(true));
                cf_node
                    .metadata
                    .insert("waf_web_acl_id".to_string(), json!(waf_lid));
            }
            push_cfn_edge(
                edges,
                edge_seen,
                &cf_id,
                &waf_id,
                None,
                EdgeRelation::Traffic,
            );
        }
    }
    if let Some(origins) = cfg.get("Origins").and_then(Value::as_array) {
        for origin in origins {
            if let Some(s3_lid) = origin.get("DomainName").and_then(extract_ref_or_att) {
                if let Some(s3_id) = logical_to_id.get(s3_lid) {
                    push_cfn_edge(edges, edge_seen, &cf_id, s3_id, None, EdgeRelation::Traffic);
                }
            }
        }
    }
}

fn wire_cfn_apigw_auth(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some(api_lid) = props
        .get("ApiId")
        .or_else(|| props.get("RestApiId"))
        .and_then(extract_ref_or_att)
    else {
        return;
    };
    let Some(api_id) = logical_to_id.get(api_lid).cloned() else {
        return;
    };
    let raw_type = props
        .get("AuthorizerType")
        .or_else(|| props.get("Type"))
        .and_then(Value::as_str)
        .and_then(normalize_apigw_auth_type);
    let uri_ref = props.get("AuthorizerUri").and_then(extract_ref_or_att);
    let jwt_cfg = props.get("JwtConfiguration");
    let cog_lid = jwt_cfg
        .and_then(|j| j.get("Issuer"))
        .and_then(extract_nested_getatt)
        .or_else(|| {
            props
                .get("ProviderARNs")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(extract_ref_or_att)
        });

    let canon = if cog_lid.is_some() {
        Some("COGNITO")
    } else if raw_type == Some("LAMBDA") || uri_ref.is_some() {
        Some("LAMBDA")
    } else if let Some(rt) = raw_type {
        Some(rt)
    } else if jwt_cfg.is_some() {
        Some("JWT")
    } else {
        None
    };
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == api_id) {
        if let Some(c) = canon {
            api_node
                .metadata
                .insert("authorizer_type".to_string(), json!(c));
        }
        if let Some(iss) = jwt_cfg
            .and_then(|j| j.get("Issuer"))
            .and_then(Value::as_str)
        {
            let (safe, _) = redactor.redact_text(iss);
            api_node
                .metadata
                .insert("jwt_issuer".to_string(), json!(safe));
        }
        if let Some(auds) = jwt_cfg
            .and_then(|j| j.get("Audience"))
            .and_then(Value::as_array)
        {
            let list: Vec<String> = auds
                .iter()
                .filter_map(Value::as_str)
                .map(|s| redactor.redact_text(s).0)
                .collect();
            if !list.is_empty() {
                api_node
                    .metadata
                    .insert("jwt_audience".to_string(), json!(list));
            }
        }
    }
    if let Some(cl) = cog_lid.and_then(|l| logical_to_id.get(l)) {
        push_cfn_edge(
            edges,
            edge_seen,
            &api_id,
            cl,
            Some("Cognito Authorizer"),
            EdgeRelation::Auth,
        );
    }
    if let Some(ll) = uri_ref.and_then(|l| logical_to_id.get(l)) {
        push_cfn_edge(
            edges,
            edge_seen,
            &api_id,
            ll,
            Some("Lambda Authorizer"),
            EdgeRelation::Auth,
        );
    }
}

fn wire_cfn_apigw_stage(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some(api_lid) = props.get("ApiId").and_then(extract_ref_or_att) else {
        return;
    };
    let Some(api_id) = logical_to_id.get(api_lid) else {
        return;
    };
    let Some(drs) = props.get("DefaultRouteSettings") else {
        return;
    };
    let rate = drs.get("ThrottlingRateLimit").and_then(Value::as_f64);
    let burst = drs.get("ThrottlingBurstLimit").and_then(Value::as_u64);
    if let Some(api_node) = nodes.iter_mut().find(|n| n.id == *api_id) {
        apply_apigw_throttle_values(&mut api_node.metadata, rate, burst);
    }
}

pub(super) fn extract_ref_or_att(val: &Value) -> Option<&str> {
    if let Some(s) = val.get("Ref").and_then(Value::as_str) {
        return Some(s);
    }
    for key in ["Fn::GetAtt", "GetAtt"] {
        if let Some(arr) = val.get(key).and_then(Value::as_array) {
            return arr.first().and_then(Value::as_str);
        }
        if let Some(s) = val.get(key).and_then(Value::as_str) {
            return Some(s.split('.').next().unwrap_or(s));
        }
    }
    None
}

fn extract_nested_getatt(val: &Value) -> Option<&str> {
    if let Some(s) = extract_ref_or_att(val) {
        return Some(s);
    }
    for sub_key in ["Fn::Sub", "Sub"] {
        if let Some(arr) = val.get(sub_key).and_then(Value::as_array) {
            if let Some(obj) = arr.get(1).and_then(Value::as_object) {
                for v in obj.values() {
                    if let Some(s) = extract_ref_or_att(v) {
                        return Some(s);
                    }
                }
            }
            if let Some(tmpl) = arr.first().and_then(Value::as_str) {
                if let Some(s) = extract_sub_template_ref(tmpl) {
                    return Some(s);
                }
            }
        }
        if let Some(tmpl) = val.get(sub_key).and_then(Value::as_str) {
            if let Some(s) = extract_sub_template_ref(tmpl) {
                return Some(s);
            }
        }
    }
    None
}

fn extract_sub_template_ref(tmpl: &str) -> Option<&str> {
    let mut rest = tmpl;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        let token = after[..end].trim();
        if !token.is_empty() && !token.starts_with("AWS::") && !token.starts_with('!') {
            let logical = token.split('.').next().unwrap_or(token).trim();
            if !logical.is_empty() {
                return Some(logical);
            }
        }
        rest = &after[end + 1..];
    }
    None
}

fn push_cfn_edge(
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
