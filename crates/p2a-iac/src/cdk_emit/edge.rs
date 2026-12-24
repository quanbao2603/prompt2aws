use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::constructs::{pascal_ident, sanitize_ts_string, unique_ts_var};
use crate::checks::redact_untrusted_text;
use crate::descriptors::{descriptor, AwsResourceKey};
use crate::model_helpers::{
    find_auth_peer, find_connected_peer, is_placeholder_value, node_bool_arg, node_f64_arg,
    node_str_arg, node_str_list_arg, node_u64_arg, PeerLookup,
};
use crate::types::IacWarning;

pub(super) struct CdkExtraCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) node_var_by_id: &'a BTreeMap<String, String>,
    pub(super) used_vars: &'a mut BTreeSet<String>,
    pub(super) imports: &'a mut BTreeSet<&'static str>,
    pub(super) mapped_resources: &'a mut Vec<String>,
    pub(super) warnings: &'a mut Vec<IacWarning>,
}

pub(super) fn emit_cdk_cloudfront(
    ctx: &mut CdkExtraCtx<'_>,
    body: &mut String,
    node: &Node,
    var: &str,
) {
    ctx.imports.insert("aws_cloudfront as cloudfront");
    let lid = pascal_ident(&node.id, "Distribution");
    let (s3_peer, waf_peer) = {
        let lookup = PeerLookup {
            page: ctx.page,
            node_tf_type: ctx.node_tf_type,
            ref_by_id: ctx.node_var_by_id,
        };
        (
            find_connected_peer(
                &lookup,
                &node.id,
                descriptor(AwsResourceKey::S3Bucket).tf_type,
                true,
            ),
            find_connected_peer(
                &lookup,
                &node.id,
                descriptor(AwsResourceKey::WafV2WebAcl).tf_type,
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

    let mut oac_line = String::new();
    let origin_domain: String;
    let origin_extra: String;
    if let Some((s3_node, s3_var)) = s3_peer {
        origin_domain = format!("{s3_var}.bucketRegionalDomainName");
        if oac_enabled != Some(false) && (oac_enabled == Some(true) || oac_valid.is_some()) {
            let oac_var = unique_ts_var("oac", &node.id, ctx.used_vars);
            let oac_lid = format!("{lid}Oac");
            let _ = writeln!(
                body,
                "    const {oac_var} = new cloudfront.CfnOriginAccessControl(this, '{oac_lid}', {{\n      originAccessControlConfig: {{\n        name: '{oac_lid}',\n        description: 'OAC for {}',\n        originAccessControlOriginType: 's3',\n        signingBehavior: 'always',\n        signingProtocol: 'sigv4',\n      }},\n    }});",
                sanitize_ts_string(&redact_untrusted_text(&node.label)),
            );
            ctx.mapped_resources
                .push(format!("cdk:cloudfront.CfnOriginAccessControl.{}", node.id));
            oac_line = format!("\n          originAccessControlId: {oac_var}.attrId,");
            origin_extra = "\n          s3OriginConfig: { originAccessIdentity: '' },".to_string();
            let has_policy = node_bool_arg(s3_node, &["oac_bucket_policy"]) == Some(true)
                || s3_node.metadata.contains_key("bucket_policy")
                || node_bool_arg(node, &["oac_bucket_policy"]) == Some(true);
            if has_policy {
                ctx.imports.insert("aws_iam as iam");
                let _ = writeln!(
                    body,
                    "    {s3_var}.addToResourcePolicy(new iam.PolicyStatement({{\n      actions: ['s3:GetObject'],\n      principals: [new iam.ServicePrincipal('cloudfront.amazonaws.com')],\n      resources: [{s3_var}.arnForObjects('app/index.html')],\n    }}));",
                );
            } else {
                ctx.warnings.push(IacWarning {
                    code: "IAC_CLOUDFRONT_BUCKET_POLICY_MISSING".to_string(),
                    element_id: s3_node.id.clone(),
                    message: format!(
                        "CDK CloudFront '{}' attaches OAC to S3 '{}' without explicit bucket_policy evidence",
                        node.id, s3_node.id
                    ),
                });
            }
        } else {
            origin_extra = String::new();
            ctx.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_OAC_MISSING".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK CloudFront '{}' targets S3 '{}' without OAC enabled",
                    node.id, s3_node.id
                ),
            });
        }
    } else {
        let dom = node_str_arg(node, &["origin_domain_name"])
            .filter(|d| !is_placeholder_value(d))
            .map(|d| redact_untrusted_text(&d))
            .unwrap_or_else(|| "origin.example.internal".to_string());
        origin_domain = format!("'{}'", sanitize_ts_string(&dom));
        origin_extra = "\n          customOriginConfig: { httpPort: 80, httpsPort: 443, originProtocolPolicy: 'https-only' },".to_string();
        if oac_enabled == Some(true) || oac_raw.is_some() {
            ctx.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_OAC_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK CloudFront '{}' specifies OAC without connected S3 origin; OAC omitted",
                    node.id
                ),
            });
        }
    }

    let waf_raw = node_str_arg(node, &["waf_web_acl_id", "web_acl_id"]);
    let waf_valid = waf_raw.as_deref().filter(|v| !is_placeholder_value(v));
    let waf_prop = if let Some((_, waf_var)) = waf_peer {
        format!("\n        webAclId: {waf_var}.attrArn,")
    } else if let Some(val) = waf_valid {
        format!(
            "\n        webAclId: '{}',",
            sanitize_ts_string(&redact_untrusted_text(val))
        )
    } else {
        if waf_raw.is_some() || node_bool_arg(node, &["waf_enabled"]) == Some(true) {
            ctx.warnings.push(IacWarning {
                code: "IAC_CLOUDFRONT_WAF_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK CloudFront '{}' lacks connected WAF node or non-placeholder waf_web_acl_id; webAclId omitted",
                    node.id
                ),
            });
        }
        String::new()
    };

    let _ = writeln!(
        body,
        "    const {var} = new cloudfront.CfnDistribution(this, '{lid}', {{\n      distributionConfig: {{\n        enabled: true,\n        comment: '{}',\n        origins: [{{\n          id: '{lid}Origin',\n          domainName: {origin_domain},{oac_line}{origin_extra}\n        }}],\n        defaultCacheBehavior: {{\n          targetOriginId: '{lid}Origin',\n          viewerProtocolPolicy: 'redirect-to-https',\n          allowedMethods: ['GET', 'HEAD'],\n          cachedMethods: ['GET', 'HEAD'],\n          forwardedValues: {{ queryString: false, cookies: {{ forward: 'none' }} }},\n        }},\n        viewerCertificate: {{ cloudFrontDefaultCertificate: true }},{waf_prop}\n      }},\n    }});",
        sanitize_ts_string(&redact_untrusted_text(&node.label)),
    );
    ctx.mapped_resources
        .push(format!("cdk:cloudfront.CfnDistribution.{}", node.id));
}

