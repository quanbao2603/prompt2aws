//! CloudFormation & CDK companion-resource posture wiring (SG ingress, API GW v1/v2 routes
//! & REST stage throttling, Lambda invoke/ESM/DLQ, WAFv2 associations, ALB listeners, EventBridge).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Edge, EdgeDirection, EdgeRelation, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use super::edge::extract_ref_or_att;
use super::posture::{apply_cfn_sg_rule_obj, cfn_str_or_ref, value_as_f64, value_as_u64};
use crate::model_helpers::sanitize_stable_id;
use crate::tf_import::posture::{
    apply_apigw_throttle_values, normalize_apigw_auth_type, set_apigw_auth_preserving_strong,
};

/// Returns `true` for CFN companion posture resources folded onto target nodes/containers.
pub(super) fn is_cfn_posture_companion(rtype: &str) -> bool {
    matches!(
        rtype,
        "AWS::ApiGateway::Method"
            | "AWS::ApiGatewayV2::Route"
            | "AWS::Lambda::EventInvokeConfig"
            | "AWS::Lambda::EventSourceMapping"
            | "AWS::WAFv2::WebACLAssociation"
            | "AWS::ElasticLoadBalancingV2::Listener"
    )
}

/// Wires CloudFormation companion posture resources onto target nodes and containers.
pub(super) fn wire_cfn_posture_relationships(
    resources_map: &Map<String, Value>,
    logical_to_id: &BTreeMap<String, String>,
    containers: &mut [Container],
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    for (lid, entry) in resources_map {
        let rtype = entry.get("Type").and_then(Value::as_str).unwrap_or("");
        let props = entry.get("Properties").unwrap_or(&Value::Null);
        match rtype {
            "AWS::EC2::SecurityGroupIngress" => {
                wire_cfn_sg_ingress(props, logical_to_id, containers)
            }
            "AWS::ApiGateway::Method" | "AWS::ApiGatewayV2::Route" => {
                wire_cfn_apigw_route(props, logical_to_id, nodes);
            }
            "AWS::ApiGateway::Stage" => wire_cfn_rest_stage_throttle(props, logical_to_id, nodes),
            "AWS::Lambda::EventInvokeConfig" => {
                wire_cfn_lambda_invoke(props, logical_to_id, nodes, edges, edge_seen, redactor);
            }
            "AWS::Lambda::EventSourceMapping" => {
                wire_cfn_lambda_esm(props, logical_to_id, nodes, edges, edge_seen, redactor);
            }
            "AWS::Lambda::Function" => {
                wire_cfn_lambda_dlq(lid, props, logical_to_id, edges, edge_seen)
            }
            "AWS::WAFv2::WebACLAssociation" => {
                wire_cfn_waf_assoc(props, logical_to_id, nodes, edges, edge_seen, redactor);
            }
            "AWS::ElasticLoadBalancingV2::Listener" => {
                wire_cfn_lb_listener(props, logical_to_id, nodes)
            }
            "AWS::Events::Rule" => {
                promote_cfn_event_rule_targets(lid, props, logical_to_id, nodes, redactor)
            }
            _ => {}
        }
    }
}

fn wire_cfn_sg_ingress(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    containers: &mut [Container],
) {
    let Some(sg_id) = props
        .get("GroupId")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    else {
        return;
    };
    if let Some(sg) = containers.iter_mut().find(|c| c.id == *sg_id) {
        apply_cfn_sg_rule_obj(props, &mut sg.metadata);
    }
}

fn wire_cfn_apigw_route(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some(api_id) = props
        .get("ApiId")
        .or_else(|| props.get("RestApiId"))
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    else {
        return;
    };
    let Some(canon) = props
        .get("AuthorizationType")
        .and_then(Value::as_str)
        .and_then(normalize_apigw_auth_type)
    else {
        return;
    };
    if let Some(api) = nodes.iter_mut().find(|n| n.id == *api_id) {
        set_apigw_auth_preserving_strong(&mut api.metadata, canon);
    }
}

fn wire_cfn_rest_stage_throttle(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some(api_id) = props
        .get("RestApiId")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    else {
        return;
    };
    let Some(settings) = props.get("MethodSettings").and_then(Value::as_array) else {
        return;
    };
    let Some(api) = nodes.iter_mut().find(|n| n.id == *api_id) else {
        return;
    };
    for s in settings {
        apply_apigw_throttle_values(
            &mut api.metadata,
            value_as_f64(s.get("ThrottlingRateLimit")),
            value_as_u64(s.get("ThrottlingBurstLimit")),
        );
    }
}

fn wire_cfn_lambda_invoke(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some(fn_id) = props
        .get("FunctionName")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
        .cloned()
    else {
        return;
    };
    let Some(dest_val) = props
        .get("DestinationConfig")
        .and_then(|d| d.get("OnFailure"))
        .and_then(|f| f.get("Destination"))
    else {
        return;
    };
    if let Some(dest) = cfn_str_or_ref(dest_val, redactor) {
        if let Some(fn_node) = nodes.iter_mut().find(|n| n.id == fn_id) {
            fn_node
                .metadata
                .insert("on_failure_destination".to_string(), json!(dest));
        }
    }
    if let Some(dst_id) = extract_ref_or_att(dest_val).and_then(|l| logical_to_id.get(l)) {
        push_edge(
            edges,
            edge_seen,
            &fn_id,
            dst_id,
            Some("On-Failure Destination"),
            EdgeRelation::EventTrigger,
        );
    }
}

