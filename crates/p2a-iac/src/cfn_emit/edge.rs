use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};
use serde_json::{json, Map, Value};

use super::cfn_logical_id;
use super::resources::wrap_cfn_resource;
use crate::descriptors::AwsResourceKey;
use crate::hygiene::redact_untrusted_text;
use crate::model_helpers::{
    find_auth_peer, find_connected_peer, is_placeholder_value, node_bool_arg, node_f64_arg,
    node_str_arg, node_str_list_arg, node_u64_arg, PeerLookup,
};
use crate::types::IacWarning;

pub(super) struct CfnExtraCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) elem_to_logical: &'a BTreeMap<String, String>,
    pub(super) used_ids: &'a mut BTreeSet<String>,
    pub(super) resources: &'a mut Map<String, Value>,
    pub(super) mapped_resources: &'a mut Vec<String>,
    pub(super) warnings: &'a mut Vec<IacWarning>,
}

pub(super) fn build_cfn_cloudfront(
    ctx: &mut CfnExtraCtx<'_>,
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let (s3_peer, waf_peer) = {
        let lookup = PeerLookup {
            page: ctx.page,
            node_tf_type: ctx.node_tf_type,
            ref_by_id: ctx.elem_to_logical,
        };
        (
            find_connected_peer(&lookup, &node.id, AwsResourceKey::S3Bucket.tf_type(), true),
            find_connected_peer(
                &lookup,
                &node.id,
                AwsResourceKey::WafV2WebAcl.tf_type(),
                false,
            ),
        )
    };

    let oac_raw = node_str_arg(
        node,
        &[
            "origin_access_control",
            "origin_access_control_id",
            "oac_id",
        ],
    );
    let oac_valid = oac_raw.as_deref().filter(|v| !is_placeholder_value(v));
    let oac_enabled = node_bool_arg(node, &["oac_enabled"]);

    let mut origin = Map::new();
    origin.insert("Id".to_string(), json!(format!("{lid}Origin")));

    if let Some((s3_node, s3_lid)) = s3_peer {
        origin.insert(
            "DomainName".to_string(),
            json!({ "Fn::GetAtt": [s3_lid, "RegionalDomainName"] }),
        );
        origin.insert(
            "S3OriginConfig".to_string(),
            json!({ "OriginAccessIdentity": "" }),
        );
        if oac_enabled != Some(false) && (oac_enabled == Some(true) || oac_valid.is_some()) {
            let oac_cfn = AwsResourceKey::CloudFrontOac.cfn_type().unwrap_or_default();
            let oac_lid = cfn_logical_id("CloudFrontOac", &node.id, ctx.used_ids);
            ctx.resources.insert(
                oac_lid.clone(),
                json!({
                    "Type": oac_cfn,
                    "Properties": {
                        "OriginAccessControlConfig": {
                            "Name": oac_lid,
                            "Description": format!("OAC for {}", redact_untrusted_text(&node.label)),
                            "OriginAccessControlOriginType": "s3",
                            "SigningBehavior": "always",
                            "SigningProtocol": "sigv4"
                        }
                    }
                }),
            );
            ctx.mapped_resources.push(format!("{oac_cfn}.{oac_lid}"));
            origin.insert(
                "OriginAccessControlId".to_string(),
                json!({ "Fn::GetAtt": [oac_lid, "Id"] }),
            );
            emit_cfn_s3_oac_policy(ctx, node, lid, s3_node, s3_lid);
        } else {
            ctx.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_OAC_MISSING".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN CloudFront '{}' targets S3 '{}' without OAC enabled",
                    node.id, s3_node.id
                ),
            });
        }
    } else {
        let dom = node_str_arg(node, &["origin_domain_name"])
            .filter(|d| !is_placeholder_value(d))
            .map(|d| redact_untrusted_text(&d))
            .unwrap_or_else(|| "origin.example.internal".to_string());
        origin.insert("DomainName".to_string(), json!(dom));
        if oac_enabled == Some(true) || oac_raw.is_some() {
            ctx.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_OAC_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN CloudFront '{}' specifies OAC without connected S3 origin; OAC omitted",
                    node.id
                ),
            });
        }
    }

    let mut dist_cfg = Map::new();
    dist_cfg.insert("Enabled".to_string(), json!(true));
    dist_cfg.insert(
        "Comment".to_string(),
        json!(redact_untrusted_text(&node.label)),
    );
    dist_cfg.insert(
        "Origins".to_string(),
        Value::Array(vec![Value::Object(origin)]),
    );
    dist_cfg.insert(
        "DefaultCacheBehavior".to_string(),
        json!({
            "AllowedMethods": ["GET", "HEAD"],
            "CachedMethods": ["GET", "HEAD"],
            "TargetOriginId": format!("{lid}Origin"),
            "ViewerProtocolPolicy": "redirect-to-https",
            "ForwardedValues": { "QueryString": false, "Cookies": { "Forward": "none" } }
        }),
    );
    dist_cfg.insert(
        "ViewerCertificate".to_string(),
        json!({ "CloudFrontDefaultCertificate": true }),
    );

    let waf_raw = node_str_arg(node, &["waf_web_acl_id", "web_acl_id"]);
    let waf_valid = waf_raw.as_deref().filter(|v| !is_placeholder_value(v));
    if let Some((_, waf_lid)) = waf_peer {
        dist_cfg.insert(
            "WebACLId".to_string(),
            json!({ "Fn::GetAtt": [waf_lid, "Arn"] }),
        );
    } else if let Some(val) = waf_valid {
        dist_cfg.insert("WebACLId".to_string(), json!(redact_untrusted_text(val)));
    } else if waf_raw.is_some() || node_bool_arg(node, &["waf_enabled"]) == Some(true) {
        ctx.warnings.push(IacWarning {
            code: "IAC_CLOUDFRONT_WAF_INCOMPLETE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN CloudFront '{}' lacks connected WAF node or non-placeholder waf_web_acl_id; WebACLId omitted",
                node.id
            ),
        });
    }

    let mut props = Map::new();
    props.insert("DistributionConfig".to_string(), Value::Object(dist_cfg));
    wrap_cfn_resource(
        AwsResourceKey::CloudFrontDistribution
            .cfn_type()
            .unwrap_or_default(),
        props,
        deps,
    )
}