pub(super) fn emit_cdk_apigw(ctx: &mut CdkExtraCtx<'_>, body: &mut String, node: &Node, var: &str) {
    ctx.imports.insert("aws_apigatewayv2 as apigwv2");
    let lid = pascal_ident(&node.id, "HttpApi");
    let _ = writeln!(
        body,
        "    const {var} = new apigwv2.CfnApi(this, '{lid}', {{ name: '{}', protocolType: 'HTTP' }});",
        sanitize_ts_string(&redact_untrusted_text(&node.label)),
    );
    ctx.mapped_resources
        .push(format!("cdk:apigwv2.CfnApi.{}", node.id));

    let auth_raw = node_str_arg(node, &["authorizer_type"]).map(|s| s.to_ascii_uppercase());
    let (auth_cog, auth_lam) = {
        let lookup = PeerLookup {
            page: ctx.page,
            node_tf_type: ctx.node_tf_type,
            ref_by_id: ctx.node_var_by_id,
        };
        (
            find_auth_peer(
                &lookup,
                &node.id,
                descriptor(AwsResourceKey::CognitoUserPool).tf_type,
            ),
            find_auth_peer(
                &lookup,
                &node.id,
                descriptor(AwsResourceKey::LambdaFunction).tf_type,
            ),
        )
    };
    let kind = auth_raw.as_deref().or(if auth_cog.is_some() {
        Some("COGNITO")
    } else if auth_lam.is_some() {
        Some("LAMBDA")
    } else {
        None
    });

    if matches!(kind, Some("JWT" | "COGNITO")) {
        let iss = node_str_arg(node, &["jwt_issuer", "authorizer_issuer"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| format!("'{}'", sanitize_ts_string(&redact_untrusted_text(&s))))
            .or_else(|| {
                auth_cog
                    .map(|(_, cv)| format!("cdk.Fn.join('', ['https://', {cv}.attrProviderName])"))
            });
        let auds: Vec<String> = node_str_list_arg(
            node,
            &["jwt_audience", "authorizer_audience", "cognito_client_id"],
        )
        .into_iter()
        .filter(|s| !is_placeholder_value(s))
        .map(|s| format!("'{}'", sanitize_ts_string(&redact_untrusted_text(&s))))
        .collect();
        if let (Some(issuer), false) = (iss, auds.is_empty()) {
            let avar = unique_ts_var("auth", &node.id, ctx.used_vars);
            let _ = writeln!(
                body,
                "    const {avar} = new apigwv2.CfnAuthorizer(this, '{lid}Authorizer', {{\n      apiId: {var}.ref,\n      authorizerType: 'JWT',\n      name: '{lid}JwtAuth',\n      identitySource: ['$request.header.Authorization'],\n      jwtConfiguration: {{ issuer: {issuer}, audience: [{}] }},\n    }});",
                auds.join(", "),
            );
            ctx.mapped_resources
                .push(format!("cdk:apigwv2.CfnAuthorizer.{}", node.id));
        } else {
            ctx.warnings.push(IacWarning {
                code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK API Gateway '{}' JWT/COGNITO authorizer requires explicit jwt_issuer and jwt_audience",
                    node.id
                ),
            });
        }
    } else if kind == Some("LAMBDA") {
        let uri = node_str_arg(node, &["authorizer_uri"])
            .filter(|s| !is_placeholder_value(s))
            .map(|s| format!("'{}'", sanitize_ts_string(&redact_untrusted_text(&s))))
            .or_else(|| auth_lam.map(|(_, lv)| format!("{lv}.functionArn")));
        if let Some(u) = uri {
            let avar = unique_ts_var("auth", &node.id, ctx.used_vars);
            let _ = writeln!(
                body,
                "    const {avar} = new apigwv2.CfnAuthorizer(this, '{lid}Authorizer', {{\n      apiId: {var}.ref,\n      authorizerType: 'REQUEST',\n      name: '{lid}LambdaAuth',\n      authorizerPayloadFormatVersion: '2.0',\n      authorizerUri: {u},\n    }});",
            );
            ctx.mapped_resources
                .push(format!("cdk:apigwv2.CfnAuthorizer.{}", node.id));
        } else {
            ctx.warnings.push(IacWarning {
                code: "IAC_APIGW_AUTHORIZER_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK API Gateway '{}' LAMBDA authorizer lacks authorizer_uri or connected Lambda",
                    node.id
                ),
            });
        }
    }

    let rate = node_f64_arg(node, &["throttling_rate_limit"]).filter(|v| *v > 0.0);
    let burst = node_u64_arg(node, &["throttling_burst_limit"]).filter(|v| *v > 0);
    if let (Some(r), Some(b)) = (rate, burst) {
        let svar = unique_ts_var("stage", &node.id, ctx.used_vars);
        let _ = writeln!(
            body,
            "    const {svar} = new apigwv2.CfnStage(this, '{lid}Stage', {{\n      apiId: {var}.ref,\n      stageName: '$default',\n      autoDeploy: true,\n      defaultRouteSettings: {{ throttlingRateLimit: {r}, throttlingBurstLimit: {b} }},\n    }});",
        );
        ctx.mapped_resources
            .push(format!("cdk:apigwv2.CfnStage.{}", node.id));
    } else if node_bool_arg(node, &["throttling_enabled"]) == Some(true) {
        ctx.warnings.push(IacWarning {
            code: "IAC_APIGW_THROTTLING_INCOMPLETE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CDK API Gateway '{}' requires explicit throttling_rate_limit and throttling_burst_limit",
                node.id
            ),
        });
    }
}