fn wire_cfn_lambda_esm(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some(fn_id) = props
        .get("FunctionName")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
        .cloned()
    else {
        return;
    };
    if let Some(fn_node) = nodes.iter_mut().find(|n| n.id == fn_id) {
        fn_node
            .metadata
            .insert("invocation_type".to_string(), json!("event_source_mapping"));
        if let Some(dest) = props
            .get("DestinationConfig")
            .and_then(|d| d.get("OnFailure"))
            .and_then(|f| f.get("Destination"))
            .and_then(|v| cfn_str_or_ref(v, redactor))
        {
            fn_node
                .metadata
                .insert("on_failure_destination".to_string(), json!(dest));
        }
    }
    if let Some(src_id) = props
        .get("EventSourceArn")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    {
        push_edge(
            edges,
            edge_seen,
            src_id,
            &fn_id,
            Some("Event Source Mapping"),
            EdgeRelation::EventTrigger,
        );
    }
}

fn wire_cfn_lambda_dlq(
    lid: &str,
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
) {
    let Some(fn_id) = logical_to_id.get(lid) else {
        return;
    };
    if let Some(dlq_id) = props
        .get("DeadLetterConfig")
        .and_then(|d| d.get("TargetArn"))
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    {
        push_edge(
            edges,
            edge_seen,
            fn_id,
            dlq_id,
            Some("DLQ"),
            EdgeRelation::EventTrigger,
        );
    }
}

fn wire_cfn_waf_assoc(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let Some(target_id) = props
        .get("ResourceArn")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
        .cloned()
    else {
        return;
    };
    let Some(acl_val) = props.get("WebACLArn") else {
        return;
    };
    if let Some(acl) = cfn_str_or_ref(acl_val, redactor) {
        if let Some(node) = nodes.iter_mut().find(|n| n.id == target_id) {
            node.metadata
                .insert("waf_web_acl_id".to_string(), json!(acl));
            node.metadata.insert("waf_enabled".to_string(), json!(true));
        }
    }
    if let Some(waf_id) = extract_ref_or_att(acl_val).and_then(|l| logical_to_id.get(l)) {
        push_edge(
            edges,
            edge_seen,
            &target_id,
            waf_id,
            Some("WAF WebACL association"),
            EdgeRelation::Traffic,
        );
    }
}

fn wire_cfn_lb_listener(
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
) {
    let Some(lb_id) = props
        .get("LoadBalancerArn")
        .and_then(extract_ref_or_att)
        .and_then(|l| logical_to_id.get(l))
    else {
        return;
    };
    let Some(proto) = props.get("Protocol").and_then(Value::as_str) else {
        return;
    };
    let https_only = if proto.eq_ignore_ascii_case("HTTPS") || proto.eq_ignore_ascii_case("TLS") {
        Some(true)
    } else if proto.eq_ignore_ascii_case("HTTP") {
        let redirects = props
            .get("DefaultActions")
            .and_then(Value::as_array)
            .is_some_and(|acts| {
                acts.iter().any(|a| {
                    a.get("Type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.eq_ignore_ascii_case("redirect"))
                        && a.get("RedirectConfig")
                            .and_then(|r| r.get("Protocol"))
                            .and_then(Value::as_str)
                            .is_some_and(|p| p.eq_ignore_ascii_case("HTTPS"))
                })
            });
        Some(redirects)
    } else {
        None
    };
    if let Some(val) = https_only {
        if let Some(lb) = nodes.iter_mut().find(|n| n.id == *lb_id) {
            if val || lb.metadata.get("https_only") != Some(&json!(true)) {
                lb.metadata.insert("https_only".to_string(), json!(val));
            }
        }
    }
}

fn promote_cfn_event_rule_targets(
    lid: &str,
    props: &Value,
    logical_to_id: &BTreeMap<String, String>,
    nodes: &mut [Node],
    redactor: &Redactor,
) {
    let Some(rule_id) = logical_to_id.get(lid) else {
        return;
    };
    let Some(targets) = props.get("Targets").and_then(Value::as_array) else {
        return;
    };
    let Some(rule) = nodes.iter_mut().find(|n| n.id == *rule_id) else {
        return;
    };
    for t in targets {
        if let Some(rp) = t.get("RetryPolicy").filter(|v| !v.is_null()) {
            let mut cloned = rp.clone();
            redactor.redact_json_value(&mut cloned);
            rule.metadata
                .entry("retry_policy".to_string())
                .or_insert(cloned);
        }
        if let Some(dlq) = t.get("DeadLetterConfig").filter(|v| !v.is_null()) {
            let mut cloned = dlq.clone();
            redactor.redact_json_value(&mut cloned);
            rule.metadata
                .entry("dead_letter_config".to_string())
                .or_insert(cloned);
        }
    }
}

fn push_edge(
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