fn emit_cfn_s3_oac_policy(
    ctx: &mut CfnExtraCtx<'_>,
    cf_node: &Node,
    cf_lid: &str,
    s3_node: &Node,
    s3_lid: &str,
) {
    let has_policy = node_bool_arg(s3_node, &["oac_bucket_policy"]) == Some(true)
        || s3_node.metadata.contains_key("bucket_policy")
        || node_bool_arg(cf_node, &["oac_bucket_policy"]) == Some(true);
    if !has_policy {
        ctx.warnings.push(IacWarning {
            code: "IAC_CLOUDFRONT_BUCKET_POLICY_MISSING".to_string(),
            element_id: s3_node.id.clone(),
            message: format!(
                "CFN CloudFront '{}' attaches OAC to S3 '{}' without explicit bucket_policy evidence",
                cf_node.id, s3_node.id
            ),
        });
        return;
    }
    let bp_cfn = AwsResourceKey::S3BucketPolicy
        .cfn_type()
        .unwrap_or_default();
    let bp_lid = cfn_logical_id("BucketOacPolicy", &s3_node.id, ctx.used_ids);
    ctx.resources.insert(
        bp_lid.clone(),
        json!({
            "Type": bp_cfn,
            "Properties": {
                "Bucket": { "Ref": s3_lid },
                "PolicyDocument": {
                    "Version": "2012-10-17",
                    "Statement": [{
                        "Sid": "AllowCloudFrontServicePrincipalReadOnly",
                        "Effect": "Allow",
                        "Principal": { "Service": "cloudfront.amazonaws.com" },
                        "Action": "s3:GetObject",
                        "Resource": { "Fn::Sub": [ "${BucketArn}/*", { "BucketArn": { "Fn::GetAtt": [s3_lid, "Arn"] } } ] },
                        "Condition": {
                            "StringEquals": {
                                "AWS:SourceArn": { "Fn::Sub": [ "arn:${AWS::Partition}:cloudfront::${AWS::AccountId}:distribution/${DistId}", { "DistId": { "Ref": cf_lid } } ] }
                            }
                        }
                    }]
                }
            }
        }),
    );
    ctx.mapped_resources.push(format!("{bp_cfn}.{bp_lid}"));
}