pub(super) fn emit_cdk_waf(ctx: &mut CdkExtraCtx<'_>, body: &mut String, node: &Node, var: &str) {
    ctx.imports.insert("aws_wafv2 as wafv2");
    let lid = pascal_ident(&node.id, "WebAcl");
    let scope = node_str_arg(node, &["waf_scope", "scope"]).unwrap_or_else(|| "CLOUDFRONT".into());
    let _ = writeln!(
        body,
        "    const {var} = new wafv2.CfnWebACL(this, '{lid}', {{\n      name: '{}',\n      scope: '{}',\n      defaultAction: {{ allow: {{}} }},\n      visibilityConfig: {{ cloudWatchMetricsEnabled: true, metricName: '{}', sampledRequestsEnabled: true }},\n    }});",
        sanitize_ts_string(&redact_untrusted_text(&node.label)),
        sanitize_ts_string(&scope),
        sanitize_ts_string(&redact_untrusted_text(&node.id)),
    );
    ctx.mapped_resources
        .push(format!("cdk:wafv2.CfnWebACL.{}", node.id));
}

pub(super) fn emit_cdk_cognito(
    ctx: &mut CdkExtraCtx<'_>,
    body: &mut String,
    node: &Node,
    var: &str,
) {
    ctx.imports.insert("aws_cognito as cognito");
    let lid = pascal_ident(&node.id, "UserPool");
    let _ = writeln!(
        body,
        "    const {var} = new cognito.CfnUserPool(this, '{lid}', {{ userPoolName: '{}' }});",
        sanitize_ts_string(&redact_untrusted_text(&node.label)),
    );
    ctx.mapped_resources
        .push(format!("cdk:cognito.CfnUserPool.{}", node.id));
}