pub(super) fn build_cfn_apigw(
    ctx: &mut CfnExtraCtx<'_>,
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let mut props = Map::new();
    props.insert(
        "Name".to_string(),
        json!(redact_untrusted_text(&node.label)),
    );
    props.insert("ProtocolType".to_string(), json!("HTTP"));

    emit_cfn_apigw_authorizer(ctx, node, lid);
    emit_cfn_apigw_stage(ctx, node, lid);
    wrap_cfn_resource(
        AwsResourceKey::ApiGatewayV2Api
            .cfn_type()
            .unwrap_or_default(),
        props,
        deps,
    )
}

fn emit_cfn_apigw_authorizer(ctx: &mut CfnExtraCtx<'_>, node: &Node, lid: &str) {
    let auth_raw = node_str_arg(node, &["authorizer_type"]).map(|s| s.to_ascii_uppercase());
    let (auth_cognito, auth_lambda) = {
        let lookup = PeerLookup {
            page: ctx.page,
            node_tf_type: ctx.node_tf_type,
            ref_by_id: ctx.elem_to_logical,
        };
        (
            find_auth_peer(&lookup, &node.id, AwsResourceKey::CognitoUserPool.tf_type()),
            find_auth_peer(&lookup, &node.id, AwsResourceKey::LambdaFunction.tf_type()),
        )
    };
    let effective_kind = auth_raw.as_deref().or_else(|| {
        if auth_cognito.is_some() {
            Some("COGNITO")
        } else if auth_lambda.is_some() {
            Some("LAMBDA")
        } else {
            None
        }
    });

    if matches!(effective_kind, Some("JWT" | "COGNITO")) {
        let issuer = node_str_arg(node, &["jwt_issuer", "authorizer_issuer"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| json!(redact_untrusted_text(&s)))
            .or_else(|| {
                auth_cognito.map(|(_, cog_lid)| {
                    json!({ "Fn::Sub": [ "https://${Endpoint}", { "Endpoint": { "Fn::GetAtt": [cog_lid, "ProviderURL"] } } ] })
                })
            });
        let audiences: Vec<Value> = node_str_list_arg(
            node,
            &["jwt_audience", "authorizer_audience", "cognito_client_id"],
        )
        .into_iter()
        .filter(|s| !is_placeholder_value(s))
        .map(|s| json!(redact_untrusted_text(&s)))
        .collect();

        if let (Some(iss), false) = (issuer, audiences.is_empty()) {
            let auth_cfn = AwsResourceKey::ApiGatewayAuthorizer
                .cfn_type()
                .unwrap_or_default();
            let auth_lid = cfn_logical_id("ApiAuthorizer", &node.id, ctx.used_ids);
            ctx.resources.insert(
                auth_lid.clone(),
                json!({
                    "Type": auth_cfn,
                    "Properties": {
                        "ApiId": { "Ref": lid },
                        "AuthorizerType": "JWT",
                        "Name": format!("{lid}JwtAuth"),
                        "IdentitySource": ["$request.header.Authorization"],
                        "JwtConfiguration": { "Issuer": iss, "Audience": audiences }
                    }
                }),
            );
            ctx.mapped_resources.push(format!("{auth_cfn}.{auth_lid}"));
        } else {
            ctx.warnings.push(IacWarning {
                code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN API Gateway '{}' JWT/COGNITO authorizer requires explicit jwt_issuer and jwt_audience",
                    node.id
                ),
            });
        }
    } else if matches!(effective_kind, Some("LAMBDA" | "REQUEST")) {
        let uri = node_str_arg(node, &["authorizer_uri", "lambda_authorizer_arn"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| json!(redact_untrusted_text(&s)))
            .or_else(|| {
                auth_lambda.map(|(_, fn_lid)| {
                    json!({ "Fn::Sub": [ "arn:${AWS::Partition}:apigateway:${AWS::Region}:lambda:path/2015-03-31/functions/${FnArn}/invocations", { "FnArn": { "Fn::GetAtt": [fn_lid, "Arn"] } } ] })
                })
            });
        if let Some(u) = uri {
            let auth_cfn = AwsResourceKey::ApiGatewayAuthorizer
                .cfn_type()
                .unwrap_or_default();
            let auth_lid = cfn_logical_id("ApiAuthorizer", &node.id, ctx.used_ids);
            ctx.resources.insert(
                auth_lid.clone(),
                json!({
                    "Type": auth_cfn,
                    "Properties": {
                        "ApiId": { "Ref": lid },
                        "AuthorizerType": "REQUEST",
                        "AuthorizerUri": u,
                        "AuthorizerPayloadFormatVersion": "2.0",
                        "Name": format!("{lid}LambdaAuth"),
                        "IdentitySource": ["$request.header.Authorization"]
                    }
                }),
            );
            ctx.mapped_resources.push(format!("{auth_cfn}.{auth_lid}"));
        } else {
            ctx.warnings.push(IacWarning {
                code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN API Gateway '{}' LAMBDA authorizer requires connected Lambda or authorizer_uri",
                    node.id
                ),
            });
        }
    } else if auth_raw.as_deref() == Some("NONE") {
        ctx.warnings.push(IacWarning {
            code: "IAC_APIGW_AUTH_DISABLED".to_string(),
            element_id: node.id.clone(),
            message: format!("CFN API Gateway '{}' sets authorizer_type=NONE", node.id),
        });
    }
}

fn emit_cfn_apigw_stage(ctx: &mut CfnExtraCtx<'_>, node: &Node, lid: &str) {
    let rate = node_f64_arg(node, &["throttling_rate_limit"]);
    let burst = node_u64_arg(node, &["throttling_burst_limit"]).filter(|&b| b > 0);
    if let (Some(r), Some(b)) = (rate, burst) {
        let stage_cfn = AwsResourceKey::ApiGatewayStage
            .cfn_type()
            .unwrap_or_default();
        let stage_lid = cfn_logical_id("ApiStage", &node.id, ctx.used_ids);
        let stage_name = node_str_arg(node, &["stage_name"])
            .filter(|s| !is_placeholder_value(s))
            .unwrap_or_else(|| "$default".to_string());
        ctx.resources.insert(
            stage_lid.clone(),
            json!({
                "Type": stage_cfn,
                "Properties": {
                    "ApiId": { "Ref": lid },
                    "StageName": stage_name,
                    "AutoDeploy": true,
                    "DefaultRouteSettings": {
                        "ThrottlingRateLimit": r,
                        "ThrottlingBurstLimit": b
                    }
                }
            }),
        );
        ctx.mapped_resources
            .push(format!("{stage_cfn}.{stage_lid}"));
    } else if node_bool_arg(node, &["throttling_enabled"]) == Some(true) {
        ctx.warnings.push(IacWarning {
            code: "IAC_APIGW_THROTTLING_INCOMPLETE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN API Gateway '{}' requires explicit throttling_rate_limit and throttling_burst_limit",
                node.id
            ),
        });
    }
}

pub(super) fn build_cfn_waf(node: &Node, deps: Option<&BTreeSet<String>>) -> Value {
    let scope =
        node_str_arg(node, &["waf_scope", "scope"]).unwrap_or_else(|| "CLOUDFRONT".to_string());
    let mut props = Map::new();
    props.insert(
        "Name".to_string(),
        json!(redact_untrusted_text(&node.label)),
    );
    props.insert("Scope".to_string(), json!(scope));
    props.insert("DefaultAction".to_string(), json!({ "Allow": {} }));
    props.insert(
        "VisibilityConfig".to_string(),
        json!({
            "CloudWatchMetricsEnabled": true,
            "MetricName": redact_untrusted_text(&node.id),
            "SampledRequestsEnabled": true
        }),
    );
    wrap_cfn_resource(
        AwsResourceKey::WafV2WebAcl.cfn_type().unwrap_or_default(),
        props,
        deps,
    )
}
